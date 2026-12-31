use super::*;

#[derive(Clone, Copy)]
enum Shape {
    Disc,
    Ring,
    Square,
}

#[derive(Clone, Copy)]
pub(super) struct Bullet {
    pub(super) byte: usize,
    shape: Shape,
    em: Pixels,
    pub(super) color: Hsla,
}

/// Both standalone labels and inline chains use the same advances. Keep the
/// projection's byte indices (including the separator) for editing and wrapping.
#[derive(Default)]
pub(super) struct MarkerCells {
    pub(super) bullets: Vec<Bullet>,
    advances: Vec<(usize, Pixels)>,
}

impl MarkerCells {
    pub(super) fn reserve(
        rich: &RichLine,
        displayed: &mut String,
        em: Pixels,
        color: Hsla,
    ) -> Self {
        let mut cells = Self::default();
        for span in rich
            .spans
            .iter()
            .filter(|s| s.style == MarkdownStyle::ListMarker)
        {
            let mut padding = px(0.);
            for (offset, ch) in rich.text[span.bytes.clone()].char_indices() {
                let byte = span.bytes.start + offset;
                let range = byte..byte + ch.len_utf8();
                let shape = match &rich.text[range.clone()] {
                    "•" => Shape::Disc,
                    "◦" => Shape::Ring,
                    "▪" => Shape::Square,
                    " " => {
                        cells.advances.push((byte, em * 0.35 + padding));
                        padding = px(0.);
                        continue;
                    }
                    language::Projection::TASK_CELL => {
                        // Keep the checkbox's one-em slot, but place the unused
                        // part in the gap, outside the square's hit target.
                        let side = (em * 0.8).round();
                        cells.advances.push((byte, side));
                        padding = em - side;
                        continue;
                    }
                    _ => continue,
                };
                // A blank of the same UTF-8 length hides the font's bullet.
                displayed.replace_range(range, "\u{2002}");
                cells.advances.push((byte, em * 0.75));
                cells.bullets.push(Bullet {
                    byte,
                    shape,
                    em,
                    color,
                });
            }
        }
        cells
    }

    pub(super) fn insert(&mut self, at: usize, len: usize) {
        for (byte, _) in &mut self.advances {
            if *byte >= at {
                *byte += len;
            }
        }
        for bullet in &mut self.bullets {
            if bullet.byte >= at {
                bullet.byte += len;
            }
        }
    }

    /// Markers are always a prefix of the first line. Adjust the shaped
    /// positions before wrapping so paint, caret and hit testing agree.
    pub(super) fn apply(&self, line: &mut WrappedLine) {
        if self.advances.is_empty() {
            return;
        }
        let shaped = &line.unwrapped_layout;
        let mut cells = self.advances.iter().peekable();
        let mut runs = shaped.runs.clone();
        let mut shift = px(0.);
        for run in &mut runs {
            if cells.peek().is_none() {
                run.glyphs.translate(0, shift);
                continue;
            }
            let mut glyphs = std::mem::take(&mut run.glyphs).into_vec();
            for glyph in &mut glyphs {
                let x = glyph.position.x;
                glyph.position.x += shift;
                if let Some(&(byte, width)) = cells.next_if(|(byte, _)| *byte == glyph.index) {
                    shift += width - (shaped.x_for_index(byte + 1) - x);
                }
            }
            run.glyphs = ShapedGlyphs::from_vec(glyphs);
        }
        **line = Arc::new(WrappedLineLayout {
            unwrapped_layout: Arc::new(LineLayout {
                width: shaped.width + shift,
                runs,
                ..**shaped
            }),
            wrap_boundaries: line.wrap_boundaries.clone(),
            wrap_width: line.wrap_width,
        });
    }
}

impl Bullet {
    pub(super) fn quad(self, cell: Bounds<Pixels>) -> PaintQuad {
        // GPUI snaps the two edges independently. An odd-sized ring alongside
        // even-sized marks would end up half a device pixel off-center.
        let side = (self.em * 0.38).round().min(cell.size.width);
        let bounds = Bounds::centered_at(cell.center(), size(side, side));
        let radius = bounds.size.width / 2.;
        match self.shape {
            Shape::Disc => fill(bounds, self.color).corner_radii(radius),
            Shape::Ring => fill(bounds, transparent_black())
                .corner_radii(radius)
                .border_widths((self.em / 16.).max(px(1.)))
                .border_color(self.color),
            Shape::Square => fill(bounds, self.color),
        }
    }
}

impl TextLayout {
    pub fn has_bullets(&self) -> bool {
        !self.bullets.is_empty()
    }

    #[cfg(feature = "test-support")]
    pub fn bullet_quads(&self, origin: Point<Pixels>) -> impl Iterator<Item = PaintQuad> {
        self.styled_bullet_quads(origin, None)
    }

    pub(super) fn styled_bullet_quads(
        &self,
        origin: Point<Pixels>,
        highlight: Option<(Range<usize>, Hsla)>,
    ) -> impl Iterator<Item = PaintQuad> {
        self.bullets.iter().copied().flat_map(move |mut bullet| {
            let byte = bullet.byte;
            if let Some((range, color)) = &highlight
                && range.contains(&byte)
            {
                bullet.color = *color;
            }
            self.display_selection_rects(byte..byte + '•'.len_utf8(), origin, false, false)
                .into_iter()
                .map(move |cell| bullet.quad(cell))
        })
    }
}
