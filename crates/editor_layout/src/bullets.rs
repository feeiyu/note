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

impl Bullet {
    /// Shape an en space instead of the font's bullet. All three symbols and
    /// the space occupy three UTF-8 bytes, so layout indices still match the
    /// projection. Literal bullets outside list-marker spans stay untouched.
    pub(super) fn reserve_cells(
        rich: &RichLine,
        displayed: &mut String,
        em: Pixels,
        color: Hsla,
    ) -> Vec<Self> {
        let mut bullets = Vec::new();
        for span in rich
            .spans
            .iter()
            .filter(|s| s.style == MarkdownStyle::ListMarker)
        {
            for (offset, ch) in rich.text[span.bytes.clone()].char_indices() {
                let shape = match ch {
                    '•' => Shape::Disc,
                    '◦' => Shape::Ring,
                    '▪' => Shape::Square,
                    _ => continue,
                };
                let byte = span.bytes.start + offset;
                displayed.replace_range(byte..byte + ch.len_utf8(), "\u{2002}");
                bullets.push(Self {
                    byte,
                    shape,
                    em,
                    color,
                });
            }
        }
        bullets
    }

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
