#![cfg(any(target_os = "linux", target_os = "macos"))]

use gpui::{
    Font, FontFallbacks, FontId, FontRun, FontStyle, FontWeight, GlyphId, LineLayout,
    PlatformTextSystem, RenderGlyphParams, font, point, px,
};
use std::borrow::Cow;

fn layout(system: &dyn PlatformTextSystem, id: FontId, text: &str) -> LineLayout {
    system.layout_line(
        text,
        px(32.),
        &[FontRun {
            font_id: id,
            len: text.len(),
        }],
    )
}

fn render(system: &dyn PlatformTextSystem, font_id: FontId, glyph_id: GlyphId) -> (usize, Vec<u8>) {
    let params = RenderGlyphParams {
        font_id,
        glyph_id,
        font_size: px(32.),
        subpixel_variant: point(1, 0),
        scale_factor: 2.,
        is_emoji: false,
        subpixel_rendering: false,
        dilation: 0,
    };
    let bounds = system.glyph_raster_bounds(&params).unwrap();
    let (size, pixels) = system.rasterize_glyph(&params, bounds).unwrap();
    assert!(pixels.iter().any(|&p| p != 0));
    (size.width.0 as usize, pixels)
}

// The test font draws "y" as a solid rectangle. Compare its left edge near
// the top and bottom to catch a reversed transform or just wider padding.
fn slope((width, pixels): &(usize, Vec<u8>)) -> f32 {
    let edges = pixels
        .chunks_exact(*width)
        .filter_map(|row| row.iter().position(|&p| p >= 128));
    let edges: Vec<_> = edges.collect();
    let offset = edges.len() / 4;
    (edges[offset] as f32 - edges[3 * offset] as f32) / (2 * offset) as f32
}

#[test]
fn synthetic_italic_changes_ink_but_not_advances_or_the_regular_cache() {
    let system = gpui_platform::current_text_system();
    system
        .add_fonts(vec![
            Cow::Borrowed(include_bytes!(concat!(
                env!("GPUI_ROOT"),
                "/test_fonts/GpuiTestFallback-Regular.ttf"
            ))),
            Cow::Borrowed(include_bytes!(concat!(
                env!("GPUI_ROOT"),
                "/test_fonts/GpuiTestFallback-Bold.ttf"
            ))),
        ])
        .unwrap();
    for weight in [FontWeight::NORMAL, FontWeight::BOLD] {
        let regular = Font {
            weight,
            ..font("GpuiTestFallback")
        };
        let id = system.font_id(&regular).unwrap();
        let plain = layout(&*system, id, "yy");
        let glyph = plain.runs[0].glyphs[0].id;
        let upright = render(&*system, id, glyph);
        assert_eq!(slope(&upright), 0.);
        for style in [FontStyle::Italic, FontStyle::Oblique] {
            let slanted = system
                .font_id(&Font {
                    style,
                    ..regular.clone()
                })
                .unwrap();
            assert_ne!(id, slanted);
            let line = layout(&*system, slanted, "yy");
            assert_eq!(line.runs[0].font_id, slanted);
            assert_eq!(line.width, plain.width);
            assert_eq!(line.x_for_index(1), plain.x_for_index(1));
            let actual = slope(&render(&*system, slanted, glyph));
            assert!(
                (actual - 14_f32.to_radians().tan()).abs() < 0.06,
                "slope: {actual}"
            );
            assert_eq!(render(&*system, id, glyph), upright);
        }
    }
}

#[test]
fn color_glyph_keeps_its_real_face_while_upright_fallback_slants() {
    let system = gpui_platform::current_text_system();
    system
        .add_fonts(vec![
            Cow::Borrowed(include_bytes!(concat!(
                env!("GPUI_ROOT"),
                "/test_fonts/GpuiTestColor.ttf"
            ))),
            Cow::Borrowed(include_bytes!(concat!(
                env!("GPUI_ROOT"),
                "/test_fonts/GpuiTestFallback-Regular.ttf"
            ))),
        ])
        .unwrap();
    let primary = Font {
        fallbacks: Some(FontFallbacks::from_fonts(vec!["GpuiTestFallback".into()])),
        ..font("GpuiTestColor").italic()
    };
    let id = system.font_id(&primary).unwrap();
    let line = layout(&*system, id, "Ay");
    assert!(line.runs[0].glyphs[0].is_emoji);
    assert!(!italic::is_synthetic(line.runs[0].font_id));
    assert!(italic::is_synthetic(line.runs[1].font_id));
    assert_ne!(line.runs[1].glyphs[0].id.0, 0);
}

#[test]
fn an_italic_only_face_is_not_slanted_twice() {
    let system = gpui_platform::current_text_system();
    system
        .add_fonts(vec![Cow::Borrowed(include_bytes!(concat!(
            env!("GPUI_ROOT"),
            "/../../assets/fonts/ibm-plex-sans/IBMPlexSans-Italic.ttf"
        )))])
        .unwrap();
    for family in ["IBM Plex Sans", "Z003"] {
        let Ok(id) = system.font_id(&font(family).italic()) else {
            assert_eq!(family, "Z003", "only the system font is optional");
            continue;
        };
        assert!(!italic::is_synthetic(id), "{family}");
        let line = layout(&*system, id, "m");
        assert!(!italic::is_synthetic(line.runs[0].font_id), "{family}");
    }
}

#[test]
fn native_latin_italic_and_synthetic_chinese_share_a_line() {
    let system = gpui_platform::current_text_system();
    #[cfg(target_os = "linux")]
    let (latin, chinese) = ("Liberation Sans", "Noto Sans CJK SC");
    #[cfg(target_os = "macos")]
    let (latin, chinese) = (".SystemUIFont", "PingFang SC");
    if cfg!(target_os = "linux")
        && [latin, chinese]
            .iter()
            .any(|f| system.font_id(&font(*f)).is_err())
    {
        return;
    }
    for weight in [FontWeight::NORMAL, FontWeight::BOLD] {
        let primary = Font {
            weight,
            fallbacks: Some(FontFallbacks::from_fonts(vec![chinese.into()])),
            ..font(latin).italic()
        };
        let id = system.font_id(&primary).unwrap();
        let line = layout(&*system, id, "A中☺😄");
        for run in &line.runs {
            for glyph in &run.glyphs {
                assert_eq!(italic::is_synthetic(run.font_id), glyph.index == 1);
            }
        }
        let run = &line.runs[1];
        assert_eq!(run.glyphs[0].index, 1);
        assert_ne!(
            render(&*system, run.font_id, run.glyphs[0].id),
            render(&*system, italic::base(run.font_id), run.glyphs[0].id)
        );
    }
}
