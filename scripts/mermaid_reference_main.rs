//! Validation-only driver. The upstream renderer is fetched separately by
//! compare_mermaid_reference.py, never included in the application's sources.
use gpui::{AssetSource, Hsla, SharedString, SvgRenderer, rgb};
use resvg::{tiny_skia, usvg};
use std::{borrow::Cow, path::Path, sync::Arc};
use zed_mermaid_reference::MermaidTheme;

struct Fonts;

impl AssetSource for Fonts {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok((path == "fonts/ibm-plex-sans/IBMPlexSans-Regular.ttf")
            .then(|| Cow::Borrowed(mermaid::BUNDLED_FONTS[0])))
    }

    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

fn reference_theme() -> MermaidTheme {
    let c = |v| Hsla::from(rgb(v));
    let accents = [0x74ade8, 0xbe5046, 0xbf956a, 0xb477cf, 0x6eb4bf, 0xd07277, 0xdec184, 0xa1c181].map(c);
    MermaidTheme {
        dark_mode: true, font_family: "IBM Plex Sans".into(),
        background: c(0x282c33), surface: c(0x2f343e), text: c(0xdce0e5),
        border: c(0x464b57), container: c(0x2e343e),
        error: c(0xd07277), warning: c(0xdec184), accents,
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
        dark: true, background: 0x282c33, surface: 0x2f343e, container: 0x2e343e,
        warning: 0xdec184, danger: 0xd07277, text: 0xdce0e5, border: 0x464b57,
        accents: [0x74ade8, 0xbe5046, 0xbf956a, 0xb477cf, 0x6eb4bf, 0xd07277, 0xdec184, 0xa1c181],
    };
    let renderer = SvgRenderer::new(Arc::new(Fonts));
    for fixture in fixtures.as_array().unwrap() {
        let name = fixture["name"].as_str().unwrap();
        let source = fixture["source"].as_str().unwrap();
        for (implementation, svg) in [
            ("zed", zed_mermaid_reference::render_to_svg(source, &reference_theme(), &renderer)?),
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
