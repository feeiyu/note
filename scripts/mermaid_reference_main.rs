//! Validation-only driver. The upstream renderer is fetched separately by
//! compare_mermaid_reference.py, never included in the application's sources.
use gpui::{Hsla, rgb};
use resvg::{tiny_skia, usvg};
use std::{path::Path, sync::Arc};
use zed_mermaid_reference::{AccentColor, MermaidTheme};

fn reference_theme() -> MermaidTheme {
    let c = |v| Hsla::from(rgb(v));
    let accents = [0x74ade8, 0xbe5046, 0xbf956a, 0xb477cf, 0x6eb4bf, 0xd07277, 0xdec184, 0xa1c181].map(c);
    MermaidTheme {
        dark_mode: true, font_family: "IBM Plex Sans, sans-serif".into(),
        background: c(0x282c33), primary_color: c(0x2f343e), primary_text_color: c(0xdce0e5),
        primary_border_color: c(0x464b57), secondary_color: c(0x2e343e), tertiary_color: c(0x363c46),
        line_color: c(0x464b57), text_color: c(0xdce0e5), edge_label_background: c(0x282c33),
        cluster_background: c(0x2f343e), cluster_border: c(0x363c46),
        note_background: c(0x2f343e), note_border: c(0x363c46),
        actor_background: c(0x2e343e), actor_border: c(0x464b57),
        activation_background: c(0x363c46), activation_border: c(0x464b57),
        git_branch_colors: accents,
        git_branch_label_colors: accents.map(zed_mermaid_reference::text_color_for_background),
        er_attr_bg_odd: c(0x2f343e), er_attr_bg_even: c(0x2e343e),
        error_color: c(0xd07277), warning_color: c(0xdec184),
        accent_colors: accents.into_iter().map(|color| AccentColor { foreground: color, background: color }).collect(),
    }
}

fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let fixtures: serde_json::Value = serde_json::from_slice(&std::fs::read(&args[1])?)?;
    let output = Path::new(&args[2]);
    let mut fonts = usvg::fontdb::Database::new();
    fonts.load_system_fonts();
    for font in ["IBMPlexSans-Regular.ttf", "IBMPlexSans-Italic.ttf", "IBMPlexSans-SemiBold.ttf", "IBMPlexSans-SemiBoldItalic.ttf"] {
        fonts.load_font_file(Path::new(&args[3]).join(font))?;
    }
    fonts.set_sans_serif_family("IBM Plex Sans");
    let options = usvg::Options {
        fontdb: Arc::new(fonts),
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None), resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let palette = ::mermaid::Palette {
        dark: true, background: 0x282c33, surface: 0x2f343e, secondary: 0x2e343e,
        hover: 0x363c46, text: 0xdce0e5, border: 0x464b57, border_variant: 0x363c46,
        accents: [0x74ade8, 0xbe5046, 0xbf956a, 0xb477cf, 0x6eb4bf, 0xd07277, 0xdec184, 0xa1c181],
    };
    for fixture in fixtures.as_array().unwrap() {
        let name = fixture["name"].as_str().unwrap();
        let source = fixture["source"].as_str().unwrap();
        for (implementation, svg) in [
            ("zed", zed_mermaid_reference::render_to_svg(source, &reference_theme())?),
            ("note", ::mermaid::render_svg(source, palette).map_err(anyhow::Error::msg)?),
        ] {
            std::fs::write(output.join(format!("{name}-{implementation}.svg")), &svg)?;
            let tree = usvg::Tree::from_str(&svg, &options)?;
            let mut pixmap = tiny_skia::Pixmap::new(
                (tree.size().width() * 2.).ceil() as u32,
                (tree.size().height() * 2.).ceil() as u32,
            ).unwrap();
            pixmap.fill(tiny_skia::Color::from_rgba8(0x28, 0x2c, 0x33, 255));
            resvg::render(&tree, tiny_skia::Transform::from_scale(2., 2.), &mut pixmap.as_mut());
            pixmap.save_png(output.join(format!("{name}-{implementation}.png")))?;
        }
    }
    Ok(())
}
