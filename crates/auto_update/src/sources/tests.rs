use super::*;
use crate::download_package;
use Source::{GitCode, GitHub};
use serde_json::json;
use std::{
    cell::Cell,
    io::{self, Read},
    sync::{Arc, Mutex},
};

const TARGET: &str = env!("NOTE_TARGET");
const DIGEST: &str = "sha256:f16d05ec6b29248d2c61adb1e9263f78e4f7bace1b955014a2d17872cfe4064d";

fn release(source: Source, tag: &str) -> Release {
    let pre = tag.ends_with("-pre");
    let mut data = json!({
        "tag_name": tag, "prerelease": pre, "body": format!("{source:?} notes"),
        "assets": [{
            "name": format!("note-{tag}-{TARGET}.deb"), "size": 7, "digest": DIGEST,
            "browser_download_url": "https://example.org/untrusted"
        }]
    });
    match source {
        GitHub => data["draft"] = json!(false),
        GitCode => {
            data["release_status"] = json!(if pre { "pre" } else { "latest" });
            data["assets"][0]["type"] = json!("attach");
            data["assets"]
                .as_array_mut()
                .unwrap()
                .insert(0, json!({"type": "source", "name": format!("{tag}.zip")}));
        }
    }
    serde_json::from_value(data).unwrap()
}

fn candidate(source: Source, tag: &str) -> Candidate {
    let channel = if tag.ends_with("-pre") {
        Channel::Preview
    } else {
        Channel::Stable
    };
    latest_on_page(
        vec![release(source, tag)],
        source,
        channel,
        &Version::new(0, 0, 0),
        TARGET,
        "deb",
    )
    .unwrap()
}

#[test]
fn gitcode_ignores_sources_even_with_matching_names_and_rejects_drafts() {
    let mut stable = release(GitCode, "v0.4.2");
    stable.assets[0].name = stable.assets[1].name.clone();
    let mut draft = release(GitCode, "v0.5.0");
    draft.release_status = Some("draft".into());
    let mut wrong_format = release(GitCode, "v0.6.0");
    wrong_format.assets[1].name = format!("note-v0.6.0-{TARGET}.rpm");
    let selected = latest_on_page(
        vec![stable, draft, wrong_format, release(GitCode, "v1.0.0-pre")],
        GitCode,
        Channel::Stable,
        &Version::new(0, 4, 1),
        TARGET,
        "deb",
    )
    .unwrap();
    assert_eq!(selected.tag, "v0.4.2");
    assert_eq!(selected.asset.metadata().unwrap().0, 7);
    assert_eq!(selected.notes, "GitCode notes");
}

#[test]
fn both_lists_are_paginated_and_compared_by_channel_and_semver() {
    for newest in [GitHub, GitCode] {
        let lookup = move |source: Source, deadline| {
            let fetch = |page, remaining| {
                assert!(remaining <= CHECK_TIMEOUT);
                Ok(match page {
                    1 => (0..PAGE_SIZE)
                        .map(|_| release(source, "v0.4.9-pre"))
                        .collect(),
                    2 if source == newest => vec![release(source, "v0.4.10-pre")],
                    2 => vec![release(source, "v1.0.0"), release(source, "v0.4.1-pre")],
                    _ => unreachable!(),
                })
            };
            source.latest(
                Channel::Preview,
                &Version::new(0, 4, 0),
                "deb",
                deadline,
                fetch,
            )
        };
        let selected = check_sources(UpdateSource::Auto, CHECK_TIMEOUT, lookup)
            .unwrap()
            .unwrap();
        assert_eq!(selected.tag, "v0.4.10-pre");
        assert_eq!(selected.primary, newest);
        assert_eq!(selected.fallback, None);
    }
}

