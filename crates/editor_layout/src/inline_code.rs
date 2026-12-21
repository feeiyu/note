//! GPUI uses one font size per line. Keep a single set of byte positions for
//! wrapping and hit testing, then paint its prose and code at their own sizes.
use super::*;

const INSET: Pixels = px(3.); // 1px border + 2px padding

pub(super) struct Fragment {
    pub bytes: Range<usize>,
    pub x: Pixels,
    pub line: Arc<LineLayout>,
    decorations: Vec<DecorationRun>,
}

fn ordered(line: &LineLayout) -> bool {
    line.runs
        .iter()
        .flat_map(|r| r.glyphs.iter().map(|g| g.index))
        .is_sorted()
}

/// The first and last character cells absorb the insets. No synthetic spaces
/// or extra cursor stops are introduced into the displayed text.
pub(super) fn reserve(
    lines: &mut [WrappedLine],
    ranges: &[Range<usize>],
    scale: f32,
    width: Pixels,
) {
    let mut offset = 0;
    for line in lines {
        let start = offset;
        offset += line.len() + 1;
        let shaped = &line.unwrapped_layout;
        let mut codes = ranges
            .iter()
            .filter(|r| r.start < start + shaped.len && r.end > start)
            .peekable();
        // Like inline images, leave visually reordered lines to the native shaper.
        if codes.peek().is_none() || !ordered(shaped) {
            continue;
        }
        let mut shift = px(0.);
        let mut anchor = None;
        let mut runs = shaped.runs.clone();
        for run in &mut runs {
            let mut glyphs = std::mem::take(&mut run.glyphs).into_vec();
            for glyph in &mut glyphs {
                let byte = start + glyph.index;
                while codes.next_if(|r| r.end <= byte).is_some() {
                    if let Some(x) = anchor.take() {
                        shift += INSET * 2. + (glyph.position.x - x) * (scale - 1.);
                    }
                }
                if let Some(code) = codes.peek().filter(|r| r.start <= byte) {
                    let x = *anchor.get_or_insert(glyph.position.x);
                    let inset = if byte == code.start.max(start) {
                        px(0.)
                    } else {
                        INSET
                    };
                    glyph.position.x = x + (glyph.position.x - x) * scale + inset;
                    glyph.position.y *= scale;
                }
                glyph.position.x += shift;
            }
            run.glyphs = ShapedGlyphs::from_vec(glyphs);
        }
        if let Some(x) = anchor {
            shift += INSET * 2. + (shaped.width - x) * (scale - 1.);
        }
        **line = Arc::new(WrappedLineLayout {
            unwrapped_layout: Arc::new(LineLayout {
                width: shaped.width + shift,
                runs,
                ..**shaped
            }),
            wrap_width: Some(width),
            ..Default::default()
        });
    }
}

impl TextLayout {
    /// Split only mixed-size lines, after soft wraps and inline media have
    /// settled. Reuse these glyphs for highlights and inverse Vim cursors.
    pub(super) fn prepare_inline_code(&mut self) {
        if self.inline_code.is_empty() {
            return;
        }
        let mut next_row = 0;
        let mut codes = self.inline_code.iter().peekable();
        for wrapped in &self.lines {
            let line = &wrapped.unwrapped_layout;
            let rows = next_row..next_row + wrapped.wrap_boundaries.len() + 1;
            next_row = rows.end;
            let start = self.visuals[rows.start].start;
            while codes.next_if(|r| r.end <= start).is_some() {}
            if codes.peek().is_none_or(|r| r.start >= start + line.len) || !ordered(line) {
                continue;
            }
            let mut glyphs = line
                .runs
                .iter()
                .flat_map(|run| run.glyphs.iter().map(move |g| (run.font_id, g)))
                .peekable();
            for index in rows {
                let row_end = start + self.visuals[index].bytes.end;
                while let Some(&(_, glyph)) =
                    glyphs.peek().filter(|(_, g)| start + g.index < row_end)
                {
                    let byte = start + glyph.index;
                    while codes.next_if(|r| r.end <= byte).is_some() {}
                    let (end, scale, inset) = match codes.peek() {
                        Some(r) if r.start <= byte => {
                            let inset = if r.start.max(start) == byte {
                                INSET
                            } else {
                                px(0.)
                            };
                            (r.end.min(row_end), self.inline_code_scale, inset)
                        }
                        Some(r) => (r.start.min(row_end), 1., px(0.)),
                        None => (row_end, 1., px(0.)),
                    };
                    let x = glyph.position.x + inset;
                    let mut runs: Vec<ShapedRun> = Vec::new();
                    while let Some((font_id, glyph)) =
                        glyphs.next_if(|(_, g)| start + g.index < end)
                    {
                        if runs.last().is_none_or(|r| r.font_id != font_id) {
                            runs.push(ShapedRun {
                                font_id,
                                glyphs: ShapedGlyphs::default(),
                            });
                        }
                        let mut glyph = glyph.clone();
                        glyph.index -= byte - start;
                        glyph.position.x -= x;
                        if glyph.index == 0 {
                            glyph.position.x += inset;
                        }
                        runs.last_mut().unwrap().glyphs.push(glyph);
                    }
                    let right = glyphs.peek().map_or(line.width, |(_, g)| g.position.x);
                    let decorations = self.decorations(byte..end, None);
                    self.visuals[index].fragments.push(Fragment {
                        bytes: byte..end,
                        x,
                        line: Arc::new(LineLayout {
                            font_size: line.font_size * scale,
                            width: right - x,
                            ascent: line.ascent,
                            descent: line.descent,
                            len: end - byte,
                            runs,
                        }),
                        decorations,
                    });
                }
            }
        }
    }

    pub(super) fn paint_fragments(
        &self,
        visual: &VisualLine,
        origin: Point<Pixels>,
        color: Option<Hsla>,
        window: &mut Window,
        cx: &mut App,
    ) {
        for fragment in &visual.fragments {
            let recolored = color.map(|_| self.decorations(fragment.bytes.clone(), color));
            fragment
                .line
                .paint(
                    origin + point(fragment.x - visual.x + visual.shift, px(0.)),
                    px(self.line_height),
                    TextAlign::Left,
                    None,
                    recolored.as_ref().unwrap_or(&fragment.decorations),
                    window,
                    cx,
                )
                .ok();
        }
    }
}
