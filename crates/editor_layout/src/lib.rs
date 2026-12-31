//! One layout is the source of truth for painting, soft-wrap navigation,
//! selection rectangles, mouse hit testing and IME candidate geometry.
mod bullets;
mod height_index;
mod inline_code;
mod inline_media;
mod selection_background;
mod wrap;

pub use height_index::HeightIndex;
pub use selection_background::paint_selection_row;

use gpui::*;
use language::{Alignment, RichLine, Style as MarkdownStyle};
use std::ops::Range;
use std::sync::Arc;

const LINE_HEIGHT: f32 = settings::DEFAULT_LINE_HEIGHT as f32;

/// Keep the requested family when the platform supplies native or synthetic
/// italics. A missing family can still resolve both styles to the same default
/// face, so try a proportional fallback in that case.
fn italic_font(mut requested: Font, available: impl Fn(&Font) -> bool) -> Font {
    requested.style = FontStyle::Italic;
    if available(&requested) {
        return requested;
    }
    for family in ["Liberation Sans", "Noto Sans", "Arial", ".SystemUIFont"] {
        let mut candidate = requested.clone();
        candidate.family = family.into();
        if available(&candidate) {
            return candidate;
        }
    }
    requested
}

/// One shaped row. Byte offsets refer to the input `RichLine`, not the
/// transient text inserted for pending input or predictions.
pub struct TextLayout {
    shaping_runs: Vec<TextRun>,
    line_height: f32,
    /// The base face anchors the whole row, independent of the text being typed.
    ideograph_center: Option<Pixels>,
    base_font_spec: Font,
    code_font: Font,
    code_font_size: f32,
    lines: Vec<WrappedLine>,
    visuals: Vec<VisualLine>,
    width: Pixels,
    align: TextAlign,
    inline_code: Vec<Range<usize>>,
    inline_code_scale: f32,
    inline_code_background: Hsla,
    inline_code_border: Hsla,
    inline: Option<InlineLayout>,
    rasters: Vec<inline_media::InlineRaster>,
    bullets: Vec<bullets::Bullet>,
}

enum InlineLayout {
    Prediction(Box<PredictionLayout>),
    Pending(PendingInput),
}

/// Only a coordinate mapping: the glyphs live in the ordinary layout fields.
#[derive(Clone, Copy)]
struct PendingInput {
    byte: usize,
    len: usize,
}

impl PendingInput {
    fn display_byte(&self, byte: usize) -> usize {
        byte + if byte > self.byte { self.len } else { 0 }
    }

    fn source_byte(&self, byte: usize) -> usize {
        byte - byte.saturating_sub(self.byte).min(self.len)
    }

    fn display_range(&self, range: Range<usize>) -> Range<usize> {
        self.display_byte(range.start)..self.display_byte(range.end)
    }
}

struct PredictionLayout {
    parts: Vec<PredictionPart>,
    height: Pixels,
}

impl PredictionLayout {
    fn part_at(&self, byte: usize) -> &PredictionPart {
        self.parts
            .iter()
            .find(|part| {
                byte < part.source.end || (part.source.start == 0 && byte == part.source.end)
            })
            .unwrap_or_else(|| self.parts.last().unwrap())
    }
}

struct PredictionPart {
    source: Range<usize>,
    origin: Point<Pixels>,
    layout: TextLayout,
}

impl PredictionPart {
    fn local_range(&self, range: Range<usize>) -> Range<usize> {
        let local = |byte: usize| {
            byte.saturating_sub(self.source.start)
                .min(self.source.len())
        };
        local(range.start)..local(range.end)
    }
}

struct VisualLine {
    line: usize,
    start: usize,
    bytes: Range<usize>,
    x: Pixels,
    shift: Pixels,
    trailing: Pixels,
    fragments: Vec<inline_code::Fragment>,
}

impl VisualLine {
    fn x_for_index(&self, line: &LineLayout, byte: usize) -> Pixels {
        let x = line.x_for_index(byte) - self.x + self.shift;
        if byte == self.bytes.end {
            x + self.trailing
        } else {
            x
        }
    }
}

/// Repaint the original visual line through the cursor's cell. Shaping a
/// character in isolation can change its fallback face, offset or ligature.
#[derive(Clone)]
pub struct BlockCursorText {
    line: Arc<LineLayout>,
    cell_x: Pixels,
    pub origin_adjustment: Pixels,
    baseline_offset: Pixels,
    decorations: Vec<DecorationRun>,
    bullet: Option<bullets::Bullet>,
}

impl BlockCursorText {
    pub fn offset_baseline(mut self, offset: Pixels) -> Self {
        self.baseline_offset += offset;
        self
    }

    pub fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(bullet) = self.bullet {
                window.paint_quad(bullet.quad(bounds));
                return;
            }
            self.line
                .paint(
                    bounds.origin + point(-self.cell_x, self.baseline_offset),
                    bounds.size.height,
                    TextAlign::Left,
                    None,
                    &self.decorations,
                    window,
                    cx,
                )
                .ok();
        });
    }
}

