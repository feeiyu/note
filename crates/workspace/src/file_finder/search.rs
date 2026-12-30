//! The worker owns the candidate list for the lifetime of one picker. Each
//! scan batch extends the current result; only a changed query rescans it.
use super::scan::Scope;
use async_channel::{Receiver, Sender};
use nucleo_matcher::{
    Config, Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};
use std::{
    cmp::Reverse,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};
use unicode_segmentation::UnicodeSegmentation;

const LIMIT: usize = 100;
pub(super) const BATCH_SIZE: usize = 2048;

pub(super) struct Candidate {
    pub path: PathBuf,
    pub label: String,
    pub recent: Option<usize>,
}

pub(super) enum Request {
    Query(String),
    Files(Vec<Candidate>),
    Finished(std::io::Result<()>),
}

#[derive(Default)]
pub(super) struct Update {
    pub query: String,
    pub matches: Vec<Hit>,
    pub finished: bool,
    pub error: Option<std::io::Error>,
}

pub(crate) struct Hit {
    pub path: PathBuf,
    pub label: String,
    pub is_recent: bool,
    pub highlights: Vec<Range<usize>>,
}

pub(super) fn parse_query(query: &str) -> (&str, Option<usize>) {
    // Keep the current match while the user starts typing a line number.
    let query = query.trim().trim_end_matches(':');
    if let Some((path, number)) = query.rsplit_once(':')
        && !path.is_empty()
        && let Ok(line) = number.parse::<usize>()
    {
        return (path.trim_end(), Some(line.saturating_sub(1)));
    }
    (query, None)
}

#[derive(Eq, PartialEq, Ord, PartialOrd)]
enum Quality {
    Name,
    Stem,
    Prefix,
    Fuzzy,
    Path,
}

#[derive(Eq, PartialEq, Ord, PartialOrd)]
struct Rank {
    history_match: Reverse<bool>,
    quality: Quality,
    score: Reverse<u32>,
    recent: usize,
    other_directory: bool,
    length: usize,
}

struct Search {
    pattern: Pattern,
    text: String,
    absolute: bool,
    best: Vec<(Rank, usize)>,
    scanned: usize,
}

impl Search {
    fn new(query: &str) -> Self {
        let path = parse_query(query).0;
        let absolute = Path::new(path).is_absolute();
        let text = if absolute {
            path.to_owned()
        } else {
            path.replace('\\', "/")
        };
        let pattern = Pattern::new(
            &text,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );
        Self {
            pattern,
            text,
            absolute,
            best: Vec::new(),
            scanned: 0,
        }
    }

    fn score(
        &self,
        file: &Candidate,
        matcher: &mut Matcher,
        buf: &mut Vec<char>,
    ) -> Option<(Quality, u32)> {
        // An incomplete absolute path can still match known files by prefix.
        if self.absolute {
            let path = file_paths::windows_shell_path(&file.path);
            let full = path.to_string_lossy();
            return if full == self.text {
                Some((Quality::Name, 0))
            } else if full.starts_with(&self.text) {
                Some((Quality::Prefix, 0))
            } else {
                None
            };
        }
        let name = basename(&file.label);
        if let Some(score) = self.pattern.score(Utf32Str::new(name, buf), matcher) {
            let quality = if name.eq_ignore_ascii_case(&self.text) {
                Quality::Name
            } else if name
                .rsplit_once('.')
                .is_some_and(|(stem, _)| stem.eq_ignore_ascii_case(&self.text))
            {
                Quality::Stem
            } else if name
                .get(..self.text.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(&self.text))
            {
                Quality::Prefix
            } else {
                Quality::Fuzzy
            };
            Some((quality, score))
        } else {
            let score = self
                .pattern
                .score(Utf32Str::new(match_path(&file.label), buf), matcher)?;
            Some((Quality::Path, score))
        }
    }

    fn extend(&mut self, files: &[Candidate], active: Option<&Path>, matcher: &mut Matcher) {
        let mut buf = Vec::new();
        let end = (self.scanned + BATCH_SIZE).min(files.len());
        for (index, file) in files.iter().enumerate().take(end).skip(self.scanned) {
            let mut recent = file.recent.unwrap_or(usize::MAX);
            let (quality, score) = if self.text.is_empty() {
                if file.recent.is_none() {
                    continue;
                }
                // Empty input is for switching back, not reopening the active tab.
                if Some(file.path.as_path()) == active {
                    recent = usize::MAX;
                }
                (Quality::Name, 0)
            } else if let Some(result) = self.score(file, matcher, &mut buf) {
                result
            } else {
                continue;
            };
            // Prefer previously opened names, not incidental directory matches.
            // An absolute path (including Tab completion) keeps its exact ordering.
            let history_match = file.recent.is_some() && !self.absolute && quality != Quality::Path;
            let rank = Rank {
                history_match: Reverse(history_match),
                quality,
                score: Reverse(score),
                recent,
                other_directory: file.path.parent() != active.and_then(Path::parent),
                length: file.label.len(),
            };
            self.best.push((rank, index));
        }
        self.scanned = end;
        self.best.sort_unstable_by(|(a, i), (b, j)| {
            a.cmp(b).then_with(|| files[*i].path.cmp(&files[*j].path))
        });
        self.best.truncate(LIMIT);
    }

