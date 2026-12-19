//! A paint-only prompt for the first line of an empty Markdown document.
use super::*;
use editor_layout::TextLayout;

#[cfg(test)]
#[path = "empty_document_hint_tests.rs"]
mod tests;

impl Editor {
    fn empty_document_hint(
        &self,
        caret: Bounds<Pixels>,
        window: &Window,
        cx: &App,
    ) -> Option<(Point<Pixels>, String)> {
        if self.buffer.rope().len_chars() != 0
            || !self.is_markdown()
            || !window.is_window_active()
            || !self.focus.is_focused(window)
            || self.marked.is_some()
            || self.loading
            || self.selection_drag.is_some()
            || self.toolbar_visible
            || self.context_menu.is_some()
            || self.mermaid_inspector.is_some()
        {
            return None;
        }
        let x = match self.vim.mode() {
            None => caret.left(),
            Some(vim::Mode::Normal) => caret.right(),
            Some(_) => return None,
        };
        let keys = settings::shortcuts::hint("shortcuts.format_toolbar", cx)?;
        Some((
            point(x + px(4.), caret.top()),
            i18n::t!("editor.empty_hint", keys = keys),
        ))
    }

    pub(super) fn paint_empty_document_hint(
        &self,
        caret: Bounds<Pixels>,
        row_right: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some((origin, text)) = self.empty_document_hint(caret, window, cx) else {
            return;
        };
        let bounds = Bounds::new(
            origin,
            size((row_right - origin.x).max(px(0.)), caret.size.height),
        );
        let mut theme = self.document_theme(cx);
        // Keep the prompt subordinate to prose in both light and dark themes.
        theme.editor_text =
            u32::from(rgb(theme.background).blend(rgb(theme.muted).opacity(0.6))) >> 8;
        let mut typography = self.typography.clone();
        typography.buffer_font_size = (typography.buffer_font_size * 3 / 4).max(8);
        typography.code_font_size = (typography.code_font_size * 3 / 4).max(8);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            TextLayout::with_typography(
                &language::RichLine {
                    text,
                    ..Default::default()
                },
                0,
                self.source_mode,
                false,
                bounds.size.width,
                language::Alignment::Left,
                window,
                &theme,
                &typography,
            )
            .paint(origin, window, cx);
        });
    }
}
