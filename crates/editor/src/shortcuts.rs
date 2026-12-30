use super::*;
use settings::shortcuts::Shortcut;
use ui::content_zoom::{self, Zoom};

#[derive(Clone, Debug, PartialEq, serde::Deserialize, gpui::Action)]
#[action(namespace = editor, no_json)]
pub(super) enum EditorShortcut {
    Find,
    Replace,
    NextMatch,
    PreviousMatch,
    Bold,
    AddComment,
    Italic,
    InsertTable,
    ToggleSource,
    FormatToolbar,
    SelectNextOccurrence,
    SelectAllOccurrences,
    AddCursorAbove,
    AddCursorBelow,
}

pub fn init_shortcuts(cx: &mut App) {
    use EditorShortcut::*;
    content_zoom::init_shortcuts(cx);
    ui::menu::init_shortcuts(cx);
    let editor = Some("Editor");
    let document = Some("Editor && DocumentFocus");
    let search = Some("Editor && SearchOpen");
    settings::shortcuts::register(
        cx,
        [
            Shortcut::new("app_menu.find", Find, editor, &["ctrl-f", "cmd-f"]),
            Shortcut::new(
                "app_menu.replace",
                Replace,
                editor,
                if cfg!(target_os = "macos") {
                    &["cmd-shift-h", "ctrl-h"]
                } else {
                    &["ctrl-h", "cmd-h"]
                },
            ),
            Shortcut::new(
                "app_menu.next_match",
                NextMatch,
                search,
                &["f3", "ctrl-g", "cmd-g"],
            ),
            Shortcut::new(
                "app_menu.previous_match",
                PreviousMatch,
                search,
                &["shift-f3", "ctrl-shift-g", "cmd-shift-g"],
            ),
            Shortcut::new("editor.bold", Bold, document, &["ctrl-b", "cmd-b"]),
            Shortcut::new(
                "comments.new",
                AddComment,
                document,
                &["ctrl-alt-m", "cmd-alt-m"],
            ),
            Shortcut::new("editor.italic", Italic, document, &["ctrl-i", "cmd-i"]),
            Shortcut::new("editor.table", InsertTable, document, &["ctrl-t", "cmd-t"]),
            Shortcut::new(
                "app_menu.source",
                ToggleSource,
                document,
                &["ctrl-/", "cmd-/"],
            ),
            Shortcut::new(
                "shortcuts.format_toolbar",
                FormatToolbar,
                editor,
                &["ctrl-m"],
            ),
            Shortcut::new(
                "shortcuts.select_next_occurrence",
                SelectNextOccurrence,
                document,
                &["ctrl-d", "cmd-d"],
            ),
            Shortcut::new(
                "shortcuts.select_all_occurrences",
                SelectAllOccurrences,
                document,
                &["ctrl-f2", "cmd-f2"],
            ),
            Shortcut::new(
                "shortcuts.add_cursor_above",
                AddCursorAbove,
                document,
                &["alt-shift-up", "cmd-alt-up"],
            ),
            Shortcut::new(
                "shortcuts.add_cursor_below",
                AddCursorBelow,
                document,
                &["alt-shift-down", "cmd-alt-down"],
            ),
        ],
    );
}

impl Editor {
    pub(super) fn standalone_document_focused(&self, window: &Window) -> bool {
        self.embedded.is_none() && self.mermaid_inspector.is_none() && self.focus.is_focused(window)
    }

    pub(super) fn zoom_document(
        &mut self,
        action: &Zoom,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.standalone_document_focused(window) {
            cx.propagate();
            return;
        }
        let delta = match action {
            Zoom::In => 10,
            Zoom::Out => -10,
        };
        let percent = self
            .document_zoom_percent
            .saturating_add_signed(delta)
            .clamp(50, 200);
        if percent != self.document_zoom_percent {
            self.document_zoom_percent = percent;
            cx.notify();
        }
    }

    pub(super) fn run_shortcut(
        &mut self,
        action: &EditorShortcut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_lines(cx);
        use EditorShortcut::*;
        if *action == FormatToolbar {
            self.toggle_format_toolbar(window, cx);
            return;
        }
        if self.toolbar_visible && self.toolbar.focus.is_focused(window) {
            cx.propagate();
            return;
        }
        match action {
            Find | Replace => self.open_search(*action == Replace, window, cx),
            NextMatch | PreviousMatch if self.search.open => {
                self.navigate_search(*action == PreviousMatch, cx);
                cx.notify();
            }
            SelectNextOccurrence | SelectAllOccurrences if self.focus.is_focused(window) => {
                let occurrences = if *action == SelectAllOccurrences {
                    ::vim::Occurrences::All
                } else {
                    ::vim::Occurrences::Add { backward: false }
                };
                self.select_occurrences(1, occurrences, cx);
            }
            AddCursorAbove | AddCursorBelow if self.focus.is_focused(window) => {
                self.add_cursor_vertically(*action == AddCursorBelow, cx);
            }
            AddComment
                if self.focus.is_focused(window) && self.supports_command(Command::AddComment) =>
            {
                self.execute(Command::AddComment, cx);
            }
            Bold | Italic | InsertTable | ToggleSource if self.focus.is_focused(window) => {
                self.execute(
                    match action {
                        Bold => Command::Bold,
                        Italic => Command::Italic,
                        InsertTable => Command::InsertTable,
                        _ => Command::Source,
                    },
                    cx,
                );
                cx.notify();
            }
            _ => cx.propagate(),
        }
    }
}