#[test]
fn pinned_checks_and_downloads_never_contact_the_other_source() {
    for (preference, expected, host) in [
        (UpdateSource::GitHub, GitHub, "github.com"),
        (UpdateSource::GitCode, GitCode, "gitcode.com"),
    ] {
        let (tx, rx) = mpsc::channel();
        let selected = check_sources(preference, CHECK_TIMEOUT, move |source, _| {
            tx.send(source)?;
            Ok(Some(candidate(source, "v0.4.2")))
        })
        .unwrap()
        .unwrap();
        assert_eq!(rx.into_iter().collect::<Vec<_>>(), [expected]);
        let dir = tempfile::tempdir().unwrap();
        let mut requests = Vec::new();
        let result = download_package(
            &selected,
            &dir.path().join("package"),
            |url| -> Result<&[u8]> {
                requests.push(url);
                anyhow::bail!("offline")
            },
            |_| Ok(()),
        );
        assert!(result.is_err());
        assert_eq!(
            requests,
            [format!(
                "https://{host}/feeiyu/note/releases/download/v0.4.2/note-v0.4.2-{TARGET}.deb"
            )]
        );
    }
}

#[test]
fn a_failed_check_is_not_an_empty_release_list() {
    for working in [GitHub, GitCode] {
        let result = check_sources(UpdateSource::Auto, CHECK_TIMEOUT, move |source, _| {
            ensure!(source == working, "unavailable");
            Ok(Some(candidate(source, "v0.4.2")))
        })
        .unwrap()
        .unwrap();
        assert_eq!(result.primary, working);
        assert_eq!(result.fallback, None);
    }
    let empty = check_sources(UpdateSource::Auto, CHECK_TIMEOUT, |source, _| {
        ensure!(source == GitCode, "unavailable");
        Ok(None)
    });
    assert!(empty.unwrap().is_none());
    let failed = check_sources(UpdateSource::Auto, CHECK_TIMEOUT, |_, _| {
        anyhow::bail!("unavailable")
    });
    let message = failed.err().unwrap().to_string();
    assert!(message.contains("GitHub") && message.contains("GitCode"));
}

#[test]
fn a_stalled_source_cannot_block_the_other_check() {
    // Hold GitHub until after the caller returns; no sleep or live network.
    let (release, blocked) = mpsc::channel::<()>();
    let blocked = Arc::new(Mutex::new(blocked));
    let lookup = move |source, _| {
        if source == GitHub {
            let _ = blocked.lock().unwrap().recv_timeout(Duration::from_secs(3));
            return Ok(Some(candidate(source, "v1.0.0")));
        }
        Ok(Some(candidate(source, "v0.4.2")))
    };
    let result = check_sources(UpdateSource::Auto, Duration::from_millis(300), lookup);
    release.send(()).unwrap();
    let selected = result.unwrap().unwrap();
    assert_eq!(selected.primary, GitCode);
    assert_eq!(selected.fallback, None);
}

#[test]
fn response_order_only_breaks_ties_for_equivalent_packages() {
    for (first, second) in [(GitCode, GitHub), (GitHub, GitCode)] {
        let older = candidate(first, "v0.4.0-pre");
        let newer = candidate(second, "v0.4.1-pre");
        let selected = older.merge(newer);
        assert_eq!(selected.primary, second);
        assert_eq!(selected.fallback, None);

        let same = candidate(first, "v0.4.2").merge(candidate(second, "v0.4.2"));
        assert_eq!(same.primary, first);
        assert_eq!(same.fallback, Some(second));
        assert_eq!(same.notes, format!("{first:?} notes"));
    }
}

#[test]
fn conflicting_metadata_keeps_only_github_even_if_it_responds_last() {
    for github_first in [true, false] {
        for field in ["name", "size", "digest", "missing"] {
            let github = candidate(GitHub, "v0.4.0-pre");
            let mut gitcode = candidate(GitCode, "v0.4.0-pre");
            match field {
                "name" => gitcode.asset.name.push_str(".other"),
                "size" => gitcode.asset.size = Some(8),
                "digest" => gitcode.asset.digest = Some(format!("sha256:{}", "a".repeat(64))),
                "missing" => gitcode.asset.digest = None,
                _ => unreachable!(),
            }
            let selected = if github_first {
                github.merge(gitcode)
            } else {
                gitcode.merge(github)
            };
            assert_eq!(selected.primary, GitHub);
            assert_eq!(selected.fallback, None);
            assert_eq!(selected.asset.digest.as_deref(), Some(DIGEST));
            assert_eq!(selected.notes, "GitHub notes");
        }
    }
}

