//! Navigation targets in rendered Markdown. Local files never go to the OS URL opener.
use super::*;
use percent_encoding::percent_decode_str;
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, PartialEq)]
pub(super) enum Target {
    External(String),
    Heading(String),
    Document(PathBuf, Option<String>),
}

fn decode(raw: &str) -> Option<String> {
    let value = percent_decode_str(raw).decode_utf8().ok()?;
    (!value.chars().any(char::is_control)).then(|| value.into_owned())
}

impl Target {
    pub(super) fn parse(destination: &str) -> Option<Self> {
        if let Some(url) = language::external_url(destination) {
            return Some(Self::External(url.to_owned()));
        }
        let (raw, fragment) = destination.split_once('#').unwrap_or((destination, ""));
        let heading = decode(fragment)?.to_lowercase();
        let heading = (!heading.is_empty()).then_some(heading);
        if raw.is_empty() {
            return heading.map(Self::Heading);
        }
        let mut path = if raw
            .get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("file://"))
        {
            let url = url::Url::parse(raw).ok()?;
            if url.host().is_some() || url.query().is_some() {
                return None;
            }
            url.to_file_path().ok()?
        } else {
            if raw.contains('?') {
                return None;
            }
            PathBuf::from(decode(raw)?)
        };
        let text = path.to_str()?;
        // Reject remote/protocol-relative links and URI schemes (except a native drive letter).
        let tail = if cfg!(windows) && path.is_absolute() && text.as_bytes().get(1) == Some(&b':') {
            &text[2..]
        } else {
            text
        };
        if tail.contains(':')
            || text.starts_with("//")
            || text.starts_with(r"\\")
            || text.chars().any(char::is_control)
            || text.ends_with(['/', '\\'])
            || path.file_name().is_none()
        {
            return None;
        }
        if path.extension().is_none() {
            path.set_extension("md");
        }
        (note_comments::storage::has_markdown_extension(&path)
            && !::drawing::file_format::is_drawing(&path))
        .then_some(Self::Document(path, heading))
    }
}

/// Assign unique anchors in outline order, using rendered titles rather than Markdown markup.
fn heading_line(headings: &[Heading], anchor: &str) -> Option<usize> {
    let mut used = HashMap::<String, usize>::new();
    for heading in headings {
        let base: String = heading
            .title
            .trim()
            .to_lowercase()
            .chars()
            .filter_map(|c| {
                if c.is_whitespace() {
                    Some('-')
                } else {
                    (c.is_alphanumeric() || matches!(c, '-' | '_')).then_some(c)
                }
            })
            .collect();
        let mut id = base.clone();
        if let Some(mut n) = used.get(&base).copied() {
            loop {
                n += 1;
                id = format!("{base}-{n}");
                if !used.contains_key(&id) {
                    break;
                }
            }
            used.insert(base, n);
        }
        if id == anchor {
            return Some(heading.line);
        }
        used.insert(id, 0);
    }
    None
}

impl Editor {
    pub(super) fn follow_link(&mut self, target: Target, cx: &mut Context<Self>) {
        match target {
            Target::External(url) => cx.open_url(&url),
            Target::Heading(heading) => self.reveal_link_heading(heading, cx),
            Target::Document(path, heading) => {
                let path = if path.is_absolute() {
                    path
                } else if let Some(parent) = self.path().and_then(Path::parent) {
                    parent.join(path)
                } else {
                    self.status = i18n::t!("status.link_save_first").into();
                    cx.notify();
                    return;
                };
                cx.emit(EditorEvent::OpenMarkdownLink { path, heading });
            }
        }
    }

    /// A newly opened tab may still be loading; never resolve against an old outline or disk copy.
    pub fn reveal_link_heading(&mut self, heading: String, cx: &mut Context<Self>) {
        self.pending_link_heading = Some(heading);
        self.apply_pending_link_heading(cx);
    }

    pub(super) fn apply_pending_link_heading(&mut self, cx: &mut Context<Self>) {
        if self.pending_link_heading.is_none()
            || self.loading
            || self.outline_revision != Some(self.buffer.snapshot().revision)
        {
            return;
        }
        let heading = self.pending_link_heading.take().unwrap();
        if let Some(row) = heading_line(&self.outline, &heading) {
            self.code_language = None;
            self.pending_scroll = None;
            self.reveal_heading_row(row, cx);
        } else {
            self.status = i18n::t!("status.link_heading_missing", heading = heading);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Heading, Target, heading_line};

    #[test]
    fn local_targets_decode_path_and_fragment_separately() {
        let target = Target::parse("../a%23b%20c#Quick-Start").unwrap();
        assert_eq!(
            target,
            Target::Document("../a#b c.md".into(), Some("quick-start".into()))
        );
        let path = std::env::current_dir().unwrap().join("安装 #1.md");
        let url = url::Url::from_file_path(&path).unwrap();
        assert_eq!(
            Target::parse(url.as_str()),
            Some(Target::Document(path.clone(), None))
        );
        assert_eq!(
            Target::parse(&path.with_file_name("guide.md").to_string_lossy()),
            Some(Target::Document(path.with_file_name("guide.md"), None))
        );
        for unsupported in [
            "javascript:x.md",
            "//host/f.md",
            "file://host/f.md",
            "raw.exe",
            "draw.excalidraw.md",
            "%00.md",
            "dir/",
            "",
        ] {
            assert_eq!(Target::parse(unsupported), None, "{unsupported}");
        }
    }

    #[test]
    fn anchors_remain_unique_when_titles_already_have_suffixes() {
        let headings: Vec<_> = ["A!", "A-1", "A", "A-1", "安装 Guide"]
            .into_iter()
            .enumerate()
            .map(|(line, title)| Heading {
                line,
                title: title.into(),
                ..Default::default()
            })
            .collect();
        for (line, anchor) in ["a", "a-1", "a-2", "a-1-1", "安装-guide"]
            .into_iter()
            .enumerate()
        {
            assert_eq!(heading_line(&headings, anchor), Some(line));
        }
        assert_eq!(heading_line(&headings, "none"), None);
    }
}
