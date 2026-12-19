//! Navigation targets in rendered Markdown. Local files never go to the OS URL opener.
use super::*;
use percent_encoding::percent_decode_str;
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

impl Editor {
    pub(super) fn follow_link(&mut self, target: Target, cx: &mut Context<Self>) {
        match target {
            Target::External(url) => cx.open_url(&url),
            Target::Heading(heading) => self.reveal_link_heading(heading, true, cx),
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
    pub fn reveal_link_heading(&mut self, heading: String, record: bool, cx: &mut Context<Self>) {
        self.begin_navigation(cx);
        if self.loading || self.outline_revision != Some(self.buffer.snapshot().revision) {
            self.navigation.pending = Some(history::Pending::Heading { heading, record });
            return;
        }
        if let Some(row) = language::heading_line(&self.outline, &heading) {
            self.code_language = None;
            self.pending_scroll = None;
            self.reveal_heading_row(row, record, cx);
        } else {
            self.status = i18n::t!("status.link_heading_missing", heading = heading);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Target;

    #[gpui::test]
    fn link_waits_for_a_current_outline_and_uses_rendered_titles(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let source = "# **安装** Guide\n\n# 安装 Guide";
        let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, source, |_| {});
        editor.update(visual, |editor, cx| {
            let snapshot = editor.buffer.snapshot();
            let tree = language::parse(&mut language::markdown_parser(), &snapshot, None);
            editor.outline = language::collect_outline(&tree, &snapshot).into();
            editor.outline_revision = None;
            editor.follow_link(Target::parse("#安装-Guide-1").unwrap(), cx);
            assert!(editor.navigation.pending.is_some());
            assert_eq!(snapshot.rope.char_to_line(editor.cursor), 0);
            editor.outline_revision = Some(snapshot.revision);
            editor.apply_pending_navigation(cx);
            assert!(editor.navigation.pending.is_none());
            assert_eq!(snapshot.rope.char_to_line(editor.cursor), 2);
        });
    }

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
}
