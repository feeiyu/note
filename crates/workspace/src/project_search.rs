//! Search saved, editable text using the same matcher and searcher as ripgrep.
use crate::document_view::DocumentKind;
use grep_matcher::{Captures, LineTerminator, Matcher};
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{Searcher, SearcherBuilder, Sink, SinkMatch};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, HashSet},
    fs,
    io::{self, Read},
    ops::Range,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;
const MAX_MATCHES: usize = 2_000;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Scope {
    Folders(Vec<PathBuf>),
    OpenFiles(Vec<PathBuf>),
}

impl Scope {
    pub fn is_empty(&self) -> bool {
        matches!(self, Self::OpenFiles(files) if files.is_empty())
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Options {
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Query {
    pub scope: Scope,
    pub text: String,
    pub include: String,
    pub exclude: String,
    pub options: Options,
}

#[derive(Default)]
pub(super) struct Results {
    pub files: Vec<FileMatches>,
    pub count: usize,
    pub truncated: bool,
    pub oversized: usize,
    pub errors: FileErrors,
}

pub(super) struct FileMatches {
    pub path: PathBuf,
    pub label: PathBuf,
    pub hits: Vec<Hit>,
    fingerprint: [u8; 32],
}

pub(super) struct Hit {
    pub line: usize,
    pub columns: Range<usize>,
    pub preview: String,
    pub highlight: Range<usize>,
    line_bytes: Range<usize>,
}

#[derive(Default)]
pub(super) struct FileErrors {
    pub count: usize,
    pub first: Option<i18n::Message>,
}

impl FileErrors {
    fn record(&mut self, path: &Path, error: io::Error) {
        self.count += 1;
        self.first.get_or_insert_with(|| {
            let message = error
                .get_ref()
                .and_then(|cause| cause.downcast_ref::<i18n::Message>())
                .cloned()
                .unwrap_or_else(|| error.to_string().into());
            i18n::Message::new("project_search.file_error")
                .arg("path", path.display().to_string())
                .arg("error", message)
        });
    }
}

impl Hit {
    fn new(line: usize, offset: usize, text: &str, columns: Range<usize>) -> Self {
        // Keep a bounded excerpt even for single-line minified files. Its
        // offsets are separate from the source range used to reveal or edit.
        let start = text.floor_char_boundary(columns.start.saturating_sub(48));
        let end = text.floor_char_boundary((columns.start + 160).min(text.len()));
        let mut preview = String::new();
        if start > 0 {
            preview.push('…');
        }
        let highlight =
            preview.len() + columns.start - start..preview.len() + columns.end.min(end) - start;
        preview.push_str(&text[start..end]);
        if end < text.len() {
            preview.push('…');
        }
        Self {
            line,
            columns,
            preview,
            highlight,
            line_bytes: offset..offset + text.len(),
        }
    }
}

impl Query {
    fn matcher(&self) -> Result<RegexMatcher, i18n::Message> {
        RegexMatcherBuilder::new()
            .fixed_strings(!self.options.regex)
            .case_insensitive(!self.options.case)
            .word(self.options.word)
            // Ripgrep uses line anchors without enabling cross-line matching.
            .multi_line(true)
            .crlf(true)
            .build(&self.text)
            .map_err(|error| {
                i18n::Message::new("project_search.pattern_error").arg("error", error.to_string())
            })
    }
}

fn glob_patterns(text: &str) -> impl Iterator<Item = &str> {
    let (mut braces, mut class, mut escaped) = (0usize, false, false);
    text.split(move |c| {
        if std::mem::take(&mut escaped) {
            return false;
        }
        match c {
            '\\' => escaped = true,
            '[' => class = true,
            ']' => class = false,
            '{' if !class => braces += 1,
            '}' if !class => braces = braces.saturating_sub(1),
            ',' if braces == 0 && !class => return true,
            _ => {}
        }
        false
    })
    .map(str::trim)
    .filter(|glob| !glob.is_empty())
}

fn parse_globs(text: &str, label: &'static str) -> Result<Gitignore, i18n::Message> {
    let invalid = |error: ignore::Error| i18n::Message::new(label).arg("error", error.to_string());
    let mut builder = GitignoreBuilder::new("");
    builder.allow_unclosed_class(false);
    for glob in glob_patterns(text) {
        // The two fields determine polarity, not gitignore comments/negation.
        if let Some(relative) = glob.strip_prefix("./") {
            builder.add_line(None, &format!("/{relative}"))
        } else if glob.starts_with(['!', '#']) {
            builder.add_line(None, &format!("\\{glob}"))
        } else {
            builder.add_line(None, glob)
        }
        .map_err(invalid)?;
    }
    builder.build().map_err(invalid)
}

enum Contents {
    Text(String),
    Other,
    Oversized,
}

fn read_text(path: &Path) -> io::Result<Contents> {
    let metadata = path.symlink_metadata()?;
    if !metadata.is_file() {
        return Ok(Contents::Other);
    }
    // Don't allocate or decode files Note opens in a different kind of tab.
    if !matches!(
        DocumentKind::for_path(path),
        DocumentKind::Markdown | DocumentKind::PlainText
    ) {
        return Ok(Contents::Other);
    }
    if metadata.len() > MAX_FILE_BYTES as u64 {
        return Ok(Contents::Oversized);
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_FILE_BYTES {
        return Ok(Contents::Oversized);
    }
    if bytes.contains(&0) {
        return Ok(Contents::Other);
    }
    // Validate the entire file, not only the lines where ripgrep finds hits.
    Ok(String::from_utf8(bytes).map_or(Contents::Other, Contents::Text))
}

struct CollectHits<'a> {
    matcher: &'a RegexMatcher,
    stop: &'a AtomicBool,
    capacity: usize,
    hits: Vec<Hit>,
    truncated: bool,
}

impl Sink for CollectHits<'_> {
    type Error = io::Error;

    fn matched(&mut self, _: &Searcher, matched: &SinkMatch<'_>) -> io::Result<bool> {
        if self.stop.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let text = std::str::from_utf8(matched.bytes()).map_err(io::Error::other)?;
        let line = text
            .strip_suffix('\n')
            .map_or(text, |line| line.strip_suffix('\r').unwrap_or(line));
        let line_number = matched.line_number().unwrap() as usize - 1;
        self.matcher
            .find_iter(line.as_bytes(), |range| {
                let range = range.start()..range.end();
                if !line.is_char_boundary(range.start) || !line.is_char_boundary(range.end) {
                    return true;
                }
                if self.hits.len() == self.capacity {
                    self.truncated = true;
                    return false;
                }
                self.hits.push(Hit::new(
                    line_number,
                    matched.absolute_byte_offset() as usize,
                    line,
                    range,
                ));
                true
            })
            .map_err(io::Error::other)?;
        Ok(!self.truncated)
    }
}

struct Search<'a> {
    include: Gitignore,
    exclude: Gitignore,
    matcher: RegexMatcher,
    searcher: Searcher,
    stop: &'a AtomicBool,
    seen: HashSet<PathBuf>,
    results: Results,
}

impl Search<'_> {
    fn file(
        &mut self,
        path: &Path,
        relative: &Path,
        label_root: Option<&std::ffi::OsStr>,
    ) -> io::Result<()> {
        if crate::document_view::DocumentKind::is_comment_file(path)
            || (!self.include.is_empty()
                && !self
                    .include
                    .matched_path_or_any_parents(relative, false)
                    .is_ignore())
            || self.exclude.matched(relative, false).is_ignore()
            || self.seen.contains(path)
        {
            return Ok(());
        }
        let contents = match read_text(path)? {
            Contents::Text(text) => text,
            Contents::Other => return Ok(()),
            Contents::Oversized => {
                self.results.oversized += 1;
                return Ok(());
            }
        };
        let mut sink = CollectHits {
            matcher: &self.matcher,
            stop: self.stop,
            capacity: MAX_MATCHES - self.results.count,
            hits: Vec::new(),
            truncated: false,
        };
        self.searcher
            .search_slice(&self.matcher, contents.as_bytes(), &mut sink)?;
        self.results.truncated |= sink.truncated;
        if !sink.hits.is_empty() && !self.stop.load(Ordering::Relaxed) {
            self.seen.insert(path.to_owned());
            self.results.count += sink.hits.len();
            self.results.files.push(FileMatches {
                path: path.to_owned(),
                label: label_root.map_or_else(
                    || relative.to_owned(),
                    |name| Path::new(name).join(relative),
                ),
                hits: sink.hits,
                fingerprint: Sha256::digest(contents).into(),
            });
        }
        Ok(())
    }