#[test]
fn only_request_a_backup_after_failure_and_verify_it_too() {
    let selected = candidate(GitHub, "v0.4.2").merge(candidate(GitCode, "v0.4.2"));
    let dir = tempfile::tempdir().unwrap();
    let good = Some(b"fixture".as_slice());
    for (responses, success) in [
        (vec![good], true),
        (vec![None, good], true),
        (vec![None, Some(b"corrupt".as_slice())], false),
        (vec![None, None], false),
    ] {
        let mut responses = responses.into_iter();
        let result = download_package(
            &selected,
            &dir.path().join("package"),
            |_| responses.next().expect("extra request").context("offline"),
            |_| Ok(()),
        );
        assert_eq!(result.is_ok(), success);
        assert_eq!(responses.len(), 0);
    }
}

#[test]
fn broken_connection_restarts_the_same_package_from_zero() {
    struct Disconnected;
    impl Read for Disconnected {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::ErrorKind::ConnectionReset.into())
        }
    }

    let selected = candidate(GitCode, "v0.4.2").merge(candidate(GitHub, "v0.4.2"));
    let dir = tempfile::tempdir().unwrap();
    let package = dir.path().join("package");
    let mut requests = Vec::new();
    let mut progress = Vec::new();
    download_package(
        &selected,
        &package,
        |url| -> Result<Box<dyn Read>> {
            requests.push(url);
            match requests.len() {
                1 => Ok(Box::new(b"bad".as_slice().chain(Disconnected))),
                2 => Ok(Box::new(b"fixture".as_slice())),
                _ => unreachable!(),
            }
        },
        |p| {
            progress.push(p);
            Ok(())
        },
    )
    .unwrap();
    let path = format!("/feeiyu/note/releases/download/v0.4.2/note-v0.4.2-{TARGET}.deb");
    assert_eq!(
        requests,
        [
            format!("https://gitcode.com{path}"),
            format!("https://github.com{path}")
        ]
    );
    assert_eq!(progress, [0, 42, 0, 100]);
    assert_eq!(std::fs::read(package).unwrap(), b"fixture");
}

#[test]
fn invalid_metadata_is_rejected_before_requesting_bytes() {
    let dir = tempfile::tempdir().unwrap();
    for (size, digest) in [
        (None, Some(DIGEST)),
        (Some(0), Some(DIGEST)),
        (Some(7), None),
        (Some(7), Some("sha256:abcd")),
        (Some(7), Some(&DIGEST[7..])),
        (Some(7), Some(&format!("sha256:{}", "z".repeat(64)))),
    ] {
        let mut selected = candidate(GitCode, "v0.4.2");
        selected.asset.size = size;
        selected.asset.digest = digest.map(String::from);
        assert!(!selected.asset.equivalent(&selected.asset));
        let result = download_package(
            &selected,
            &dir.path().join("package"),
            |_| -> Result<&[u8]> { unreachable!() },
            |_| Ok(()),
        );
        assert!(result.is_err());
    }
}

#[test]
fn verification_or_cancellation_never_retries_on_another_source() {
    let selected = candidate(GitHub, "v0.4.2").merge(candidate(GitCode, "v0.4.2"));
    let dir = tempfile::tempdir().unwrap();
    for failure in [
        "short",
        "oversized",
        "corrupt",
        "cancel",
        "cancel-before-retry",
    ] {
        let calls = Cell::new(0);
        let result = download_package(
            &selected,
            &dir.path().join("package"),
            |_| -> Result<&[u8]> {
                calls.set(calls.get() + 1);
                match failure {
                    "short" => Ok(b"short"),
                    "oversized" => Ok(b"too long"),
                    "corrupt" => Ok(b"corrupt"),
                    "cancel" => Ok(b"fixture"),
                    "cancel-before-retry" => anyhow::bail!("network offline"),
                    _ => unreachable!(),
                }
            },
            |_| {
                ensure!(
                    !failure.starts_with("cancel") || calls.get() == 0,
                    "cancelled"
                );
                Ok(())
            },
        );
        assert!(result.is_err(), "{failure}");
        assert_eq!(calls.get(), 1, "{failure}");
    }
}
