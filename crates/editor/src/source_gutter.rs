//! Source line numbers share the row's font and never participate in its text layout.
use super::*;
use crate::surface::PaintedRow;
use editor_layout::TextLayout;
use language::{Alignment, RichLine};

impl Editor {
    fn gutter_label(&self, text: String, window: &mut Window, theme: &theme::Theme) -> TextLayout {
        TextLayout::with_typography(
            &RichLine {
                text,
                ..Default::default()
            },
            0,
            true,
            false,
            px(f32::MAX),
            Alignment::Left,
            window,
            &theme::Theme {
                editor_text: theme.line_number,
                ..*theme
            },
            &self.typography,
        )
    }

    fn line_number_label(
        &self,
        line: usize,
        window: &mut Window,
        theme: &theme::Theme,
    ) -> TextLayout {
        let text = if self.embedded.is_some() {
            line.to_string()
        } else {
            format!("{line:>6}")
        };
        self.gutter_label(text, window, theme)
    }

    fn sticky_number_gap(&self) -> Pixels {
        px(self.typography.font_size(true, 0) / 2.)
    }

    pub(super) fn measure_source_gutter(
        &self,
        window: &mut Window,
        theme: &theme::Theme,
    ) -> Pixels {
        let lines = self.buffer.rope().len_lines();
        if self.embedded.is_none() {
            let label = self.line_number_label(lines, window, theme);
            return (label.unwrapped_width() + px(16.)).max(px(GUTTER));
        }
        // The paper already has margins. Reserve just the digit column and a gap;
        // a proportional code font need not give every digit the same advance.
        let sample = self.gutter_label("0123456789".into(), window, theme);
        let digit_width = (0..10)
            .map(|i| sample.position(i + 1).x - sample.position(i).x)
            .fold(px(0.), Pixels::max);
        digit_width * (lines.ilog10() + 1) as f32 + self.sticky_number_gap()
    }

    pub(super) fn source_line_number(
        &self,
        row: &PaintedRow,
        pane_left: Pixels,
        window: &mut Window,
        theme: &theme::Theme,
    ) -> (TextLayout, Point<Pixels>) {
        let label = self.line_number_label(row.row + 1, window, theme);
        let x = if self.embedded.is_some() {
            row.bounds.left() - self.sticky_number_gap() - label.unwrapped_width()
        } else {
            pane_left + px(4.)
        };
        (label, point(x, row.origin.y))
    }
}