    fn done(&self) -> bool {
        self.results.truncated || self.stop.load(Ordering::Relaxed)
    }
}

pub(super) fn search(query: &Query, stop: &AtomicBool) -> Result<Results, i18n::Message> {
    let mut search = Search {
        include: parse_globs(&query.include, "project_search.include_error")?,
        exclude: parse_globs(&query.exclude, "project_search.exclude_error")?,
        matcher: query.matcher()?,
        searcher: SearcherBuilder::new()
            .line_number(true)
            .line_terminator(LineTerminator::crlf())
            .bom_sniffing(false)
            .build(),
        stop,
        seen: HashSet::new(),
        results: Results::default(),
    };
    match &query.scope {
        Scope::Folders(roots) => {
            'roots: for root in roots {
                let label_root = if roots.len() > 1 {
                    root.file_name()
                } else {
                    None
                };
                let exclude = search.exclude.clone();
                let filter_root = root.clone();
                let walker = ignore::WalkBuilder::new(root)
                    .require_git(false)
                    .add_custom_ignore_filename(".rgignore")
                    .filter_entry(move |entry| {
                        // Only prune directories here. All files (including
                        // explicitly opened files) take the same filter path.
                        entry.depth() == 0
                            || !entry.file_type().is_some_and(|kind| kind.is_dir())
                            || !exclude
                                .matched(
                                    entry
                                        .path()
                                        .strip_prefix(&filter_root)
                                        .unwrap_or(entry.path()),
                                    true,
                                )
                                .is_ignore()
                    })
                    .build();
                for entry in walker {
                    if search.done() {
                        break 'roots;
                    }
                    let entry = match entry {
                        Ok(entry) => entry,
                        Err(error) => {
                            search.results.errors.record(root, io::Error::other(error));
                            continue;
                        }
                    };
                    if !entry.file_type().is_some_and(|kind| kind.is_file()) {
                        continue;
                    }
                    let path = entry.path();
                    let Ok(relative) = path.strip_prefix(root) else {
                        continue;
                    };
                    if let Err(error) = search.file(path, relative, label_root) {
                        search.results.errors.record(path, error);
                    }
                }
            }
        }
        Scope::OpenFiles(files) => {
            for path in files {
                if search.done() {
                    break;
                }
                let Some(name) = path.file_name() else {
                    continue;
                };
                let result = path
                    .canonicalize()
                    .and_then(|canonical| search.file(&canonical, Path::new(name), None));
                if let Err(error) = result {
                    search.results.errors.record(path, error);
                }
            }
        }
    }
    search
        .results
        .files
        .sort_by(|a, b| a.label.cmp(&b.label).then_with(|| a.path.cmp(&b.path)));
    Ok(search.results)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct MatchIndex {
    pub file: usize,
    pub hit: usize,
}

