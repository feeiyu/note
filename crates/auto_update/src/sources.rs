use super::{Candidate, Release, latest_on_page};
use anyhow::{Context, Result, ensure};
use release_channel::{CHANNEL, Channel, UpdateSource};
use reqwest::blocking::Client;
use semver::Version;
use std::{
    cmp::Ordering,
    io::BufReader,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[cfg(test)]
mod tests;

const CHECK_TIMEOUT: Duration = Duration::from_secs(7);
const PAGE_SIZE: u32 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    GitHub,
    GitCode,
}

impl Source {
    fn releases_url(self) -> &'static str {
        match self {
            Self::GitHub => "https://api.github.com/repos/feeiyu/note/releases",
            Self::GitCode => "https://api.gitcode.com/api/v5/repos/feeiyu/note/releases",
        }
    }

    pub(super) fn download_url(self, tag: &str, name: &str) -> String {
        let host = match self {
            Self::GitHub => "github.com",
            Self::GitCode => "gitcode.com",
        };
        // Only use the validated tag and exact target filename, never an API-supplied URL.
        format!("https://{host}/feeiyu/note/releases/download/{tag}/{name}")
    }

    fn latest(
        self,
        channel: Channel,
        current: &Version,
        extension: &str,
        deadline: Instant,
        mut fetch: impl FnMut(u32, Duration) -> Result<Vec<Release>>,
    ) -> Result<Option<Candidate>> {
        let mut latest: Option<Candidate> = None;
        // Releases need not be in version order, and /latest excludes previews.
        for page in 1.. {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .context("release check timed out")?;
            let releases = fetch(page, remaining)?;
            let last_page = releases.len() < PAGE_SIZE as usize;
            let newer_than = latest.as_ref().map_or(current, |c| &c.version);
            if let Some(candidate) = latest_on_page(
                releases,
                self,
                channel,
                newer_than,
                env!("NOTE_TARGET"),
                extension,
            ) {
                latest = Some(candidate);
            }
            if last_page {
                break;
            }
        }
        Ok(latest)
    }
}

impl Candidate {
    // Results arrive in response order. Latency breaks ties only for identical packages.
    fn merge(mut self, other: Self) -> Self {
        match self.version.cmp(&other.version) {
            Ordering::Greater => self,
            Ordering::Less => other,
            Ordering::Equal if self.asset.equivalent(&other.asset) => {
                self.fallback = Some(other.primary);
                self
            }
            Ordering::Equal => {
                log::warn!(
                    "Conflicting GitHub and GitCode update metadata for {}; using GitHub only",
                    self.asset.name
                );
                if self.primary == Source::GitHub {
                    self
                } else {
                    other
                }
            }
        }
    }
}

pub(super) fn check(
    preference: UpdateSource,
    client: Client,
    current: Version,
    extension: &'static str,
) -> Result<Option<Candidate>> {
    check_sources(preference, CHECK_TIMEOUT, move |source, deadline| {
        source.latest(CHANNEL, &current, extension, deadline, |page, remaining| {
            let response = client
                .get(source.releases_url())
                .query(&[("per_page", PAGE_SIZE), ("page", page)])
                .timeout(remaining)
                .send()?
                .error_for_status()?;
            Ok(serde_json::from_reader(BufReader::new(response))?)
        })
    })
}

fn check_sources(
    preference: UpdateSource,
    timeout: Duration,
    lookup: impl Fn(Source, Instant) -> Result<Option<Candidate>> + Clone + Send + 'static,
) -> Result<Option<Candidate>> {
    let mut pending = match preference {
        UpdateSource::Auto => vec![Source::GitHub, Source::GitCode],
        UpdateSource::GitHub => vec![Source::GitHub],
        UpdateSource::GitCode => vec![Source::GitCode],
    };
    let deadline = Instant::now() + timeout;
    let (tx, rx) = mpsc::channel();
    for &source in &pending {
        let tx = tx.clone();
        let lookup = lookup.clone();
        thread::Builder::new()
            .name(format!("update-{source:?}"))
            .spawn(move || {
                let _ = tx.send((source, lookup(source, deadline)));
            })?;
    }
    drop(tx);

    // Bound the caller's wait as well as the HTTP requests. A stalled worker
    // cannot hold up the other source, nor does each page get a fresh timeout.
    let source_count = pending.len();
    let mut candidates = Vec::new();
    let mut errors = Vec::new();
    while !pending.is_empty() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let Ok((source, result)) = rx.recv_timeout(remaining) else {
            for source in pending {
                errors.push(format!("{source:?}: release check timed out"));
            }
            break;
        };
        pending.retain(|&s| s != source);
        match result {
            Ok(candidate) => candidates.extend(candidate),
            Err(error) => errors.push(format!("{source:?}: {error:#}")),
        }
    }
    ensure!(errors.len() < source_count, "{}", errors.join("; "));
    for error in errors {
        log::warn!("Update check failed for {error}");
    }
    Ok(candidates.into_iter().reduce(Candidate::merge))
}