    fn hits(&self, files: &[Candidate], matcher: &mut Matcher) -> Vec<Hit> {
        let mut buf = Vec::new();
        let mut positions = Vec::new();
        self.best
            .iter()
            .map(|(rank, index)| {
                let file = &files[*index];
                let label = file.label.clone();
                let text = if rank.quality == Quality::Path {
                    match_path(&label)
                } else {
                    basename(&label)
                };
                let offset = label.len() - text.len();
                let highlights = if self.absolute {
                    let remaining = i18n::display_path(&file.path)
                        .len()
                        .saturating_sub(self.text.len());
                    let matched = text.len().saturating_sub(remaining);
                    (matched > 0)
                        .then_some(offset..offset + matched)
                        .into_iter()
                        .collect()
                } else {
                    positions.clear();
                    self.pattern
                        .indices(Utf32Str::new(text, &mut buf), matcher, &mut positions);
                    positions.sort_unstable();
                    positions.dedup();
                    // Nucleo counts graphemes; StyledText expects UTF-8 byte ranges.
                    text.grapheme_indices(true)
                        .enumerate()
                        .filter(|(i, _)| positions.binary_search(&(*i as u32)).is_ok())
                        .map(|(_, (start, grapheme))| {
                            offset + start..offset + start + grapheme.len()
                        })
                        .collect()
                };
                Hit {
                    path: file.path.clone(),
                    label,
                    is_recent: file.recent.is_some(),
                    highlights,
                }
            })
            .collect()
    }
}

fn basename(label: &str) -> &str {
    label.rsplit('/').next().unwrap()
}

// Show absolute paths for loose files without letting arbitrary ancestors
// (such as a user name) match every sibling in an ordinary fuzzy search.
fn match_path(label: &str) -> &str {
    if Path::new(label).is_absolute()
        && let Some((parent, _)) = label.rsplit_once('/')
        && let Some(separator) = parent.rfind('/')
    {
        return &label[separator + 1..];
    }
    label
}

pub(super) async fn run(
    rx: Receiver<Request>,
    tx: Sender<Update>,
    active: Option<PathBuf>,
    scope: Arc<Scope>,
) {
    let mut files = Vec::new();
    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let mut query = String::new();
    let mut search = Some(Search::new(""));
    let mut finished = false;
    let mut error = None;
    let mut changed = false;
    while let Ok(first) = rx.recv().await {
        let mut latest_query = None;
        for request in std::iter::once(first).chain(std::iter::from_fn(|| rx.try_recv().ok())) {
            match request {
                Request::Query(text) => latest_query = Some(text),
                Request::Files(batch) => {
                    changed |= files.is_empty() || !query.is_empty();
                    files.extend(batch);
                }
                Request::Finished(result) => {
                    finished = true;
                    error = result.err();
                    changed = true;
                }
            }
        }
        if let Some(text) = latest_query {
            query = text;
            changed = true;
            let next = Search::new(&query);
            // Resolve only the latest input on this worker. A real file wins
            // immediately, even before the first scan batch has arrived.
            if next.absolute
                && let Some(hit) = scope.absolute_hit(Path::new(&next.text))
            {
                search = None;
                if tx
                    .try_send(Update {
                        query: query.clone(),
                        matches: vec![hit],
                        finished: true,
                        error: error.take(),
                    })
                    .is_err()
                {
                    return;
                }
                continue;
            }
            search = Some(next);
        }
        // Still collect batches for subsequent queries, but don't let them
        // replace an exact path with prefix matches or a duplicate row.
        let Some(search) = &mut search else { continue };
        while search.scanned < files.len() {
            if tx.is_closed() {
                return;
            }
            search.extend(&files, active.as_deref(), &mut matcher);
            if !rx.is_empty() {
                break;
            }
        }
        if changed && rx.is_empty() {
            changed = false;
            let matches = search.hits(&files, &mut matcher);
            if tx
                .try_send(Update {
                    query: query.clone(),
                    matches,
                    finished,
                    error: error.take(),
                })
                .is_err()
            {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(label: &str) -> Candidate {
        Candidate {
            label: label.to_owned(),
            path: label.into(),
            recent: None,
        }
    }

    #[test]
    fn ranking_across_batches_prefers_names_to_directories_and_retains_only_top_hits() {
        let mut files = (0..BATCH_SIZE)
            .map(|i| candidate(&format!("design/file-{i}.md")))
            .collect::<Vec<_>>();
        let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
        let mut search = Search::new("design");
        search.extend(&files, None, &mut matcher);
        files.extend(
            [
                "Design Notes.md",
                "other/design.md",
                "here/design.md",
                "design",
            ]
            .map(candidate),
        );
        search.extend(&files, Some(Path::new("here/a.md")), &mut matcher);
        let hits = search.hits(&files, &mut matcher);
        assert_eq!(hits.len(), LIMIT);
        assert_eq!(hits[0].label, "design");
        assert_eq!(hits[1].label, "here/design.md");
        assert_eq!(hits[2].label, "other/design.md");
        assert_eq!(hits[3].label, "Design Notes.md");
    }

    #[test]
    fn path_matches_highlight_whole_graphemes_in_utf8_and_parse_only_numeric_suffixes() {
        assert_eq!(
            parse_query("C:\\docs\\guide.md:42"),
            ("C:\\docs\\guide.md", Some(41))
        );
        assert_eq!(parse_query("note:draft"), ("note:draft", None));
        let files = [candidate("研究/👩‍💻方案.md")];
        let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
        let mut search = Search::new("研/👩‍💻案:3");
        search.extend(&files, None, &mut matcher);
        let hits = search.hits(&files, &mut matcher);
        let matched: String = hits[0]
            .highlights
            .iter()
            .map(|r| &hits[0].label[r.clone()])
            .collect();
        assert_eq!(matched, "研/👩‍💻案");
    }
}
