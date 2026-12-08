use super::*;
use ::media::{FormulaCache, FormulaImage, FormulaView};
use language::Projection;

pub(super) struct InlineFormula {
    byte: usize,
    source: Range<usize>,
    size: Size<Pixels>,
    /// Offset from the middle of the visual row to the top of the formula.
    offset: Pixels,
    image: FormulaImage,
}

impl TextLayout {
    #[cfg(test)]
    pub(crate) fn inline_formula_count(&self) -> usize {
        self.formulas.len()
    }

    /// Replace the shaped glyphs of each ready expression with one blank
    /// glyph having the image's advance. Keep byte indices in the original
    /// projection so text, images, selection and hit testing wrap together.
    pub(crate) fn place_inline_math(
        &mut self,
        projection: &Projection,
        cache: &mut FormulaCache,
        color: u32,
        editing_start: Option<usize>,
        window: &Window,
    ) {
        if projection.inline_math.is_empty() || self.inline.is_some() {
            return;
        }
        let mut ready = Vec::new();
        let font = f32::from(self.lines[0].unwrapped_layout.font_size).round() as u8;
        let mut glyphs = projection.glyphs.iter().peekable();
        for range in &projection.inline_math {
            if Some(range.start) == editing_start {
                continue;
            }
            while glyphs.next_if(|g| g.source.end <= range.start).is_some() {}
            let Some(start) = glyphs.peek().map(|g| g.display.start) else {
                break;
            };
            let end = start + range.len();
            let Some(raw) = projection.rich.text.get(start..end) else {
                continue;
            };
            let Some(tex) = raw.strip_prefix('$').and_then(|s| s.strip_suffix('$')) else {
                continue;
            };
            if let FormulaView::Ready(image) = cache.request_inline(tex, font, color) {
                ready.push((start..end, range, image));
            }
        }
        if ready.is_empty() {
            return;
        }
        let space = window.text_system().layout_line(
            " ",
            px(f32::from(font)),
            &[TextRun {
                len: 1,
                ..self.shaping_runs[0].clone()
            }],
            None,
        );
        let Some(blank) = space.runs.first().and_then(|r| r.glyphs.first()) else {
            return;
        };
        let mut line_start = 0;
        for line in &mut self.lines {
            let start = line_start;
            line_start += line.len() + 1;
            let shaped = &line.unwrapped_layout;
            let mut math = ready
                .iter()
                .filter(|(r, ..)| r.start >= start && r.end <= start + line.len())
                .peekable();
            if math.peek().is_none()
                || !shaped
                    .runs
                    .iter()
                    .flat_map(|r| r.glyphs.iter().map(|g| g.index))
                    .is_sorted()
            {
                continue;
            }
            let mut adjusted = LineLayout {
                font_size: shaped.font_size,
                width: shaped.width,
                ascent: shaped.ascent,
                descent: shaped.descent,
                len: shaped.len,
                runs: Vec::new(),
            };
            let mut shift = px(0.);
            let mut skip = 0;
            for run in &shaped.runs {
                for glyph in &run.glyphs {
                    let byte = start + glyph.index;
                    if byte < skip {
                        continue;
                    }
                    while math.next_if(|(r, ..)| r.start < byte).is_some() {}
                    let (font_id, glyph) =
                        if let Some((r, source, image)) = math.next_if(|(r, ..)| r.start == byte) {
                            let scale = (f32::from(self.width) / image.width)
                                .min(480. / image.height)
                                .min(1.);
                            let size = size(px(image.width * scale), px(image.height * scale));
                            let mut placeholder = blank.clone();
                            placeholder.index = glyph.index;
                            placeholder.position = glyph.position + point(shift, px(0.));
                            shift +=
                                size.width - (shaped.x_for_index(r.end - start) - glyph.position.x);
                            skip = r.end;
                            let offset =
                                (shaped.ascent - shaped.descent) / 2. - px(image.baseline * scale);
                            self.line_height = self
                                .line_height
                                .max(2. * f32::from((-offset).max(offset + size.height)));
                            self.formulas.push(InlineFormula {
                                byte,
                                source: (*source).clone(),
                                size,
                                offset,
                                image: image.clone(),
                            });
                            (space.runs[0].font_id, placeholder)
                        } else {
                            let mut glyph = glyph.clone();
                            glyph.position.x += shift;
                            (run.font_id, glyph)
                        };
                    if adjusted.runs.last().is_none_or(|r| r.font_id != font_id) {
                        adjusted.runs.push(ShapedRun {
                            font_id,
                            glyphs: Vec::new(),
                        });
                    }
                    adjusted.runs.last_mut().unwrap().glyphs.push(glyph);
                }
            }
            adjusted.width += shift;
            **line = Arc::new(WrappedLineLayout {
                unwrapped_layout: Arc::new(adjusted),
                wrap_width: Some(self.width),
                ..Default::default()
            });
            wrap::wrap_prose(line, self.width);
        }
        self.visuals = Self::visual_lines(&self.lines, self.width, self.align);
    }

    fn positioned_formulas(
        &self,
        origin: Point<Pixels>,
    ) -> impl Iterator<Item = (&InlineFormula, Bounds<Pixels>)> {
        self.formulas.iter().map(move |formula| {
            let top = self.position(formula.byte)
                + point(px(0.), px(self.line_height / 2.) + formula.offset);
            (formula, Bounds::new(origin + top, formula.size))
        })
    }

    pub(crate) fn formula_bounds(
        &self,
        origin: Point<Pixels>,
    ) -> impl Iterator<Item = (&Range<usize>, Bounds<Pixels>)> {
        self.positioned_formulas(origin).map(|(f, mut bounds)| {
            // Only enlarge the focus outline and hit box, not the TeX
            // image or the surrounding text's baseline/line height.
            bounds.origin.y -= px(1.);
            bounds.size.height += px(2.);
            (&f.source, bounds)
        })
    }

    pub(super) fn paint_formulas(&self, origin: Point<Pixels>, window: &mut Window) {
        for (formula, bounds) in self.positioned_formulas(origin) {
            window
                .paint_image(
                    bounds,
                    bounds,
                    Corners::default(),
                    formula.image.image.clone(),
                    0,
                    false,
                )
                .ok();
        }
    }
}