#[derive(Clone, Copy)]
pub(super) enum Replace {
    One(MatchIndex),
    All,
}

impl Replace {
    pub fn includes(self, file: usize) -> bool {
        match self {
            Self::One(index) => index.file == file,
            Self::All => true,
        }
    }
}

#[derive(Default)]
pub(super) struct ReplaceReport {
    pub matches: usize,
    pub files: usize,
    pub busy: usize,
    pub changed: usize,
    pub errors: FileErrors,
}

/// Each file is re-read and must still be the exact version shown in the
/// results. A failure in one file never causes a write to that file.
pub(super) fn replace(
    query: &Query,
    results: &Results,
    target: Replace,
    replacement: &str,
    busy: BTreeSet<usize>,
) -> Result<ReplaceReport, i18n::Message> {
    let matcher = query.matcher()?;
    let mut report = ReplaceReport {
        busy: busy.len(),
        ..Default::default()
    };
    for (file_index, file) in results.files.iter().enumerate() {
        if !target.includes(file_index) || busy.contains(&file_index) {
            continue;
        }
        let hits = match target {
            Replace::One(index) => &file.hits[index.hit..=index.hit],
            Replace::All => file.hits.as_slice(),
        };
        match replace_file(&matcher, query.options.regex, file, hits, replacement) {
            Ok(Some(0)) => {}
            Ok(Some(count)) => {
                report.files += 1;
                report.matches += count;
            }
            Ok(None) => report.changed += 1,
            Err(error) => report.errors.record(&file.path, error),
        }
    }
    Ok(report)
}

