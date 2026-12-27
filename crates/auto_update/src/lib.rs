//! Blocking update operations. The UI runs these on its background executor.
mod install;

use anyhow::{Context, Result, ensure};
use release_channel::{CHANNEL, Channel};
use reqwest::blocking::Client;
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    path::PathBuf,
    time::Duration,
};

const RELEASES: &str = "https://api.github.com/repos/feeiyu/note/releases";
const DOWNLOAD: &str = "https://github.com/feeiyu/note/releases/download";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    body: Option<String>,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}

impl Release {
    fn version(&self, channel: Channel) -> Option<Version> {
        if self.draft || channel == Channel::Dev || self.prerelease != (channel == Channel::Preview)
        {
            return None;
        }
        let tag = self.tag_name.strip_prefix('v')?;
        let number = if channel == Channel::Preview {
            tag.strip_suffix("-pre")?
        } else {
            tag
        };
        let version = Version::parse(number).ok()?;
        (version.pre.is_empty() && version.build.is_empty()).then_some(version)
    }
}

struct Candidate {
    version: Version,
    tag: String,
    notes: String,
    asset: Asset,
}

fn latest_on_page(
    releases: Vec<Release>,
    channel: Channel,
    newer_than: &Version,
    target: &str,
    extension: &str,
) -> Option<Candidate> {
    releases
        .into_iter()
        .filter_map(|release| {
            let version = release.version(channel)?;
            if version <= *newer_than {
                return None;
            }
            let tag = release.tag_name;
            let filename = format!("note-{tag}-{target}.{extension}");
            let asset = release.assets.into_iter().find(|a| a.name == filename)?;
            Some(Candidate {
                version,
                tag,
                notes: release.body.unwrap_or_default(),
                asset,
            })
        })
        .max_by(|a, b| a.version.cmp(&b.version))
}

pub struct Download {
    package: PathBuf,
    installation: install::Installation,
    _staging: tempfile::TempDir,
}

#[cfg(target_os = "macos")]
pub use install::Prepared;
#[cfg(not(target_os = "macos"))]
pub type Prepared = Download;

impl Download {
    #[cfg(target_os = "macos")]
    pub fn prepare(self) -> Result<Prepared> {
        self.installation.prepare(&self.package)
    }

    /// Only called after explicit confirmation. Capture the restart path before
    /// replacing the running executable (current_exe may then refer to a deleted inode).
    #[cfg(not(target_os = "macos"))]
    pub fn install(self) -> Result<PathBuf> {
        self.installation.install(&self.package)
    }
}

pub enum Check {
    Unsupported,
    UpToDate,
    Available(Available),
}

pub struct Available {
    candidate: Candidate,
    client: Client,
    installation: install::Installation,
}

