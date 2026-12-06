//! Per-surface Markdown colors. Never installs or changes the application theme.
use crate::{DARK, LIGHT, Theme};

fn mix(a: u32, b: u32, amount: f64) -> u32 {
    [16, 8, 0].into_iter().fold(0, |result, shift| {
        let a = ((a >> shift) & 255) as f64;
        let b = ((b >> shift) & 255) as f64;
        result | (((a + (b - a) * amount).round() as u32) << shift)
    })
}

fn luminance(color: u32) -> f64 {
    let linear = |shift: u32| {
        let value = ((color >> shift) & 255u32) as f64 / 255.;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    linear(16) * 0.2126 + linear(8) * 0.7152 + linear(0) * 0.0722
}

fn contrast(a: u32, b: u32) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn readable(color: u32, ink: u32, surfaces: &[u32]) -> u32 {
    (0..=100)
        .map(|step| mix(color, ink, step as f64 / 100.))
        .find(|color| {
            surfaces
                .iter()
                .all(|surface| contrast(*color, *surface) >= 4.5)
        })
        .unwrap_or(ink)
}

/// Derive restrained, same-hue blocks from the host's paper. Keep geometry from
/// the user's document theme, but select syntax colors for the paper's actual
/// luminance rather than the application's light/dark setting.
pub fn on_paper(base: &Theme, paper: u32) -> Theme {
    let ink = if contrast(0, paper) >= contrast(0xffffff, paper) {
        0
    } else {
        0xffffff
    };
    let dark = ink == 0xffffff;
    let tone = |amount: f64| {
        // Near middle gray, a strong tint can undermine text contrast.
        (0..=20)
            .rev()
            .map(|step| mix(paper, ink, amount * step as f64 / 20.))
            .find(|surface| contrast(ink, *surface) >= 4.5)
            .unwrap_or(paper)
    };
    let block = tone(0.055);
    let header = tone(0.08);
    let surfaces = [paper, block, header];
    let mut result = if dark { DARK } else { LIGHT };
    result.name = base.name;
    result.markdown = base.markdown;
    result.background = paper;
    result.table_body = paper;
    result.table_alternate = paper;
    result.quote = paper;
    result.table_header = header;
    result.code_block = block;
    result.panel = block;
    result.button = header;
    result.hover = header;
    result.border = mix(paper, ink, 0.22);
    result.border_variant = mix(paper, ink, 0.12);
    result.table_border = result.border;
    result.rule = result.border;
    result.quote_border = mix(paper, ink, 0.38);
    result.text = readable(result.text, ink, &surfaces);
    result.editor_text = readable(result.editor_text, ink, &surfaces);
    result.muted = readable(result.muted, ink, &surfaces);
    result.caret = result.editor_text;
    result.accent = readable(result.accent, ink, &surfaces);
    let syntax = &mut result.syntax;
    for color in [
        &mut syntax.heading,
        &mut syntax.bold,
        &mut syntax.italic,
        &mut syntax.string,
        &mut syntax.keyword,
        &mut syntax.function,
        &mut syntax.type_name,
        &mut syntax.operator,
        &mut syntax.property,
        &mut syntax.constant,
        &mut syntax.punctuation,
        &mut syntax.comment_doc,
        &mut syntax.number,
        &mut syntax.comment,
    ] {
        *color = readable(*color, ink, &surfaces);
    }
    syntax.inline_code_background = block;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paper_palette_keeps_geometry_and_readable_text_on_all_surfaces() {
        for base in [LIGHT, DARK] {
            for paper in [
                0xffdf6b, 0xfcc2d7, 0xb2f2bb, 0xa5d8ff, 0x202020, 0x777777, 0x747474, 0, 0xffffff,
                0x0000ff, 0xff0000,
            ] {
                let palette = on_paper(&base, paper);
                assert_eq!(palette.markdown, base.markdown);
                assert_eq!(palette.background, paper);
                assert_eq!(palette.table_body, paper);
                assert_eq!(palette.table_alternate, paper);
                assert_eq!(palette.quote, paper);
                for surface in [paper, palette.code_block, palette.table_header] {
                    for foreground in [
                        palette.text,
                        palette.editor_text,
                        palette.muted,
                        palette.syntax.heading,
                        palette.syntax.bold,
                        palette.syntax.italic,
                        palette.syntax.string,
                        palette.syntax.keyword,
                        palette.syntax.function,
                        palette.syntax.type_name,
                        palette.syntax.operator,
                        palette.syntax.property,
                        palette.syntax.constant,
                        palette.syntax.punctuation,
                        palette.syntax.comment_doc,
                        palette.syntax.number,
                        palette.syntax.comment,
                    ] {
                        assert!(
                            contrast(foreground, surface) >= 4.5,
                            "{paper:06x} {foreground:06x} {surface:06x}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn paper_not_application_mode_selects_the_palette() {
        let mut light = on_paper(&LIGHT, 0x202020);
        let dark = on_paper(&DARK, 0x202020);
        // Names and document geometry remain host-owned; only colors follow paper.
        light.name = dark.name;
        light.markdown = dark.markdown;
        assert!(light == dark);
    }
}