fn replace_file(
    matcher: &RegexMatcher,
    regex: bool,
    file: &FileMatches,
    hits: &[Hit],
    replacement: &str,
) -> io::Result<Option<usize>> {
    // Do not follow a path that has become a symlink (including ancestors).
    match file.path.canonicalize() {
        Ok(canonical) if canonical == file.path => {}
        Ok(_) => return Ok(None),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    }
    let Contents::Text(source) = read_text(&file.path)? else {
        return Ok(None);
    };
    if <[u8; 32]>::from(Sha256::digest(&source)) != file.fingerprint {
        return Ok(None);
    }
    let mut updated = Vec::new();
    let mut previous = 0;
    let mut captures = matcher.new_captures().map_err(io::Error::other)?;
    let mut count = 0;
    for hit in hits {
        let start = hit.line_bytes.start + hit.columns.start;
        let end = hit.line_bytes.start + hit.columns.end;
        updated.extend_from_slice(&source.as_bytes()[previous..start]);
        let replacement_start = updated.len();
        if regex {
            let line = &source.as_bytes()[hit.line_bytes.clone()];
            if !matcher
                .captures_at(line, hit.columns.start, &mut captures)
                .map_err(io::Error::other)?
                || !captures
                    .get(0)
                    .is_some_and(|m| (m.start()..m.end()) == hit.columns)
            {
                return Ok(None);
            }
            captures.interpolate(
                |name| matcher.capture_index(name),
                line,
                replacement.as_bytes(),
                &mut updated,
            );
        } else {
            updated.extend_from_slice(replacement.as_bytes());
        }
        count += usize::from(updated[replacement_start..] != source.as_bytes()[start..end]);
        previous = end;
        check_replacement_size(updated.len())?;
    }
    if count > 0 {
        check_replacement_size(updated.len().saturating_add(source.len() - previous))?;
        updated.extend_from_slice(&source.as_bytes()[previous..]);
        let updated = String::from_utf8(updated).map_err(io::Error::other)?;
        let buffer = text::Buffer::new(text::Rope::from_str(&updated));
        text::save(&buffer.snapshot(), &file.path)?;
    }
    Ok(Some(count))
}