fn update_client(proxy: Option<&str>, no_proxy: Option<reqwest::NoProxy>) -> Result<Client> {
    let mut builder = Client::builder()
        .https_only(true)
        // Media enables gzip on reqwest, but release size and SHA-256 refer to the original bytes.
        .no_gzip()
        .user_agent(concat!("Note-updater/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300));
    if let Some(url) = proxy {
        builder = builder.proxy(reqwest::Proxy::all(url)?.no_proxy(no_proxy));
    }
    Ok(builder.build()?)
}

pub fn check(current_version: &str, proxy: Option<&str>) -> Result<Check> {
    if CHANNEL == Channel::Dev {
        return Ok(Check::Unsupported);
    }
    let Some(installation) = install::Installation::detect()? else {
        return Ok(Check::Unsupported);
    };
    let current = Version::parse(current_version)?;
    let client = update_client(proxy, reqwest::NoProxy::from_env())?;
    let mut latest: Option<Candidate> = None;
    // GitHub lists by creation time, not version, and /latest excludes previews.
    for page in 1.. {
        let response = client
            .get(RELEASES)
            .query(&[("per_page", 100), ("page", page)])
            .send()?
            .error_for_status()?;
        let releases: Vec<Release> = serde_json::from_reader(response)?;
        let last_page = releases.len() < 100;
        let newer_than = latest
            .as_ref()
            .map_or(&current, |candidate| &candidate.version);
        if let Some(candidate) = latest_on_page(
            releases,
            CHANNEL,
            newer_than,
            env!("NOTE_TARGET"),
            installation.extension(),
        ) {
            latest = Some(candidate);
        }
        if last_page {
            break;
        }
    }
    Ok(match latest {
        None => Check::UpToDate,
        Some(candidate) => Check::Available(Available {
            candidate,
            client,
            installation,
        }),
    })
}

impl Available {
    pub fn version(&self) -> &Version {
        &self.candidate.version
    }

    pub fn release_notes(&self) -> &str {
        self.candidate.notes.trim()
    }

    pub fn download(self, on_progress: impl FnMut(u8) -> Result<()>) -> Result<Download> {
        let Self {
            candidate,
            client,
            installation,
        } = self;
        let Candidate { tag, asset, .. } = candidate;
        let name = asset.name;
        let digest = asset
            .digest
            .as_deref()
            .and_then(|s| s.strip_prefix("sha256:"))
            .context("GitHub release asset has no SHA-256 digest")?;
        let mut staging = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            staging.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let staging = staging.prefix("note-update-").tempdir()?;
        let package = staging.path().join(&name);
        let response = client
            .get(format!("{DOWNLOAD}/{tag}/{name}"))
            .send()?
            .error_for_status()?;
        copy_verified(
            response,
            File::create(&package)?,
            asset.size,
            digest,
            on_progress,
        )?;
        Ok(Download {
            package,
            installation,
            _staging: staging,
        })
    }
}

fn copy_verified(
    mut input: impl Read,
    mut output: impl Write,
    size: u64,
    digest: &str,
    mut on_progress: impl FnMut(u8) -> Result<()>,
) -> Result<()> {
    let mut sha = Sha256::new();
    let mut count = 0;
    let mut reported = None;
    let mut buf = [0; 64 * 1024];
    loop {
        let len = input.read(&mut buf)?;
        if len == 0 {
            break;
        }
        count += len as u64;
        ensure!(count <= size, "update exceeds release asset size");
        sha.update(&buf[..len]);
        output.write_all(&buf[..len])?;
        let percent = (u128::from(count) * 100 / u128::from(size)) as u8;
        if reported != Some(percent) {
            reported = Some(percent);
            on_progress(percent)?;
        }
    }
    ensure!(count > 0 && count == size, "incomplete update download");
    ensure!(
        hex::encode(sha.finalize()) == digest,
        "update checksum mismatch"
    );
    output.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_updates_authenticate_to_proxy_unless_host_is_excluded() {
        use std::io::{BufRead, BufReader};
        use std::net::{TcpListener, TcpStream};

        // Use the same loopback endpoint for the proxy and the origin. The first
        // bytes distinguish an HTTP CONNECT tunnel from a direct TLS handshake.
        for excluded in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let bypass = if excluded {
                reqwest::NoProxy::from_string("127.0.0.1")
            } else {
                None
            };
            let client =
                update_client(Some(&format!("http://user:p%40ss@{addr}")), bypass).unwrap();
            let request = std::thread::spawn(move || {
                let _ = client
                    .get(format!("https://{addr}/"))
                    .timeout(Duration::from_secs(3))
                    .send();
                // Also wake accept if the client failed before opening a socket.
                let _ = TcpStream::connect(addr);
            });
            let (mut peer, _) = listener.accept().unwrap();
            let mut prefix = [0; 8];
            peer.read_exact(&mut prefix).unwrap();
            if excluded {
                assert_eq!(prefix[0], 0x16); // TLS handshake
            } else {
                assert_eq!(&prefix, b"CONNECT ");
                let mut headers = BufReader::new(&mut peer)
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|line| !line.is_empty());
                assert!(headers.any(|line| {
                    line.split_once(':').is_some_and(|(name, value)| {
                        name.eq_ignore_ascii_case("proxy-authorization")
                            && value.trim() == "Basic dXNlcjpwQHNz" // user:p@ss
                    })
                }));
            }
            drop(peer);
            request.join().unwrap();
        }
    }

    #[test]
    fn channel_requires_matching_tag_and_release_flags() {
        for (tag, pre, expected) in [
            ("v2.10.0", false, Some(Channel::Stable)),
            ("v2.10.0-pre", true, Some(Channel::Preview)),
            ("v2.10.0-pre", false, None),
            ("v2.10.0", true, None),
            ("v2.10.0-rc.1", true, None),
            ("v2.10.0+build", false, None),
            ("v02.10.0", false, None),
            ("v2.10.0-beta-pre", true, None),
        ] {
            let mut release = Release {
                tag_name: tag.into(),
                body: None,
                draft: false,
                prerelease: pre,
                assets: vec![],
            };
            for channel in [Channel::Stable, Channel::Preview, Channel::Dev] {
                assert_eq!(
                    release.version(channel).is_some(),
                    expected == Some(channel),
                    "{tag}"
                );
            }
            release.draft = true;
            assert_eq!(release.version(Channel::Stable), None);
            assert_eq!(release.version(Channel::Preview), None);
        }
    }

    #[test]
    fn selects_highest_newer_compatible_asset_not_first_or_lexical_max() {
        let releases = || {
            [
                ("v2.9.0", "linux.deb"),
                ("v3.0.0-pre", "linux.deb"),
                ("v4.0.0", "windows.zip"),
                ("v2.10.0", "linux.deb"),
                ("v2.11.0", "linux.rpm"),
            ]
            .into_iter()
            .map(|(tag, suffix)| Release {
                tag_name: tag.into(),
                body: Some(format!("## Notes for {tag}")),
                draft: false,
                prerelease: tag.ends_with("-pre"),
                assets: vec![Asset {
                    name: format!("note-{tag}-{suffix}"),
                    size: 1,
                    digest: None,
                }],
            })
            .collect()
        };
        let select = |channel, version| {
            latest_on_page(
                releases(),
                channel,
                &Version::parse(version).unwrap(),
                "linux",
                "deb",
            )
            .map(|c| {
                assert_eq!(c.notes, format!("## Notes for {}", c.tag));
                c.tag
            })
        };
        assert_eq!(select(Channel::Stable, "2.0.0").as_deref(), Some("v2.10.0"));
        assert_eq!(
            select(Channel::Preview, "2.0.0").as_deref(),
            Some("v3.0.0-pre")
        );
        assert_eq!(select(Channel::Stable, "2.10.0"), None);
        assert_eq!(select(Channel::Stable, "5.0.0"), None);
        assert_eq!(select(Channel::Dev, "0.0.0"), None);
    }

    #[test]
    fn missing_or_null_release_body_does_not_block_updates() {
        for body in ["", r#""body": null,"#] {
            let json = format!(
                r#"[{{"tag_name":"v2.0.0", {body} "draft":false, "prerelease":false,
                    "assets":[{{"name":"note-v2.0.0-linux.deb","size":1}}]}}]"#
            );
            let candidate = latest_on_page(
                serde_json::from_str(&json).unwrap(),
                Channel::Stable,
                &Version::new(1, 0, 0),
                "linux",
                "deb",
            )
            .unwrap();
            assert!(candidate.notes.is_empty());
        }
    }

    #[test]
    fn incomplete_oversized_or_corrupt_download_is_not_installable() {
        let bytes = b"fixture";
        let digest = "f16d05ec6b29248d2c61adb1e9263f78e4f7bace1b955014a2d17872cfe4064d";
        let copy = |size, hash: &str| copy_verified(&bytes[..], Vec::new(), size, hash, |_| Ok(()));
        assert!(copy(7, digest).is_ok());
        assert!(copy(8, digest).is_err());
        assert!(copy(6, digest).is_err());
        assert!(copy(7, "wrong").is_err());
    }

    #[test]
    fn progress_tracks_bytes_written_to_the_package() {
        let bytes = vec![1; 4 * 64 * 1024];
        let digest = hex::encode(Sha256::digest(&bytes));
        let mut updates = Vec::new();
        copy_verified(
            bytes.as_slice(),
            std::io::sink(),
            bytes.len() as u64,
            &digest,
            |p| {
                updates.push(p);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(updates, [25, 50, 75, 100]);
    }
}