impl TextLayout {
    /// At the far edge of a visual line a bar is an insertion point, but
    /// a block covers the last extended grapheme. Empty lines have one stop.
    pub fn cursor_byte(text: &str, hit: usize, block: bool) -> usize {
        use unicode_segmentation::UnicodeSegmentation;
        if block && hit == text.len() {
            text.grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i)
        } else {
            hit
        }
    }

    fn prediction(&self) -> Option<&PredictionLayout> {
        match &self.inline {
            Some(InlineLayout::Prediction(layout)) => Some(layout),
            _ => None,
        }
    }

    fn pending_input(&self) -> Option<PendingInput> {
        match &self.inline {
            Some(InlineLayout::Pending(input)) => Some(*input),
            _ => None,
        }
    }

    fn display_byte(&self, byte: usize) -> usize {
        self.pending_input()
            .map_or(byte, |input| input.display_byte(byte))
    }

    fn display_range(&self, range: Range<usize>) -> Range<usize> {
        self.display_byte(range.start)..self.display_byte(range.end)
    }

    /// A non-wrapping UI label with the same hit testing, selection and Vim
    /// glyph geometry as document text.
    pub fn label(
        text: &str,
        height: Pixels,
        scale: f32,
        pending: Option<(usize, &str)>,
        theme: &theme::Theme,
        window: &mut Window,
        cx: &App,
    ) -> Self {
        let typography = settings::Typography {
            buffer_font_family: ui::font(cx).family.to_string(),
            buffer_font_size: (f32::from(ui::scaled(12., cx)) * scale)
                .round()
                .clamp(1., 255.) as u8,
            ..Default::default()
        };
        let theme = theme::Theme {
            editor_text: theme.muted,
            ..*theme
        };
        let rich = RichLine {
            text: text.into(),
            ..Default::default()
        };
        let mut layout = Self::with_pending_input(
            &rich,
            0,
            false,
            false,
            px(f32::MAX),
            Alignment::Left,
            window,
            &theme,
            &typography,
            pending,
        );
        layout.line_height = f32::from(height);
        layout
    }

    /// Intrinsic width before wrapping, including explicit inline line breaks.
    pub fn unwrapped_width(&self) -> Pixels {
        self.lines
            .iter()
            .map(|line| line.unwrapped_layout.width)
            .fold(px(0.), Pixels::max)
    }

    /// GPUI centers ascent + descent, which can include asymmetric padding.
    /// Move only the ink, not line boxes, selection, hit testing or wrap stops.
    fn baseline_shift(&self, line: &LineLayout) -> Pixels {
        self.ideograph_center
            .map_or(px(0.), |center| center - (line.ascent - line.descent) / 2.)
    }

    /// Distance from the layout origin to the first painted baseline.
    pub fn first_baseline(&self) -> Pixels {
        if let Some(part) = self.prediction().and_then(|p| p.parts.first()) {
            return part.origin.y + part.layout.first_baseline();
        }
        let line = &self.lines[0].unwrapped_layout;
        (px(self.line_height) + line.ascent - line.descent) / 2. + self.baseline_shift(line)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        rich: &RichLine,
        heading: u8,
        monospace: bool,
        bold: bool,
        width: Pixels,
        align: Alignment,
        window: &mut Window,
        theme: &theme::Theme,
    ) -> Self {
        Self::with_typography(
            rich,
            heading,
            monospace,
            bold,
            width,
            align,
            window,
            theme,
            &settings::Typography {
                document: theme.markdown,
                ..Default::default()
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_typography(
        rich: &RichLine,
        heading: u8,
        monospace: bool,
        bold: bool,
        width: Pixels,
        align: Alignment,
        window: &mut Window,
        theme: &theme::Theme,
        typography: &settings::Typography,
    ) -> Self {
        Self::with_pending_input(
            rich, heading, monospace, bold, width, align, window, theme, typography, None,
        )
    }

    /// Shape ordinary or pending text once. Pending characters affect display
    /// only; the public positions and selections remain in source coordinates.
    #[allow(clippy::too_many_arguments)]
    pub fn with_pending_input(
        rich: &RichLine,
        heading: u8,
        monospace: bool,
        bold: bool,
        width: Pixels,
        align: Alignment,
        window: &mut Window,
        theme: &theme::Theme,
        typography: &settings::Typography,
        pending: Option<(usize, &str)>,
    ) -> Self {
        let code = monospace || rich.code;
        let base = TextRun {
            len: rich.text.len(),
            font: font(if code {
                typography.code_family().to_owned()
            } else {
                typography.buffer_font_family.clone()
            }),
            color: rgb(theme.editor_text).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let mut boundaries = vec![0, rich.text.len()];
        for span in &rich.spans {
            if span.bytes.end <= rich.text.len() {
                boundaries.extend([span.bytes.start, span.bytes.end]);
            }
        }
        // Keep visible backticks literal. Programming fonts such as JetBrains
        // Mono use glyph composition (ccmp) to raise paired backticks, making an
        // existing glyph jump as the next delimiter is typed. Isolate only the
        // backtick runs so other text retains its normal font features.
        let mut backticks = false;
        for (byte, ch) in rich.text.char_indices() {
            if (ch == '`') != backticks {
                boundaries.push(byte);
                backticks = ch == '`';
            }
        }
        boundaries.sort_unstable();
        boundaries.dedup();
        let mut inline_code: Vec<Range<usize>> = Vec::new();
        let mut runs: Vec<_> = boundaries
            .windows(2)
            .map(|range| {
                let mut style = MarkdownStyle::Text;
                let (mut code, mut strong, mut italic, mut link, mut underline, mut strike) =
                    (false, false, false, false, false, false);
                for span in rich
                    .spans
                    .iter()
                    .filter(|span| span.bytes.start <= range[0] && span.bytes.end >= range[1])
                {
                    if !matches!(
                        span.style,
                        MarkdownStyle::Highlight | MarkdownStyle::Strikethrough
                    ) {
                        style = span.style;
                    }
                    match span.style {
                        MarkdownStyle::Code => code = true,
                        MarkdownStyle::Bold | MarkdownStyle::Heading => strong = true,
                        MarkdownStyle::Italic => italic = true,
                        MarkdownStyle::Link => link = true,
                        MarkdownStyle::Underline => underline = true,
                        MarkdownStyle::Strikethrough => strike = true,
                        _ => {}
                    }
                }
                if code {
                    style = MarkdownStyle::Code;
                }
                let mut run = base.clone();
                run.len = range[1] - range[0];
                if strike {
                    run.strikethrough = Some(StrikethroughStyle {
                        color: Some(run.color),
                        thickness: px(1.),
                    });
                }
                run.color = rgb(match style {
                    MarkdownStyle::Heading => theme.syntax.heading,
                    MarkdownStyle::Bold => theme.syntax.bold,
                    MarkdownStyle::Italic => theme.syntax.italic,
                    MarkdownStyle::String => theme.syntax.string,
                    MarkdownStyle::CodeDelimiter => theme.muted,
                    MarkdownStyle::Link => theme.accent,
                    MarkdownStyle::Keyword => theme.syntax.keyword,
                    MarkdownStyle::Function => theme.syntax.function,
                    MarkdownStyle::Type => theme.syntax.type_name,
                    MarkdownStyle::Operator => theme.syntax.operator,
                    MarkdownStyle::Property => theme.syntax.property,
                    MarkdownStyle::Constant => theme.syntax.constant,
                    MarkdownStyle::Punctuation => theme.syntax.punctuation,
                    MarkdownStyle::CommentDoc => theme.syntax.comment_doc,
                    MarkdownStyle::Number => theme.syntax.number,
                    MarkdownStyle::Comment => theme.syntax.comment,
                    _ => theme.editor_text,
                })
                .into();
                if matches!(style, MarkdownStyle::Code | MarkdownStyle::CodeDelimiter) {
                    run.font = font(typography.code_family().to_owned());
                }
                if style == MarkdownStyle::Code {
                    if let Some(previous) = inline_code.last_mut()
                        && previous.end == range[0]
                    {
                        previous.end = range[1];
                    } else {
                        inline_code.push(range[0]..range[1]);
                    }
                }
                if link {
                    run.color = rgb(theme.accent).into();
                } else if heading == 6 {
                    run.color = rgb(theme.muted).into();
                }
                if style == MarkdownStyle::CodeDelimiter {
                    run.color = run.color.opacity(0.48);
                }
                if bold || heading > 0 || strong {
                    run.font.weight = FontWeight::BOLD;
                }
                if italic {
                    run.font = italic_font(run.font, |candidate| {
                        let mut upright = candidate.clone();
                        upright.style = FontStyle::Normal;
                        let system = window.text_system();
                        let id = system.resolve_font(candidate);
                        // An italic-only family (e.g. Z003) legitimately resolves
                        // both requests to the same physical italic face.
                        id != system.resolve_font(&upright)
                            || (cfg!(any(target_os = "linux", target_os = "macos"))
                                && system
                                    .get_font_for_id(id)
                                    .is_some_and(|f| f.family == candidate.family))
                    });
                }
                if link || underline {
                    run.underline = Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.),
                        wavy: false,
                    });
                }
                if rich.text.as_bytes()[range[0]] == b'`' {
                    const CCMP: FontFeatureTag = FontFeatureTag::expect_valid(*b"ccmp");
                    run.font.features = FontFeatures::new([(CCMP, 0)]);
                }
                run
            })
            .collect();
        let mut displayed = rich.text.clone();
        let mut markers = bullets::MarkerCells::reserve(
            rich,
            &mut displayed,
            px(f32::from(typography.buffer_font_size)),
            base.color,
        );
        let pending = pending
            .filter(|(byte, text)| !text.is_empty() && displayed.is_char_boundary(*byte))
            .map(|(byte, text)| {
                displayed.insert_str(byte, text);
                markers.insert(byte, text.len());
                let mut start = 0;
                let index = runs
                    .iter()
                    .position(|run| {
                        if start + run.len >= byte {
                            true
                        } else {
                            start += run.len;
                            false
                        }
                    })
                    .unwrap_or(runs.len());
                let original = runs.get(index).unwrap_or(&base).clone();
                let mut insertion = original.clone();
                insertion.len = text.len();
                insertion.underline = Some(UnderlineStyle {
                    color: None,
                    thickness: px(1.),
                    wavy: false,
                });
                let before = TextRun {
                    len: byte - start,
                    ..original.clone()
                };
                let after = TextRun {
                    len: original.len - before.len,
                    ..original
                };
                runs.splice(
                    index..(index + 1).min(runs.len()),
                    [before, insertion, after]
                        .into_iter()
                        .filter(|run| run.len > 0),
                );
                let input = PendingInput {
                    byte,
                    len: text.len(),
                };
                for range in &mut inline_code {
                    *range = input.display_range(range.clone());
                }
                InlineLayout::Pending(input)
            });
        let size = typography.font_size(code, heading);
        let width = width.max(px(16.));
        let text_system = window.text_system();
        let mut lines: Vec<_> = text_system
            .shape_text(displayed.into(), px(size), &runs, Some(width), None)
            .expect("shape valid editor text")
            .into_iter()
            .collect();
        if let Some(first) = lines.first_mut() {
            markers.apply(first);
        }
        let inline_code_scale = if heading == 0 { 0.9 } else { 1. };
        if !inline_code.is_empty() {
            inline_code::reserve(&mut lines, &inline_code, inline_code_scale, width);
        }
        if !code || !inline_code.is_empty() {
            for line in &mut lines {
                wrap::reserve_italics(line);
                wrap::wrap_prose(line, width);
            }
        }
        let mut empty_lines = lines
            .iter_mut()
            .filter(|line| line.text.is_empty())
            .peekable();
        if empty_lines.peek().is_some() {
            // A native shaper can return zero metrics for empty text. Use the
            // configured font's baseline even before typing, without adding a
            // glyph or a caret stop to the line.
            let mut space = base.clone();
            space.len = 1;
            if bold || heading > 0 {
                space.font.weight = FontWeight::BOLD;
            }
            let metrics = text_system.layout_line(" ", px(size), &[space], None);
            let empty = Arc::new(WrappedLineLayout {
                unwrapped_layout: Arc::new(LineLayout {
                    font_size: metrics.font_size,
                    ascent: metrics.ascent,
                    descent: metrics.descent,
                    ..Default::default()
                }),
                wrap_width: Some(width),
                ..Default::default()
            });
            for line in empty_lines {
                **line = empty.clone();
            }
        }
        let align = match align {
            Alignment::Left => TextAlign::Left,
            Alignment::Center => TextAlign::Center,
            Alignment::Right => TextAlign::Right,
        };
        let visuals = Self::visual_lines(&lines, width, align);
        let mut layout = Self {
            line_height: typography.minimum_row_height(code, heading).max(
                lines
                    .iter()
                    .map(|line| {
                        f32::from(line.unwrapped_layout.ascent + line.unwrapped_layout.descent)
                    })
                    .fold(0., f32::max),
            ),
            ideograph_center: media::ideograph_center(&base.font.family).map(|em| px(size * em)),
            base_font_spec: base.font.clone(),
            shaping_runs: runs,
            code_font: font(typography.code_family().to_owned()),
            code_font_size: f32::from(typography.code_font_size),
            lines,
            visuals,
            width,
            inline_code,
            inline_code_scale,
            inline_code_background: rgb(theme.syntax.inline_code_background).into(),
            inline_code_border: rgb(theme.border_variant).into(),
            inline: pending,
            rasters: Vec::new(),
            bullets: markers.bullets,
            align,
        };
        layout.prepare_inline_code();
        layout
    }

    fn visual_lines(lines: &[WrappedLine], width: Pixels, align: TextAlign) -> Vec<VisualLine> {
        let mut visuals = Vec::new();
        let mut start = 0;
        for (index, line) in lines.iter().enumerate() {
            let mut stops = vec![0];
            stops.extend(
                line.wrap_boundaries
                    .iter()
                    .map(|b| line.runs()[b.run_ix].glyphs[b.glyph_ix].index),
            );
            stops.push(line.len());
            for (row, bytes) in stops.windows(2).enumerate() {
                let x = line.unwrapped_layout.x_for_index(bytes[0]);
                let actual = line.unwrapped_layout.x_for_index(bytes[1]) - x;
                // Match GPUI's paint origin even if a final separator hangs
                // over the right edge of a centered or right-aligned cell.
                let shift = match align {
                    TextAlign::Left => px(0.),
                    TextAlign::Center => (width - actual) / 2.,
                    TextAlign::Right => width - actual,
                };
                visuals.push(VisualLine {
                    line: index,
                    start,
                    bytes: bytes[0]..bytes[1],
                    x,
                    shift,
                    trailing: line
                        .wrap_boundaries
                        .get(row)
                        .map_or(px(0.), |&at| wrap::overhang(&line.unwrapped_layout, at)),
                    fragments: Vec::new(),
                });
            }
            start += line.len() + 1;
        }
        visuals
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn pending_input_text(&self) -> Option<String> {
        let pending = self.pending_input()?;
        let text = self
            .lines
            .iter()
            .map(|line| line.text.as_ref())
            .collect::<Vec<_>>()
            .join("\n");
        Some(text[pending.byte..pending.byte + pending.len].to_owned())
    }

    /// Compose an atomic ghost run between source fragments. Each fragment is
    /// shaped at its own font size; source ranges remain in the original text.
    /// Only the first suffix line has a reduced width, subsequent lines regain
    /// the full row width. This keeps wrapping and hit testing in one layout.
    #[allow(clippy::too_many_arguments)]
    pub fn with_prediction(
        mut self,
        rich: &RichLine,
        byte: usize,
        text: &str,
        heading: u8,
        monospace: bool,
        window: &mut Window,
        theme: &theme::Theme,
        typography: &settings::Typography,
        preferences: &settings::MathPrediction,
    ) -> Self {
        let width = self.width;
        let slice = |range: Range<usize>| {
            let mut sliced = rich.clone();
            sliced.text = rich.text[range.clone()].to_owned();
            sliced.spans = rich
                .spans
                .iter()
                .filter_map(|span| {
                    let start = span.bytes.start.max(range.start);
                    let end = span.bytes.end.min(range.end);
                    (start < end).then(|| language::Span {
                        bytes: start - range.start..end - range.start,
                        style: span.style,
                    })
                })
                .collect();
            sliced
        };
        let mut hint_theme = *theme;
        // Transparent background; muted text is blended toward the page to
        // keep the default ghost subordinate in both light and dark themes.
        hint_theme.editor_text = preferences.color_rgb().unwrap_or_else(|| {
            u32::from(rgb(theme.background).blend(rgb(theme.muted).opacity(0.55))) >> 8
        });
        let mut hint_typography = typography.clone();
        hint_typography.buffer_font_family = preferences
            .font_family
            .clone()
            .unwrap_or_else(|| self.base_font_spec.family.to_string());
        hint_typography.buffer_font_size = preferences.font_size;
        let shape = |rich: &RichLine, width, ghost, window: &mut Window| {
            let (heading, monospace, theme, typography) = if ghost {
                (0, false, &hint_theme, &hint_typography)
            } else {
                (heading, monospace, theme, typography)
            };
            Self::with_typography(
                rich,
                heading,
                monospace,
                false,
                width,
                Alignment::Left,
                window,
                theme,
                typography,
            )
        };
        let mut hint = shape(
            &RichLine {
                text: text.into(),
                ..Default::default()
            },
            width,
            true,
            window,
        );
        let mut prefix = shape(&slice(0..byte), width, false, window);
        self.line_height = self.line_height.max(hint.line_height);
        prefix.line_height = self.line_height;
        hint.line_height = self.line_height;
        let mut origin = prefix.position(byte);
        let hint_width = hint.unwrapped_width();
        if origin.x + hint_width > width && origin.x > px(0.) {
            origin = point(px(0.), origin.y + px(self.line_height));
        }
        let suffix_origin = origin + hint.position(text.len());
        let mut parts = vec![
            PredictionPart {
                source: 0..byte,
                origin: point(px(0.), px(0.)),
                layout: prefix,
            },
            PredictionPart {
                source: byte..byte,
                origin,
                layout: hint,
            },
        ];
        origin = suffix_origin;
        let mut start = byte;
        while start < rich.text.len() {
            if width - origin.x < px(16.) {
                origin = point(px(0.), origin.y + px(self.line_height));
            }
            let mut end = rich.text.len();
            let mut suffix = shape(&slice(start..end), width - origin.x, false, window);
            // Only the first suffix line shares space with the hint.
            if origin.x > px(0.) && suffix.visuals.len() > 1 {
                end = start + suffix.visuals[0].bytes.end;
                suffix = shape(&slice(start..end), width - origin.x, false, window);
            }
            suffix.line_height = self.line_height;
            parts.push(PredictionPart {
                source: start..end,
                origin,
                layout: suffix,
            });
            origin = point(px(0.), origin.y + px(self.line_height));
            start = end;
        }
        let height = parts
            .iter()
            .map(|part| part.origin.y + part.layout.height())
            .fold(px(0.), Pixels::max);
        self.inline = Some(InlineLayout::Prediction(Box::new(PredictionLayout {
            parts,
            height,
        })));
        self
    }

    pub fn height(&self) -> Pixels {
        if let Some(prediction) = self.prediction() {
            return prediction.height;
        }
        px(self.visuals.len().max(1) as f32 * self.line_height)
    }

    pub fn line_height(&self) -> f32 {
        self.line_height
    }

    pub fn position(&self, byte: usize) -> Point<Pixels> {
        self.position_at_wrap(byte, false)
    }

    /// A soft wrap has two screen positions for the same insertion offset.
    /// Keep the trailing edge when that is where the pointer landed.
    pub fn position_at_wrap(&self, byte: usize, wrap_end: bool) -> Point<Pixels> {
        if let Some(prediction) = self.prediction() {
            let part = prediction.part_at(byte);
            return part.origin
                + part
                    .layout
                    .position_at_wrap(byte.saturating_sub(part.source.start), wrap_end);
        }
        let byte = self.display_byte(byte);
        let index = self
            .visuals
            .iter()
            .rposition(|v| {
                let start = v.start + v.bytes.start;
                start < byte || (start == byte && (!wrap_end || v.bytes.start == 0))
            })
            .unwrap_or(0);
        let visual = &self.visuals[index];
        let local = byte
            .saturating_sub(visual.start)
            .clamp(visual.bytes.start, visual.bytes.end);
        point(
            visual.x_for_index(&self.lines[visual.line].unwrapped_layout, local),
            px(index as f32 * self.line_height),
        )
    }

    pub fn index_at(&self, point: Point<Pixels>) -> usize {
        self.cursor_index_at(point, false)
    }

    /// A byte inside the glyph under the pointer for word selection. The
    /// nearest insertion point can be in the following word or visual line.
    /// This byte need not be a UTF-8 character boundary.
    pub fn glyph_byte_at(&self, point: Point<Pixels>) -> usize {
        let byte = self.index_at(point);
        let caret = self.position(byte);
        if byte > 0 && (caret.y > point.y || caret.x > point.x) {
            byte - 1
        } else {
            byte
        }
    }

    pub fn visual_line_at(&self, y: Pixels) -> usize {
        ((y / px(self.line_height)).floor().max(0.) as usize)
            .min(self.visuals.len().saturating_sub(1))
    }

    pub fn cursor_index_at(&self, point: Point<Pixels>, block: bool) -> usize {
        if let Some(prediction) = self.prediction() {
            let part = prediction
                .parts
                .iter()
                .rev()
                .find(|part| {
                    point.y >= part.origin.y
                        && (point.y >= part.origin.y + px(self.line_height)
                            || part.origin.x == px(0.)
                            || point.x >= part.origin.x)
                })
                .unwrap_or(&prediction.parts[0]);
            return part.source.start
                + part
                    .layout
                    .cursor_index_at(point - part.origin, block)
                    .min(part.source.len());
        }
        let index = self.visual_line_at(point.y);
        let visual = &self.visuals[index];
        let line = &self.lines[visual.line];
        let shaped = &line.unwrapped_layout;
        let x = point.x + visual.x - visual.shift;
        let mut local = shaped.closest_index_for_x(x);
        // GPUI can return EOF for any x past the final glyph's origin.
        // Even a round trip through window coordinates can cross that edge
        // by a fraction of a pixel. Hit the nearer side of the last glyph.
        if local == line.len()
            && x < shaped.width
            && let Some(last) = shaped.runs.iter().rev().find_map(|run| run.glyphs.last())
            && x - last.position.x < shaped.width - x
        {
            local = last.index;
        }
        let local = local.clamp(visual.bytes.start, visual.bytes.end);
        let local = visual.bytes.start
            + Self::cursor_byte(
                &line.text[visual.bytes.clone()],
                local - visual.bytes.start,
                block,
            );
        let byte = visual.start + local;
        self.pending_input()
            .map_or(byte, |input| input.source_byte(byte))
    }

    /// Measure on the original line so the last character before a soft wrap
    /// keeps its width, and every part of a ligature covers the same cluster.
    /// Use the editor's monospace cell at EOF, independent of proportional
    /// prose/heading fonts, and paint inverse text over the block.
    pub fn block_cursor(
        &self,
        byte: usize,
        color: Hsla,
        window: &mut Window,
    ) -> (Pixels, BlockCursorText) {
        if let Some(prediction) = self.prediction() {
            let part = prediction.part_at(byte);
            return part
                .layout
                .block_cursor(byte.saturating_sub(part.source.start), color, window);
        }
        let byte = self.display_byte(byte);
        let visual = self
            .visuals
            .iter()
            .rev()
            .find(|v| v.start + v.bytes.start <= byte)
            .unwrap_or(&self.visuals[0]);
        let line = &self.lines[visual.line];
        let local = byte.saturating_sub(visual.start).min(line.len());
        let text = text::Rope::from_str(&line.text);
        let end = text::grapheme_boundary(&text, text.byte_to_char(local), true);
        let end = text.char_to_byte(end);
        let shaped = &line.unwrapped_layout;
        let cluster = if local == line.len() {
            local
        } else {
            shaped
                .runs
                .iter()
                .flat_map(|run| &run.glyphs)
                .map(|g| g.index)
                .filter(|&i| i <= local)
                .max()
                .unwrap_or(local)
        };
        let cell_x = shaped.x_for_index(cluster);
        let advance = shaped.x_for_index(end) - cell_x;
        let advance = if advance <= px(0.) {
            let cell_font = window.text_system().resolve_font(&self.code_font);
            window
                .text_system()
                .em_advance(cell_font, px(self.code_font_size))
                .unwrap_or(px(self.code_font_size * 0.6))
        } else {
            advance
        };
        let fragment = visual.fragments.iter().find(|f| f.bytes.contains(&byte));
        let paint_line = if let Some(fragment) = fragment {
            fragment.line.clone()
        } else if line.wrap_boundaries.is_empty() {
            shaped.clone()
        } else {
            // Do not project the overhang of a glyph from the previous/next
            // visual row into this cell. Keep original positions and metrics.
            let runs = shaped
                .runs
                .iter()
                .filter_map(|run| {
                    let glyphs: ShapedGlyphs = run
                        .glyphs
                        .iter()
                        .filter(|g| visual.bytes.contains(&g.index))
                        .cloned()
                        .collect();
                    (!glyphs.is_empty()).then_some(ShapedRun {
                        font_id: run.font_id,
                        glyphs,
                    })
                })
                .collect();
            Arc::new(LineLayout {
                runs,
                font_size: shaped.font_size,
                width: shaped.width,
                ascent: shaped.ascent,
                descent: shaped.descent,
                len: shaped.len,
            })
        };
        (
            advance.max(px(2.)),
            BlockCursorText {
                line: paint_line,
                cell_x: cell_x - fragment.map_or(px(0.), |f| f.x),
                origin_adjustment: cell_x - shaped.x_for_index(local),
                baseline_offset: self.baseline_shift(shaped),
                decorations: self.decorations(
                    fragment.map_or(visual.start..visual.start + shaped.len, |f| f.bytes.clone()),
                    Some(color),
                ),
                bullet: self
                    .bullets
                    .iter()
                    .find(|b| b.byte == byte)
                    .copied()
                    .map(|mut b| {
                        b.color = color;
                        b
                    }),
            },
        )
    }

    pub fn selection(&self, range: Range<usize>, origin: Point<Pixels>) -> Vec<Bounds<Pixels>> {
        self.selection_rects(range, origin, false, false)
    }

    /// Unlike inline-code backgrounds and IME underlines, a selection includes
    /// the selected line ending, even when that line has no displayed glyphs.
    pub fn selection_background(
        &self,
        range: Range<usize>,
        origin: Point<Pixels>,
        continues: bool,
    ) -> Vec<Bounds<Pixels>> {
        self.selection_rects(range, origin, true, continues)
    }

    fn selection_rects(
        &self,
        range: Range<usize>,
        origin: Point<Pixels>,
        background: bool,
        continues: bool,
    ) -> Vec<Bounds<Pixels>> {
        if let Some(prediction) = self.prediction() {
            return prediction
                .parts
                .iter()
                .filter(|part| !part.source.is_empty())
                .flat_map(|part| {
                    let range = part.local_range(range.clone());
                    if range.is_empty() {
                        return Vec::new();
                    }
                    part.layout.selection_rects(
                        range,
                        origin + part.origin,
                        background,
                        continues && part.source.end == prediction.parts.last().unwrap().source.end,
                    )
                })
                .collect();
        }
        self.display_selection_rects(self.display_range(range), origin, background, continues)
    }

    /// Internal glyph/decoration ranges are already in display coordinates.
    /// Map document ranges only at the public selection/painting boundary.
    fn display_selection_rects(
        &self,
        range: Range<usize>,
        origin: Point<Pixels>,
        background: bool,
        continues: bool,
    ) -> Vec<Bounds<Pixels>> {
        self.visuals
            .iter()
            .enumerate()
            .filter_map(|(index, visual)| {
                let start = range.start.max(visual.start + visual.bytes.start);
                let end = range.end.min(visual.start + visual.bytes.end);
                let line_end = visual.start + visual.bytes.end;
                let selected_line_end = background
                    && range.start <= line_end
                    && (range.end > line_end || (continues && index + 1 == self.visuals.len()));
                if start >= end && !selected_line_end {
                    return None;
                }
                let line = &self.lines[visual.line].unwrapped_layout;
                let left = visual.x_for_index(line, start - visual.start);
                let mut right = visual.x_for_index(line, end - visual.start);
                if selected_line_end {
                    // Zed extends selected non-final rows by twice the corner
                    // radius, giving newline-only selections a visible width.
                    right += px(self.line_height * 0.3);
                }
                Some(Bounds::new(
                    origin + point(left, px(index as f32 * self.line_height)),
                    size((right - left).max(px(2.)), px(self.line_height)),
                ))
            })
            .collect()
    }

    fn inline_code_bounds(
        &self,
        range: Range<usize>,
        origin: Point<Pixels>,
    ) -> Vec<Bounds<Pixels>> {
        self.display_selection_rects(range, origin, false, false)
            .into_iter()
            .map(|mut bounds| {
                let index = ((bounds.top() - origin.y) / px(self.line_height)).round() as usize;
                let line = &self.lines[self.visuals[index].line].unwrapped_layout;
                let height = ((line.ascent + line.descent) * self.inline_code_scale + px(1.))
                    .min(px(self.line_height));
                bounds.origin.y += (px(self.line_height) - height) / 2.;
                bounds.size.height = height;
                bounds
            })
            .collect()
    }

    fn inline_code_regions(
        &self,
        origin: Point<Pixels>,
        selected: Range<usize>,
    ) -> Vec<(Bounds<Pixels>, Bounds<Pixels>)> {
        let mut regions = Vec::new();
        for range in &self.inline_code {
            let visible = if selected.is_empty()
                || selected.end <= range.start
                || selected.start >= range.end
            {
                vec![range.clone()]
            } else {
                vec![
                    range.start..selected.start.max(range.start),
                    selected.end.min(range.end)..range.end,
                ]
            };
            for bounds in self.inline_code_bounds(range.clone(), origin) {
                for clip in visible.iter().flat_map(|range| {
                    self.display_selection_rects(range.clone(), origin, false, false)
                }) {
                    if clip.top() < bounds.bottom() && clip.bottom() > bounds.top() {
                        regions.push((bounds, clip));
                    }
                }
            }
        }
        regions
    }

    /// Paint below selection, excluding selected text so translucent selection
    /// has the same background inside and outside inline code.
    pub fn paint_inline_background(
        &self,
        origin: Point<Pixels>,
        selected: Range<usize>,
        window: &mut Window,
    ) {
        if let Some(prediction) = self.prediction() {
            for part in &prediction.parts {
                part.layout.paint_inline_background(
                    origin + part.origin,
                    part.local_range(selected.clone()),
                    window,
                );
            }
            return;
        }
        for (bounds, clip) in self.inline_code_regions(origin, self.display_range(selected)) {
            window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                window.paint_quad(
                    fill(bounds, self.inline_code_background)
                        .corner_radii(px(3.))
                        .border_widths(Edges::all(px(1.)))
                        .border_color(self.inline_code_border),
                );
            });
        }
    }

    pub fn paint(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        self.paint_inline_background(origin, 0..0, window);
        self.paint_text(origin, window, cx);
    }

    fn decorations(&self, bytes: Range<usize>, color: Option<Hsla>) -> Vec<DecorationRun> {
        let mut offset = 0;
        self.shaping_runs
            .iter()
            .filter_map(|run| {
                let start = offset;
                offset += run.len;
                let len = offset.min(bytes.end).saturating_sub(start.max(bytes.start));
                (len > 0).then_some(DecorationRun {
                    len: len as u32,
                    color: color.unwrap_or(run.color),
                    background_color: None,
                    underline: run.underline.map(|s| UnderlineStyle {
                        color: color.or(s.color),
                        ..s
                    }),
                    strikethrough: run.strikethrough.map(|s| StrikethroughStyle {
                        color: color.or(s.color),
                        ..s
                    }),
                })
            })
            .collect()
    }

    /// Reuse the original glyphs and wrap positions: a temporary color must not
    /// reshape ligatures, change font metrics, or invalidate cached table shapes.
    pub fn paint_highlighted_text(
        &self,
        origin: Point<Pixels>,
        range: Range<usize>,
        color: Hsla,
        window: &mut Window,
        cx: &mut App,
    ) {
        if range.is_empty() {
            self.paint_text(origin, window, cx);
            return;
        }
        if let Some(prediction) = self.prediction() {
            for part in &prediction.parts {
                part.layout.paint_highlighted_text(
                    origin + part.origin,
                    part.local_range(range.clone()),
                    color,
                    window,
                    cx,
                );
            }
            return;
        }
        self.paint_inline_media(origin, window);
        let highlight = (self.display_range(range.clone()), color);
        for quad in self.styled_bullet_quads(origin, Some(highlight)) {
            window.paint_quad(quad);
        }
        // Paint the normal text outside the highlighted rectangles, and the
        // same shaped glyphs with new decorations inside them. Clipping, rather
        // than shaping fragments, also preserves glyphs spanning the boundary.
        let rects = self.selection(range, origin);
        let mut wrapped_origin = origin;
        for (index, visual) in self.visuals.iter().enumerate() {
            let wrapped = &self.lines[visual.line];
            let line = &wrapped.unwrapped_layout;
            let shift = point(px(0.), self.baseline_shift(line));
            let y = origin.y + px(index as f32 * self.line_height);
            if index == 0 || self.visuals[index - 1].line != visual.line {
                wrapped_origin.y = y;
            }
            let row = Bounds::new(point(origin.x, y), size(self.width, px(self.line_height)));
            let text_origin = row.origin + shift;
            let highlighted = rects.iter().find(|rect| rect.top() == y);
            let clips = if let Some(highlighted) = highlighted {
                vec![
                    Bounds::from_corners(row.origin, point(highlighted.left(), row.bottom())),
                    Bounds::from_corners(point(highlighted.right(), row.top()), row.bottom_right()),
                ]
            } else {
                vec![row]
            };
            let bounds = Some(Bounds::new(
                wrapped_origin,
                size(self.width, wrapped.size(px(self.line_height)).height),
            ));
            for clip in clips {
                if clip.size.width <= px(0.) {
                    continue;
                }
                window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                    if !visual.fragments.is_empty() {
                        self.paint_fragments(visual, text_origin, None, window, cx);
                        return;
                    }
                    wrapped
                        .paint_background(
                            wrapped_origin,
                            px(self.line_height),
                            self.align,
                            bounds,
                            window,
                            cx,
                        )
                        .ok();
                    wrapped
                        .paint(
                            wrapped_origin + shift,
                            px(self.line_height),
                            self.align,
                            bounds,
                            window,
                            cx,
                        )
                        .ok();
                });
            }
            let Some(highlighted) = highlighted else {
                continue;
            };
            window.with_content_mask(
                Some(ContentMask {
                    bounds: *highlighted,
                }),
                |window| {
                    if !visual.fragments.is_empty() {
                        self.paint_fragments(visual, text_origin, Some(color), window, cx);
                        return;
                    }
                    let decorations =
                        self.decorations(visual.start..visual.start + line.len, Some(color));
                    line.paint(
                        text_origin + point(visual.shift - visual.x, px(0.)),
                        px(self.line_height),
                        TextAlign::Left,
                        None,
                        &decorations,
                        window,
                        cx,
                    )
                    .ok();
                },
            );
        }
    }

    pub fn paint_text(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        if let Some(prediction) = self.prediction() {
            for part in &prediction.parts {
                part.layout.paint_text(origin + part.origin, window, cx);
            }
            return;
        }
        self.paint_inline_media(origin, window);
        for quad in self.styled_bullet_quads(origin, None) {
            window.paint_quad(quad);
        }
        let mut origin = origin;
        let mut visual_index = 0;
        for line in &self.lines {
            let shift = point(px(0.), self.baseline_shift(&line.unwrapped_layout));
            let rows = line.wrap_boundaries.len() + 1;
            let visuals = &self.visuals[visual_index..visual_index + rows];
            visual_index += rows;
            if !visuals[0].fragments.is_empty() {
                for visual in visuals {
                    self.paint_fragments(visual, origin + shift, None, window, cx);
                    origin.y += px(self.line_height);
                }
                continue;
            }
            let bounds = Some(Bounds::new(
                origin,
                size(self.width, line.size(px(self.line_height)).height),
            ));
            line.paint_background(origin, px(self.line_height), self.align, bounds, window, cx)
                .ok();
            line.paint(
                origin + shift,
                px(self.line_height),
                self.align,
                bounds,
                window,
                cx,
            )
            .ok();
            origin.y += line.size(px(self.line_height)).height;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::italic_font;
    use gpui::{FontStyle, FontWeight, font};

    #[gpui::test]
    fn shaped_rows_use_font_metrics_but_not_the_scroll_estimate(cx: &mut gpui::TestAppContext) {
        use super::TextLayout;
        use gpui::px;
        use language::{Alignment, RichLine};

        cx.update(theme::init);
        let (_, visual) = cx.add_window_view(|_, _| gpui::Empty);
        visual.update(|window, cx| {
            let mut typography = settings::Typography {
                buffer_font_size: 48,
                code_font_size: 48,
                ..Default::default()
            };
            let mut below_estimate = false;
            for minimum in [16, 96] {
                typography.document.line_height = minimum;
                typography.document.code_line_height = minimum;
                for (text, code, heading) in [
                    ("中文 🙂", false, 0),
                    ("", false, 0),
                    ("title", false, 1),
                    ("code", true, 0),
                ] {
                    let layout = TextLayout::with_typography(
                        &RichLine {
                            text: text.into(),
                            code,
                            ..Default::default()
                        },
                        heading,
                        false,
                        false,
                        px(800.),
                        Alignment::Left,
                        window,
                        &theme::theme(cx),
                        &typography,
                    );
                    let metrics = layout
                        .lines
                        .iter()
                        .map(|line| {
                            f32::from(line.unwrapped_layout.ascent + line.unwrapped_layout.descent)
                        })
                        .fold(0., f32::max);
                    assert!(metrics > 0., "even an empty line measures its font");
                    assert_eq!(layout.line_height(), f32::from(minimum).max(metrics));
                    below_estimate |=
                        layout.line_height() < typography.font_size(code, heading) * 1.2;
                }
            }
            assert!(
                below_estimate,
                "the old multiplier would change a measured row"
            );
        });
    }

    #[gpui::test]
    fn wrapped_prose_keeps_fitting_words_and_graphemes_intact(cx: &mut gpui::TestAppContext) {
        use super::TextLayout;
        use gpui::px;
        use language::{Alignment, RichLine};
        use unicode_segmentation::UnicodeSegmentation;

        cx.update(theme::init);
        let (_, visual) = cx.add_window_view(|_, _| gpui::Empty);
        visual.update(|window, _| {
            let mut shape = |text: &str, width, align| {
                TextLayout::new(
                    &RichLine {
                        text: text.into(),
                        ..Default::default()
                    },
                    0,
                    false,
                    false,
                    width,
                    align,
                    window,
                    &theme::LIGHT,
                )
            };
            let width = shape("abc def", px(f32::MAX), Alignment::Left).unwrapped_width();
            for align in [Alignment::Left, Alignment::Center, Alignment::Right] {
                let layout = shape("abc def next", width, align);
                assert_eq!(layout.visuals.len(), 2);
                assert_eq!(layout.visuals[0].bytes, 0.."abc def ".len());
                for byte in [0, 4, 7, 8] {
                    assert_eq!(layout.index_at(layout.position(byte)), byte);
                }
                let layout = shape("abc defgh", width, align);
                assert_eq!(layout.visuals[0].bytes, 0.."abc ".len());
            }

            // Give a long word room for part, but not all, of a grapheme.
            let word = format!("前 {} 后", "e\u{301}".repeat(20));
            let layout = shape(&word, width, Alignment::Left);
            let starts: Vec<_> = word.grapheme_indices(true).map(|(byte, _)| byte).collect();
            assert!(layout.visuals[0].bytes.end > "前 ".len());
            for (row, visual) in layout.visuals.iter().enumerate() {
                let byte = visual.bytes.start;
                assert!(starts.contains(&byte));
                let leading = layout.position(byte);
                assert_eq!(layout.index_at(leading), byte);
                if row > 0 {
                    // A bar hits the same byte on both sides of the wrap.
                    // A block at the trailing edge covers the full prior grapheme.
                    let trailing = layout.position_at_wrap(byte, true);
                    assert_eq!(layout.visual_line_at(trailing.y), row - 1);
                    assert_eq!(layout.visual_line_at(leading.y), row);
                    assert_eq!(layout.index_at(trailing), byte);
                    let previous = word[..byte].grapheme_indices(true).next_back().unwrap().0;
                    assert_eq!(layout.cursor_index_at(trailing, true), previous);
                }
            }
        });
    }

    fn assert_pending_layout(
        rich: &language::RichLine,
        byte: usize,
        expected: &language::RichLine,
        window: &mut gpui::Window,
        cx: &gpui::App,
    ) {
        use super::TextLayout;
        use gpui::{point, px};
        use language::Alignment;
        let theme = theme::theme(cx);
        let typography = settings::Typography {
            document: theme.markdown,
            ..Default::default()
        };
        for width in [32., 400.] {
            for align in [Alignment::Left, Alignment::Center, Alignment::Right] {
                let layout = TextLayout::with_pending_input(
                    rich,
                    0,
                    false,
                    false,
                    px(width),
                    align,
                    window,
                    &theme,
                    &typography,
                    Some((byte, "jk")),
                );
                let reference =
                    TextLayout::new(expected, 0, false, false, px(width), align, window, &theme);
                let displayed = layout
                    .lines
                    .iter()
                    .map(|line| line.text.as_ref())
                    .collect::<Vec<_>>()
                    .join("\n");
                assert_eq!(displayed, expected.text);
                assert_eq!(layout.pending_input_text().as_deref(), Some("jk"));
                assert!(
                    layout
                        .shaping_runs
                        .iter()
                        .any(|run| run.underline.is_some())
                );
                assert_eq!(layout.inline_code, reference.inline_code);
                let map = |source| source + usize::from(source > byte) * 2;
                for source in rich
                    .text
                    .char_indices()
                    .map(|(byte, _)| byte)
                    .chain([rich.text.len()])
                {
                    let position = reference.position(map(source));
                    assert_eq!(layout.position(source), position);
                    assert_eq!(
                        layout.pending_input().unwrap().source_byte(map(source)),
                        source
                    );
                    // Preserve nearest-hit rounding, removing only preview bytes.
                    let hit = reference.index_at(position);
                    assert_eq!(
                        layout.index_at(position),
                        hit - hit.saturating_sub(byte).min(2)
                    );
                }
                let origin = point(px(11.), px(17.));
                for source in [0..0, 0..byte, byte..rich.text.len(), 0..rich.text.len()] {
                    let display = map(source.start)..map(source.end);
                    assert_eq!(
                        layout.selection(source.clone(), origin),
                        reference.selection(display.clone(), origin)
                    );
                    assert_eq!(
                        layout.selection_background(source.clone(), origin, true),
                        reference.selection_background(display.clone(), origin, true)
                    );
                    assert_eq!(
                        layout.inline_code_regions(origin, layout.display_range(source)),
                        reference.inline_code_regions(origin, display)
                    );
                }
                assert_eq!(layout.index_at(reference.position(byte + 1)), byte);
                assert_eq!(layout.height(), reference.height());
            }
        }
    }

    #[gpui::test]
    fn pending_input_reshapes_text_and_preserves_source_coordinates(cx: &mut gpui::TestAppContext) {
        use language::RichLine;
        cx.update(theme::init);
        let (_, visual) = cx.add_window_view(|_, _| gpui::Empty);
        visual.update(|window, cx| {
            for text in ["", "hello", "中文 abcdefghijklmnopqrstuvwxyz"] {
                let rich = RichLine {
                    text: text.into(),
                    ..Default::default()
                };
                for byte in text
                    .char_indices()
                    .map(|(byte, _)| byte)
                    .chain([text.len()])
                {
                    let expected = RichLine {
                        text: format!("{}jk{}", &text[..byte], &text[byte..]),
                        ..Default::default()
                    };
                    assert_pending_layout(&rich, byte, &expected, window, cx);
                }
            }
        });
    }

    #[gpui::test]
    fn pending_input_maps_selections_and_inline_code_once(cx: &mut gpui::TestAppContext) {
        use language::{RichLine, Span, Style};
        cx.update(theme::init);
        let (_, visual) = cx.add_window_view(|_, _| gpui::Empty);
        visual.update(|window, cx| {
            let rich = |text: &str, end| RichLine {
                text: text.into(),
                spans: vec![Span {
                    bytes: 1..end,
                    style: Style::Code,
                }],
                ..Default::default()
            };
            assert_pending_layout(&rich("abcdef", 5), 3, &rich("abcjkdef", 7), window, cx);
        });
    }

    #[gpui::test]
    fn visible_backticks_disable_only_their_glyph_composition(cx: &mut gpui::TestAppContext) {
        use super::TextLayout;
        use gpui::{FontFeatures, px};
        use language::{Alignment, RichLine, Span, Style};

        cx.update(theme::init);
        let (_, visual) = cx.add_window_view(|_, _| gpui::Empty);
        visual.update(|window, _| {
            for text in [
                "`",
                "``",
                "```",
                "```rust",
                "中文`` => ffi `x`后",
                "plain => ffi",
            ] {
                for (monospace, code, styles) in [
                    (false, false, vec![]),
                    (true, false, vec![]),
                    (false, true, vec![]),
                    (false, false, vec![Style::Code, Style::Bold, Style::Italic]),
                ] {
                    let rich = RichLine {
                        text: text.into(),
                        code,
                        spans: styles
                            .iter()
                            .map(|style| Span {
                                bytes: 0..text.len(),
                                style: *style,
                            })
                            .collect(),
                        ..Default::default()
                    };
                    let layout = TextLayout::new(
                        &rich,
                        0,
                        monospace,
                        false,
                        px(600.),
                        Alignment::Left,
                        window,
                        &theme::LIGHT,
                    );
                    let mut byte = 0;
                    for run in &layout.shaping_runs {
                        let fragment = &text[byte..byte + run.len];
                        byte += run.len;
                        if fragment.contains('`') {
                            assert!(fragment.chars().all(|ch| ch == '`'), "{fragment}");
                            assert_eq!(
                                run.font.features.tag_value_list(),
                                &[("ccmp".parse().unwrap(), 0)]
                            );
                        } else {
                            assert_eq!(run.font.features, FontFeatures::default());
                        }
                        if styles.contains(&Style::Bold) {
                            assert_eq!(run.font.weight, FontWeight::BOLD);
                            assert_eq!(run.font.style, FontStyle::Italic);
                        }
                    }
                    assert_eq!(byte, text.len());
                    assert_eq!(layout.lines[0].text.as_ref(), text);
                    if text.chars().all(|ch| ch == '`') {
                        assert_eq!(layout.shaping_runs.len(), 1);
                    }
                }
            }
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn block_cursor_replays_original_clusters_without_shaping_isolated_characters(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::{LineLayout, WrappedLineLayout, px, rgb};
        use language::{Alignment, RichLine};
        use std::sync::Arc;
        cx.update(theme::init);
        let (_, visual) = cx.add_window_view(|_, _| gpui::Empty);
        visual.update(|window, cx| {
            let text = "公式：office。AV e\u{301}";
            let mut layout = super::TextLayout::new(
                &RichLine {
                    text: text.into(),
                    ..Default::default()
                },
                0,
                false,
                false,
                px(800.),
                Alignment::Left,
                window,
                &theme::theme(cx),
            );
            // The test platform need not have a font that substitutes ffi.
            // Model one shaped cluster covering three source caret positions.
            let ffi = text.find("ffi").unwrap();
            let wrapped = &mut layout.lines[0];
            let original = &wrapped.unwrapped_layout;
            let mut runs = original.runs.clone();
            for run in &mut runs {
                run.glyphs = std::mem::take(&mut run.glyphs)
                    .into_iter()
                    .filter(|g| !(ffi + 1..ffi + 3).contains(&g.index))
                    .collect();
            }
            let line = Arc::new(LineLayout {
                runs,
                font_size: original.font_size,
                ascent: original.ascent,
                descent: original.descent,
                width: original.width,
                len: original.len,
            });
            **wrapped = Arc::new(WrappedLineLayout {
                unwrapped_layout: line.clone(),
                ..Default::default()
            });
            for (byte, _) in text.char_indices() {
                let (width, cursor) = layout.block_cursor(byte, rgb(0).into(), window);
                assert!(Arc::ptr_eq(&cursor.line, &line));
                if (ffi..ffi + 3).contains(&byte) {
                    assert_eq!(width, line.x_for_index(ffi + 3) - line.x_for_index(ffi));
                    assert_eq!(
                        layout.position(byte).x + cursor.origin_adjustment,
                        line.x_for_index(ffi)
                    );
                }
            }
        });
    }

    #[gpui::test]
    fn block_cursor_preserves_source_baseline_with_mixed_font_metrics(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::TextLayout;
        use gpui::{LineLayout, WrappedLineLayout, px, rgb};
        use language::{Alignment, RichLine};
        use std::sync::Arc;

        cx.update(theme::init);
        let (_, visual) = cx.add_window_view(|_, _| gpui::Empty);
        visual.update(|window, cx| {
            for (heading, monospace, code) in [
                (0, false, false),
                (1, false, false),
                (0, true, false),
                (0, false, true),
            ] {
                for width in [90., 800.] {
                    for (extra_ascent, extra_descent) in [(0., 0.), (8., 2.), (2., 8.), (8., 8.)] {
                        let rich = RichLine {
                            text: "中文 https://example.test/path".into(),
                            code,
                            ..Default::default()
                        };
                        let mut layout = TextLayout::new(
                            &rich,
                            heading,
                            monospace,
                            false,
                            px(width),
                            Alignment::Left,
                            window,
                            &theme::theme(cx),
                        );
                        // The test platform uses uniform font metrics. Model
                        // fallback fonts explicitly so this regression does not
                        // depend on which CJK fonts the test machine has.
                        let wrapped = &mut layout.lines[0];
                        let line = &wrapped.unwrapped_layout;
                        **wrapped = Arc::new(WrappedLineLayout {
                            unwrapped_layout: Arc::new(LineLayout {
                                ascent: line.ascent + px(extra_ascent),
                                descent: line.descent + px(extra_descent),
                                font_size: line.font_size,
                                width: line.width,
                                runs: line.runs.clone(),
                                len: line.len,
                            }),
                            wrap_boundaries: wrapped.wrap_boundaries.clone(),
                            wrap_width: wrapped.wrap_width,
                        });
                        assert_eq!(layout.visuals.len() > 1, width == 90.);
                        // Exercise both native metrics and a CJK face even on
                        // test machines without any installed Han fonts.
                        layout.ideograph_center = (!monospace && !code)
                            .then_some(layout.lines[0].unwrapped_layout.font_size * 0.38);
                        let source = &layout.lines[0].unwrapped_layout;
                        let baseline = px(layout.line_height()) / 2.
                            + layout.ideograph_center.unwrap_or((source.ascent - source.descent) / 2.);
                        assert!((layout.first_baseline() - baseline).abs() < px(0.001));
                        for byte in rich
                            .text
                            .char_indices()
                            .map(|(byte, _)| byte)
                            .chain(std::iter::once(rich.text.len()))
                        {
                            let (_, cursor) = layout.block_cursor(byte, rgb(0).into(), window);
                            for height in [layout.line_height(), 64.] {
                                let top = layout.position(byte).y;
                                let source_baseline = top + baseline
                                    + (px(height) - px(layout.line_height())) / 2.;
                                let cursor_baseline = top
                                    + cursor.baseline_offset
                                    + (px(height) - cursor.line.ascent - cursor.line.descent) / 2.
                                    + cursor.line.ascent;
                                assert!(
                                    (cursor_baseline - source_baseline).abs() < px(0.001),
                                    "heading={heading} monospace={monospace} code={code} \
                                     width={width} byte={byte} metrics=({extra_ascent}, {extra_descent})"
                                );
                            }
                        }
                    }
                }
            }
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn prediction_font_inherits_current_prose_or_source_font_unless_overridden(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::TextLayout;
        use gpui::px;
        use language::{Alignment, RichLine};
        cx.update(theme::init);
        let (_, visual) = cx.add_window_view(|_, _| gpui::Empty);
        visual.update(|window, cx| {
            let rich = RichLine {
                text: "1+2".into(),
                ..Default::default()
            };
            for family in ["DejaVu Sans", "Liberation Sans"] {
                let typography = settings::Typography {
                    buffer_font_family: family.into(),
                    code_font_family: Some("DejaVu Sans Mono".into()),
                    ..Default::default()
                };
                for monospace in [false, true] {
                    for override_font in [None, Some("DejaVu Serif".to_owned())] {
                        let preferences = settings::MathPrediction {
                            font_family: override_font.clone(),
                            ..Default::default()
                        };
                        let theme = theme::theme(cx);
                        let layout = TextLayout::with_typography(
                            &rich,
                            0,
                            monospace,
                            false,
                            px(800.),
                            Alignment::Left,
                            window,
                            &theme,
                            &typography,
                        )
                        .with_prediction(
                            &rich,
                            3,
                            " = 3",
                            0,
                            monospace,
                            window,
                            &theme,
                            &typography,
                            &preferences,
                        );
                        let hint = &layout.prediction().unwrap().parts[1].layout;
                        let expected = override_font.as_deref().unwrap_or(if monospace {
                            typography.code_family()
                        } else {
                            &typography.buffer_font_family
                        });
                        assert_eq!(hint.base_font_spec.family.as_ref(), expected);
                        assert_eq!(hint.lines[0].unwrapped_layout.font_size, px(14.));
                    }
                }
            }
        });
    }

    #[gpui::test]
    fn prediction_fonts_wrapping_and_source_coordinates(cx: &mut gpui::TestAppContext) {
        use super::TextLayout;
        use gpui::{point, px};
        use language::{Alignment, RichLine};
        cx.update(theme::init);
        let (_, visual) = cx.add_window_view(|_, _| gpui::Empty);
        visual.update(|window, cx| {
            let rich = RichLine {
                text: "中文😀 aa 1+10 more words after the calculation".into(),
                ..Default::default()
            };
            let byte = rich.text.find(" more").unwrap();
            for width in [90., 180., 800.] {
                for size in [10, 24, 48] {
                    let typography = settings::Typography::default();
                    let preferences = settings::MathPrediction {
                        font_family: Some("DejaVu Sans Mono".into()),
                        font_size: size,
                        color: Some("#aabbcc".into()),
                        ..Default::default()
                    };
                    let theme = theme::theme(cx);
                    let layout = TextLayout::with_typography(
                        &rich,
                        0,
                        false,
                        false,
                        px(width),
                        Alignment::Left,
                        window,
                        &theme,
                        &typography,
                    )
                    .with_prediction(
                        &rich,
                        byte,
                        " = 11",
                        0,
                        false,
                        window,
                        &theme,
                        &typography,
                        &preferences,
                    );
                    let prediction = layout.prediction().unwrap();
                    let hint = &prediction.parts[1];
                    assert_eq!(
                        hint.layout.base_font_spec.family.as_ref(),
                        "DejaVu Sans Mono"
                    );
                    assert_eq!(
                        hint.layout.lines[0].unwrapped_layout.font_size,
                        px(f32::from(size))
                    );
                    assert_eq!(layout.index_at(hint.origin + point(px(2.), px(2.))), byte);
                    for (index, _) in rich.text.char_indices() {
                        let position = layout.position(index);
                        assert_eq!(
                            layout.index_at(position + point(px(-0.1), px(1.))),
                            index,
                            "width={width} size={size} index={index} pos={position:?} parts={:?}",
                            prediction
                                .parts
                                .iter()
                                .map(|p| (&p.source, p.origin, p.layout.height()))
                                .collect::<Vec<_>>()
                        );
                        assert!(position.y < layout.height());
                    }
                    for pair in prediction.parts.windows(2) {
                        let left_end = pair[0].origin
                            + pair[0].layout.position(if pair[0].source.is_empty() {
                                " = 11".len()
                            } else {
                                pair[0].source.len()
                            });
                        assert!(pair[1].origin.y > left_end.y || pair[1].origin.x >= left_end.x);
                    }
                }
            }
        });
    }

    #[gpui::test]
    fn inline_code_insets_are_part_of_layout_but_not_the_text(cx: &mut gpui::TestAppContext) {
        use super::TextLayout;
        use gpui::{point, px, rgb};
        use language::{Alignment, Projection};

        cx.update(theme::init);
        let (_, visual) = cx.add_window_view(|_, _| gpui::Empty);
        visual.update(|window, _| {
            let source = "变量`x`与``a`b``。";
            let typography = settings::Typography {
                code_font_family: Some("DejaVu Sans Mono".into()),
                ..Default::default()
            };
            for heading in [0, 2] {
                for cursor in [0, source.find('x').unwrap()] {
                    let p = Projection::markdown(source, false).reveal_inline(source, cursor);
                    let layout = TextLayout::with_typography(
                        &p.rich,
                        heading,
                        false,
                        false,
                        px(700.),
                        Alignment::Left,
                        window,
                        &theme::LIGHT,
                        &typography,
                    );
                    assert_eq!(layout.lines[0].text.as_ref(), p.rich.text);
                    assert_eq!(layout.inline_code.len(), 2);
                    let size = px(typography.font_size(false, heading));
                    let code_size = if heading == 0 { size * 0.9 } else { size };
                    for (range, text) in layout.inline_code.iter().zip(["x", "a`b"]) {
                        assert_eq!(&p.rich.text[range.clone()], text);
                        let fragment = layout.visuals[0]
                            .fragments
                            .iter()
                            .find(|f| f.bytes == *range)
                            .unwrap();
                        assert_eq!(fragment.line.font_size, code_size);
                        let bounds =
                            layout.inline_code_bounds(range.clone(), point(px(0.), px(0.)))[0];
                        assert_eq!(fragment.x, bounds.left() + px(3.));
                        let (cell, cursor) =
                            layout.block_cursor(range.start, rgb(0).into(), window);
                        assert_eq!(cursor.line.font_size, code_size);
                        assert_eq!(cursor.cell_x, -px(3.));
                        if text == "x" {
                            assert_eq!(cell, bounds.size.width);
                            let width = window.text_system().layout_width(
                                fragment.line.runs[0].font_id,
                                code_size,
                                'x',
                            );
                            assert!((f32::from(cell - width) - 6.).abs() < 0.1);
                        }
                    }
                    for (byte, _) in p.rich.text.char_indices() {
                        assert_eq!(layout.index_at(layout.position(byte)), byte);
                    }
                }
            }
            window.remove_window();
        });
    }

    #[gpui::test]
    fn inline_code_has_one_compact_background_and_excludes_selection(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::{LINE_HEIGHT, TextLayout};
        use gpui::{point, px};
        use language::{Alignment, Projection};
        cx.update(theme::init);
        let (_, visual) = cx.add_window_view(|_, _| gpui::Empty);
        visual.update(|window, cx| {
            let source = "*emphasis* and `inline code`";
            for cursor in [0, source.find("code").unwrap()] {
                let p = Projection::markdown(source, false).reveal_inline(source, cursor);
                for width in [800., 90.] {
                    let layout = TextLayout::new(
                        &p.rich,
                        0,
                        false,
                        false,
                        px(width),
                        Alignment::Left,
                        window,
                        &theme::theme(cx),
                    );
                    assert_eq!(layout.inline_code.len(), 1);
                    let range = layout.inline_code[0].clone();
                    assert_eq!(&p.rich.text[range.clone()], "inline code");
                    for row in &layout.visuals {
                        let fragments = &row.fragments;
                        assert_eq!(fragments.first().unwrap().bytes.start, row.bytes.start);
                        assert_eq!(fragments.last().unwrap().bytes.end, row.bytes.end);
                        for pair in fragments.windows(2) {
                            assert_eq!(pair[0].bytes.end, pair[1].bytes.start);
                        }
                    }
                    let origin = point(px(0.), px(0.));
                    let backgrounds = layout.inline_code_bounds(range.clone(), origin);
                    assert!(!backgrounds.is_empty());
                    for bounds in &backgrounds {
                        assert!(bounds.size.height < px(LINE_HEIGHT));
                        assert!(bounds.size.height > px(10.));
                    }
                    assert_eq!(
                        layout.inline_code_regions(origin, 0..0).len(),
                        backgrounds.len()
                    );
                    assert!(layout.inline_code_regions(origin, range.clone()).is_empty());
                    let selected = range.start + 1..range.end - 1;
                    let regions = layout.inline_code_regions(origin, selected.clone());
                    for (_, clip) in regions {
                        for selection in layout.selection(selected.clone(), origin) {
                            assert!(
                                clip.right() <= selection.left()
                                    || clip.left() >= selection.right()
                                    || clip.bottom() <= selection.top()
                                    || clip.top() >= selection.bottom()
                            );
                        }
                    }
                }
            }
        });
        visual.update(|window, _| window.remove_window());
    }

    #[test]
    fn missing_italic_face_uses_a_distinct_fallback_and_preserves_weight() {
        let mut requested = font("DejaVu Sans");
        requested.weight = FontWeight::BOLD;
        let native = italic_font(requested.clone(), |_| true);
        assert_eq!(native.family, requested.family);
        assert_eq!(native.style, FontStyle::Italic);
        let fallback = italic_font(requested, |candidate| candidate.family == "Liberation Sans");
        assert_eq!(fallback.family, "Liberation Sans");
        assert_eq!(fallback.style, FontStyle::Italic);
        assert_eq!(fallback.weight, FontWeight::BOLD);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[gpui::test]
    fn synthetic_italic_highlight_ends_before_upright_text_and_covers_wraps(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::TextLayout;
        use gpui::{Point, px};
        use language::{Alignment, Projection};

        let system = gpui_platform::current_text_system();
        let family = if cfg!(target_os = "macos") {
            "PingFang SC"
        } else {
            "Noto Sans CJK SC"
        };
        if cfg!(target_os = "linux") && system.font_id(&font(family)).is_err() {
            return;
        }
        let mut cx =
            gpui::TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, system);
        cx.update(theme::init);
        let (_, visual) = cx.add_window_view(|_, _| gpui::Empty);
        visual.update(|window, _| {
            let mut layout = |source: &str, width| {
                let projection = Projection::markdown(source, false);
                TextLayout::with_typography(
                    &projection.rich,
                    0,
                    false,
                    false,
                    width,
                    Alignment::Left,
                    window,
                    &theme::LIGHT,
                    &settings::Typography {
                        buffer_font_family: family.into(),
                        ..Default::default()
                    },
                )
            };
            let plain = layout("中文斜体正文", px(600.));
            let edge = "中文斜体".len();
            let extra = plain.lines[0].unwrapped_layout.font_size / 4.;
            for source in ["==*中文斜体*==正文", "==***中文斜体***==正文"] {
                let row = layout(source, px(600.));
                let rect = row.selection(0..edge, Point::default())[0];
                assert_eq!(row.position(3), plain.position(3));
                assert_eq!(rect.right(), plain.position(edge).x + extra);
                assert_eq!(rect.right(), row.position(edge).x);
                assert_eq!(row.index_at(row.position(edge)), edge);

                // Two upright glyphs would fit, but their slanted ink would not.
                let wrapped = layout(source, plain.position(6).x);
                let rects = wrapped.selection(0..edge, Point::default());
                assert_eq!(rects.len(), 4);
                for (i, rect) in rects.iter().enumerate() {
                    assert_eq!(rect.right(), plain.position(3).x + extra);
                    assert_eq!(rect.right(), wrapped.position_at_wrap((i + 1) * 3, true).x);
                }
            }
        });
        cx.quit();
    }

    #[gpui::test]
    fn nested_markdown_attributes_are_passed_to_the_shaper(cx: &mut gpui::TestAppContext) {
        use super::TextLayout;
        use gpui::px;
        use language::Alignment;
        cx.update(theme::init);
        let (_, visual) = cx.add_window_view(|_, _| gpui::Empty);
        visual.update(|window, _| {
            for (source, weight) in [
                ("***both***", FontWeight::BOLD),
                ("<b><em>both</em></b>", FontWeight::BOLD),
                ("[***both***](https://example.com)", FontWeight::BOLD),
                ("*中文斜体*", FontWeight::NORMAL),
                ("***加粗斜体***", FontWeight::BOLD),
                ("==*高亮斜体*==", FontWeight::NORMAL),
                ("==***加粗高亮斜体***==", FontWeight::BOLD),
            ] {
                let projection = language::Projection::markdown(source, false);
                if source.starts_with("==") {
                    assert!(projection.rich.spans.iter().any(|span| {
                        span.style == language::Style::Highlight
                            && span.bytes == (0..projection.rich.text.len())
                    }));
                }
                let layout = TextLayout::new(
                    &projection.rich,
                    0,
                    false,
                    false,
                    px(600.),
                    Alignment::Left,
                    window,
                    &theme::LIGHT,
                );
                let actual = &layout.shaping_runs[0].font;
                assert_eq!(actual.weight, weight, "{source}");
                assert_eq!(actual.style, FontStyle::Italic, "{source}");
                assert!(layout.position(projection.rich.text.len()).x > px(0.));
            }
        });
    }
}