fn check_replacement_size(bytes: usize) -> io::Result<()> {
    if bytes > MAX_FILE_BYTES {
        Err(io::Error::other(i18n::Message::new(
            "project_search.replacement_too_large",
        )))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope() -> (tempfile::TempDir, PathBuf, Query) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let query = Query {
            scope: Scope::Folders(vec![root.clone()]),
            text: "cat".into(),
            include: String::new(),
            exclude: String::new(),
            options: Options::default(),
        };
        (dir, root, query)
    }

    fn write(root: &Path, path: &str, content: impl AsRef<[u8]>) -> PathBuf {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }

    fn run(query: &Query) -> Results {
        search(query, &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn match_options_use_ripgrep_and_report_unicode_byte_columns() {
        let (_dir, root, mut query) = scope();
        write(
            &root,
            "note.md",
            "\u{feff}Cat\r\n😀猫 Cat cat bobcat cat.\r\n",
        );
        let results = run(&query);
        assert_eq!(results.count, 5);
        let hits = &results.files[0].hits;
        assert_eq!((hits[0].line, hits[0].columns.clone()), (0, 3..6));
        assert_eq!((hits[1].line, hits[1].columns.clone()), (1, 8..11));
        assert_eq!(&hits[1].preview[hits[1].highlight.clone()], "Cat");
        query.options.word = true;
        assert_eq!(run(&query).count, 4);
        query.options.case = true;
        assert_eq!(run(&query).count, 2);
        query.text = "cat.".into();
        assert_eq!(run(&query).count, 1);
        query.options.regex = true;
        query.options.word = false;
        query.text = "c.t".into();
        assert_eq!(run(&query).count, 3);
        query.text = "[".into();
        assert!(search(&query, &AtomicBool::new(false)).is_err());
    }

    #[test]
    fn scopes_and_path_filters_skip_ignored_non_text_and_overlapping_roots() {
        let (_dir, root, mut query) = scope();
        let keep = write(&root, "src/lib.rs", "cat");
        let guide = write(&root, "docs/笔记.md", "cat");
        for (name, content) in [
            ("vendor/src/lib.rs", "cat"),
            ("src/.hidden.rs", "cat"),
            ("src/ignored.rs", "cat"),
            ("docs/ignored.md", "cat"),
            ("docs/rgignored.md", "cat"),
            ("docs/image.svg", "<svg>cat</svg>"),
            ("docs/board.excalidraw.md", "cat"),
            ("docs/guide.MD.comments.json", "cat"),
            ("docs/nul.md", "cat\n\0"),
            ("docs/deps.lock", "cat"),
            (".gitignore", "ignored.rs\n"),
            (".ignore", "ignored.md\n"),
            (".rgignore", "rgignored.md\n"),
        ] {
            write(&root, name, content);
        }
        write(&root, "docs/invalid.md", b"cat\n\xFF");
        write(&root, "docs/readme", "cat");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&keep, root.join("docs/link.md")).unwrap();
        query.scope = Scope::Folders(vec![root.clone(), root.join("src")]);
        query.include = " *.{rs,md}, *.svg, *.lock, ,".into();
        for exclusion in ["./vendor/**, *.lock", "vendor/, *.lock"] {
            query.exclude = exclusion.into();
            let results = run(&query);
            assert_eq!(results.count, 2);
            assert_eq!(results.errors.count, 0);
            assert_eq!(
                results
                    .files
                    .iter()
                    .map(|file| &file.path)
                    .collect::<BTreeSet<_>>(),
                [&keep, &guide].into()
            );
        }
        query.exclude = "[".into();
        assert!(search(&query, &AtomicBool::new(false)).is_err());

        query.scope = Scope::OpenFiles(vec![guide.clone()]);
        query.exclude.clear();
        let results = run(&query);
        assert_eq!(results.count, 1);
        assert_eq!(results.files[0].path, guide);
        query.exclude = "*.md".into();
        assert_eq!(run(&query).count, 0);
    }

    #[test]
    fn replacement_preserves_crlf_and_refuses_a_changed_file() {
        let (_dir, root, mut query) = scope();
        let file = write(&root, "matches.md", "前é12\r\né34\nunrelated");
        let changed = write(&root, "stale.md", "é56\r\n");
        let busy = write(&root, "busy.md", "é78\n");
        query.text = r"(?<name>é)(\d+)$".into();
        query.options.regex = true;
        let results = run(&query);
        assert_eq!(results.count, 4);
        let index = results
            .files
            .iter()
            .position(|group| group.path == file)
            .unwrap();
        let report = replace(
            &query,
            &results,
            Replace::One(MatchIndex {
                file: index,
                hit: 0,
            }),
            "${name}=$2$$",
            BTreeSet::new(),
        )
        .unwrap();
        assert_eq!((report.matches, report.files), (1, 1));
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "前é=12$\r\né34\nunrelated"
        );

        let results = run(&query);
        fs::write(&changed, "é99\r\n").unwrap(); // Same length, but not the confirmed content.
        let busy_index = results
            .files
            .iter()
            .position(|group| group.path == busy)
            .unwrap();
        let report = replace(&query, &results, Replace::All, "", [busy_index].into()).unwrap();
        assert_eq!(
            (report.matches, report.files, report.changed, report.busy),
            (1, 1, 1, 1)
        );
        assert_eq!(fs::read_to_string(file).unwrap(), "前é=12$\r\n\nunrelated");
        assert_eq!(fs::read_to_string(changed).unwrap(), "é99\r\n");
        assert_eq!(fs::read_to_string(busy).unwrap(), "é78\n");
    }

    #[test]
    fn zero_width_matches_are_bounded_and_literal_dollars_are_not_expanded() {
        let (_dir, root, mut query) = scope();
        let path = write(&root, "file", "cat\n".repeat(MAX_MATCHES + 2));
        query.text = "^".into();
        query.options.regex = true;
        let results = run(&query);
        assert_eq!(results.count, MAX_MATCHES);
        assert!(results.truncated);
        assert_eq!(results.files[0].hits[MAX_MATCHES - 1].columns, 0..0);

        fs::write(&path, "cat cat").unwrap();
        query.text = "cat".into();
        query.options.regex = false;
        let report = replace(&query, &run(&query), Replace::All, "$1", BTreeSet::new()).unwrap();
        assert_eq!(report.matches, 2);
        assert_eq!(fs::read_to_string(path).unwrap(), "$1 $1");
        let cancelled = search(&query, &AtomicBool::new(true)).unwrap();
        assert_eq!(cancelled.count, 0);
    }
}
