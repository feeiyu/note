//! Offline, bounded Mermaid rendering. No GPUI, browser, JavaScript or network.
mod engine;
mod measurement;
pub use engine::{render_svg, render_svg_with_font};
use language::FenceMarker;
pub use merman::OperationControl;
use resvg::usvg::fontdb::{Database, Family, Query};
use resvg::{tiny_skia, usvg};
use std::{
    collections::VecDeque,
    ops::Range,
    sync::{Arc, LazyLock, Mutex},
};
use text::Snapshot;

pub const MAX_SOURCE_BYTES: usize = 16 * 1024;
const MAX_RASTER_SIDE: f32 = 1600.;

#[derive(Clone)]
pub struct Diagram {
    pub lines: Range<usize>,
    pub bytes: Range<usize>,
    pub content_start: usize,
    pub source: Arc<str>,
}

impl Diagram {
    /// Only accept proven, closed top-level fences. Never scan the document.
    pub fn from_lines(snapshot: &Snapshot, lines: Range<usize>) -> Option<Self> {
        let bytes = Self::preview_range(snapshot, lines.clone())?;
        let rope = &snapshot.rope;
        let content_start = rope.line_to_byte(lines.start + 1);
        let source = rope
            .byte_slice(content_start..rope.line_to_byte(lines.end - 1))
            .to_string();
        Some(Self {
            lines,
            bytes,
            content_start,
            source: source.into(),
        })
    }

    /// Check whether a closed fence will be treated as a preview without
    /// copying its body when the caller only needs its editability.
    pub fn is_preview(snapshot: &Snapshot, lines: Range<usize>) -> bool {
        Self::preview_range(snapshot, lines).is_some()
    }

    fn preview_range(snapshot: &Snapshot, lines: Range<usize>) -> Option<Range<usize>> {
        let rope = &snapshot.rope;
        if lines.len() < 3 || lines.end > rope.len_lines() {
            return None;
        }
        let start = rope.line_to_byte(lines.start);
        let end = rope.line_to_byte(lines.end);
        // Formatting and blank lines do not measure graph complexity. Bound
        // extraction by bytes before copying; the renderer bounds model/layout.
        if end - start > MAX_SOURCE_BYTES {
            return None;
        }
        let open = rope.line(lines.start).to_string();
        let close = rope.line(lines.end - 1).to_string();
        let opening = FenceMarker::parse(open.trim_end_matches(['\r', '\n']))?;
        let closing = FenceMarker::parse(close.trim_end_matches(['\r', '\n']))?;
        if opening.start > 3
            || !open[..opening.start].bytes().all(|b| b == b' ')
            || open[opening.info.clone()].trim() != "mermaid"
            || closing.character != opening.character
            || closing.end - closing.start < opening.end - opening.start
            || !close[closing.info.clone()].trim().is_empty()
            || closing.start > 3
            || !close[..closing.start].bytes().all(|b| b == b' ')
        {
            return None;
        }
        Some(start..end)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Palette {
    pub dark: bool,
    pub background: u32,
    pub surface: u32,
    pub container: u32,
    pub warning: u32,
    pub danger: u32,
    pub text: u32,
    pub border: u32,
    pub accents: [u32; 8],
}

pub struct Raster {
    pub width: u32,
    pub height: u32,
    pub logical_width: f32,
    pub logical_height: f32,
    /// Unpremultiplied BGRA, as required by GPUI's RenderImage.
    pub pixels: Vec<u8>,
    pub vector: Arc<Vector>,
}

/// Parsed SVG with resource loading already disabled. Re-rasterization does
/// not repeat Mermaid parsing/layout or SVG parsing.
pub struct Vector {
    tree: usvg::Tree,
}

/// Keep the diagram and PDF engines' system font preferences in sync.
pub const SANS_FAMILIES: &[&str] = &[
    #[cfg(target_os = "windows")]
    "Segoe UI",
    #[cfg(target_os = "macos")]
    "Helvetica Neue",
    "Noto Sans",
    "DejaVu Sans",
    "Liberation Sans",
    "Arial",
    "Noto Sans CJK SC",
    "PingFang SC",
    "Microsoft YaHei",
];

static SVG_FONTS: LazyLock<Arc<Database>> = LazyLock::new(|| {
    let mut fonts = Database::new();
    fonts.load_system_fonts();
    // fontdb's generic families can point to fonts that aren't installed.
    // usvg also tries the generic serif face for an unknown explicit family.
    let installed = |family| {
        fonts.query(&Query {
            families: &[family],
            ..Default::default()
        })
    };
    let face = SANS_FAMILIES
        .iter()
        .find_map(|name| installed(Family::Name(name)))
        .or_else(|| installed(Family::SansSerif))
        .and_then(|id| fonts.face(id))
        .or_else(|| fonts.faces().next());
    if let Some((name, _)) = face.and_then(|face| face.families.first()) {
        let name = name.clone();
        if installed(Family::Serif).is_none() {
            fonts.set_serif_family(name.clone());
        }
        fonts.set_sans_serif_family(name);
    }
    Arc::new(fonts)
});

/// Shared by label measurement, diagram rendering and local SVG previews.
pub fn svg_options(preferred: Option<&str>) -> Arc<usvg::Options<'static>> {
    // Generic family mappings live on the database. Share immutable options
    // across jobs for both active uses (Mermaid and SVG), not a copy per label.
    static OPTIONS: Mutex<VecDeque<Arc<usvg::Options<'static>>>> = Mutex::new(VecDeque::new());
    let mut fontdb = SVG_FONTS.clone();
    let default = fontdb.family_name(&Family::SansSerif);
    let family = preferred
        .filter(|name| {
            fontdb
                .query(&Query {
                    families: &[Family::Name(name)],
                    ..Default::default()
                })
                .is_some()
        })
        .unwrap_or(default);
    let mut cache = OPTIONS.lock().unwrap();
    if let Some(options) = cache.iter().find(|o| o.font_family == family) {
        return options.clone();
    }
    let font_family = family.to_owned();
    if family != default {
        Arc::make_mut(&mut fontdb).set_sans_serif_family(font_family.clone());
    }
    let options = Arc::new(usvg::Options {
        fontdb,
        font_family,
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    });
    if cache.len() == 2 {
        cache.pop_front();
    }
    cache.push_back(options.clone());
    options
}

/// Must be called off the UI thread. Bounded input/graph/raster sizes limit
/// resource use, but this in-process renderer does not provide a hard timeout.
pub fn render(source: &str, palette: Palette) -> Result<Raster, i18n::Message> {
    render_with_control(source, palette, None, OperationControl::new())
}

pub fn render_with_control(
    source: &str,
    palette: Palette,
    family: Option<&str>,
    control: OperationControl,
) -> Result<Raster, i18n::Message> {
    let options = svg_options(family);
    let svg = engine::render_controlled(source, palette, options.clone(), control.clone())?;
    let tree = usvg::Tree::from_str(&svg, &options).map_err(|e| e.to_string())?;
    control.checkpoint().map_err(|e| e.to_string())?;
    rasterize(Arc::new(Vector { tree }), 2., MAX_RASTER_SIDE)
}

/// Expanded previews have a separate, bounded higher-resolution raster.
pub fn render_detail(vector: Arc<Vector>, scale: f32) -> Result<Raster, i18n::Message> {
    rasterize(vector, scale, 3200.)
}

fn rasterize(vector: Arc<Vector>, scale: f32, max_side: f32) -> Result<Raster, i18n::Message> {
    if !scale.is_finite() || scale <= 0. {
        return Err(i18n::Message::new("media.invalid_scale"));
    }
    let width = vector.tree.size().width();
    let height = vector.tree.size().height();
    let scale = scale.min(max_side / width).min(max_side / height);
    let w = (width * scale).ceil().clamp(1., max_side) as u32;
    let h = (height * scale).ceil().clamp(1., max_side) as u32;
    let mut pixmap =
        tiny_skia::Pixmap::new(w, h).ok_or_else(|| i18n::Message::new("media.allocation"))?;
    // Map the entire viewBox onto the rounded pixel grid. A transparent last
    // column or row would bleed into the canvas during texture filtering.
    // The viewer still draws the bitmap at the original logical aspect ratio.
    resvg::render(
        &vector.tree,
        tiny_skia::Transform::from_scale(w as f32 / width, h as f32 / height),
        &mut pixmap.as_mut(),
    );
    let mut pixels = pixmap.take();
    for p in pixels.as_chunks_mut::<4>().0 {
        let alpha = u32::from(p[3]);
        for channel in &mut p[..3] {
            *channel = (u32::from(*channel) * 255 + alpha / 2)
                .checked_div(alpha)
                .unwrap_or(0)
                .min(255) as u8;
        }
        p.swap(0, 2);
    }
    Ok(Raster {
        width: w,
        height: h,
        logical_width: width,
        logical_height: height,
        pixels,
        vector,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use text::Rope;

    const PALETTE: Palette = Palette {
        dark: true,
        background: 0x282c33,
        surface: 0x2f343e,
        container: 0x2e343e,
        warning: 0xdec184,
        danger: 0xd07277,
        text: 0xdce0e5,
        border: 0x464b57,
        accents: [
            0x74ade8, 0xbe5046, 0xbf956a, 0xb477cf, 0x6eb4bf, 0xd07277, 0xdec184, 0xa1c181,
        ],
    };

    #[test]
    fn closed_fences_unicode_crlf_and_limits() {
        for marker in ["```", "~~~"] {
            let snapshot = Snapshot {
                rope: Rope::from_str(&format!(
                    "{marker}mermaid\r\nflowchart LR\r\nA[中文] --> B\r\n{marker}"
                )),
                revision: 0,
            };
            let diagram = Diagram::from_lines(&snapshot, 0..4).unwrap();
            assert!(diagram.source.contains("中文"));
            assert_eq!(diagram.bytes.end, snapshot.rope.len_bytes());
        }
        for text in [
            "```rust\nx\n```\n",
            "```mermaid\nx\n~~~\n",
            "> ```mermaid\n> x\n> ```\n",
        ] {
            let snapshot = Snapshot {
                rope: Rope::from_str(text),
                revision: 0,
            };
            assert!(Diagram::from_lines(&snapshot, 0..3).is_none());
        }
        assert!(render(&"x".repeat(MAX_SOURCE_BYTES + 1), PALETTE).is_err());
        if let Ok(svg) = render_svg("flowchart TD\nA[<img src='file:///secret'>]", PALETTE) {
            assert!(!svg.contains("<image"));
        }
        assert!(render("unsupported\nA-->B", PALETTE).is_err());
        assert!(render("flowchart TD\nA[", PALETTE).is_err());
    }

    #[test]
    fn diagram_labels_and_svg_defaults_use_the_same_installed_face() {
        let options = svg_options(None);
        let resolve = |family| {
            options.fontdb.query(&Query {
                families: &[family],
                ..Default::default()
            })
        };
        let face = resolve(Family::Name(&options.font_family)).expect("system text font");
        assert_eq!(resolve(Family::SansSerif), Some(face));
        assert!(!matches!(
            options.fontdb.face(face).unwrap().source,
            usvg::fontdb::Source::Binary(_)
        ));
        let svg = render_svg("flowchart LR\nA[Start] --> B[Finish]", PALETTE).unwrap();
        assert!(svg.contains(&options.font_family));
    }

    #[test]
    fn font_override_changes_diagram_and_generic_svg_without_changing_defaults() {
        let default = svg_options(None);
        assert_eq!(
            svg_options(Some("Note nonexistent font")).font_family,
            default.font_family
        );
        let Some(other) = ["DejaVu Sans Mono", "Consolas", "Menlo", "Liberation Mono"]
            .into_iter()
            .find(|name| svg_options(Some(name)).font_family != default.font_family)
        else {
            // A minimal installation can have only one family.
            return;
        };
        let options = svg_options(Some(other));
        assert_eq!(options.font_family, other);
        assert_eq!(options.fontdb.family_name(&Family::SansSerif), other);
        let svg =
            render_svg_with_font("flowchart LR\nA[Wide text] --> B", PALETTE, Some(other)).unwrap();
        assert!(svg.contains(other));
        assert_eq!(svg_options(None).font_family, default.font_family);
    }

    #[test]
    fn diagram_directives_cannot_replace_the_host_theme() {
        let source = r##"%%{init: {"themeVariables":{"primaryColor":"#12ab34"},"themeCSS":".node rect { fill: #12ab34; }"}}%%
flowchart LR
  A["<b>Open</b>"] --> B[Save]"##;
        let svg = render_svg(source, PALETTE).unwrap();
        assert!(!svg.contains("#12ab34"));
        assert!(!svg.contains("<foreignObject"));
    }

    #[test]
    fn multiline_class_diagram_extracts_and_renders() {
        let source = include_str!("../tests/fixtures/lsp_store.mmd");
        assert_eq!(source.lines().count(), 194);
        let snapshot = Snapshot {
            rope: Rope::from_str(&format!("```mermaid\n{source}```\n")),
            revision: 0,
        };
        let diagram = Diagram::from_lines(&snapshot, 0..source.lines().count() + 2).expect(
            "a small closed diagram must not be rejected for formatting it across many lines",
        );
        assert_eq!(&*diagram.source, source);
        let raster = render(&diagram.source, PALETTE).expect("render the LSP class diagram");
        assert!(raster.width > 0 && raster.width <= 1600);
        assert!(raster.height > 0 && raster.height <= 1600);
        assert!(raster.pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0));
    }

    #[test]
    fn byte_limits_still_apply_to_many_short_lines_and_multibyte_input() {
        for source in [
            "\n".repeat(MAX_SOURCE_BYTES),
            "中".repeat(MAX_SOURCE_BYTES / 3),
        ] {
            let text = format!("```mermaid\n{source}\n```\n");
            let snapshot = Snapshot {
                rope: Rope::from_str(&text),
                revision: 0,
            };
            assert!(Diagram::from_lines(&snapshot, 0..snapshot.rope.len_lines() - 1).is_none());
        }
        let error = render_svg(
            &format!("flowchart LR\n{}", "\n".repeat(MAX_SOURCE_BYTES)),
            PALETTE,
        )
        .expect_err("byte limit is checked before parsing");
        assert!(error.to_string().contains("16 KiB"));
    }

    #[test]
    fn supported_diagrams_render_bounded_pixels() {
        for source in [
            "flowchart LR\nA[开始] --> B[Finish]",
            "flowchart LR\nSDK[SDK] -->|同节点| W0[Worker0 绑定]\nSDK -->|同节点| W1[Worker1 非绑定]\nSDK -->|跨节点| W2[Worker2 远端]\nW0 ---|shm fd-passing| SDK\nW1 ---|shm fd-passing 待激活| SDK\nW2 ---|brpc RPC payload| SDK",
            "sequenceDiagram\nAlice->>Bob: Hello\nBob-->>Alice: Hi",
            "classDiagram\nAnimal <|-- Duck\nAnimal: +int age",
            "stateDiagram-v2\n[*] --> Active\nActive --> [*]",
            "erDiagram\nCUSTOMER ||--o{ ORDER : places",
            "pie\n\"Dogs\" : 10\n\"Cats\" : 5",
        ] {
            let raster = render(source, PALETTE).unwrap_or_else(|e| panic!("{source}: {e}"));
            assert!(raster.width > 0 && raster.width <= 1600);
            assert!(raster.height > 0 && raster.height <= 1600);
            assert_eq!(
                raster.pixels.len(),
                raster.width as usize * raster.height as usize * 4
            );
            assert!(raster.pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0));
        }
    }

    #[test]
    fn oversized_graph_is_rejected_before_layout_and_palettes_change_pixels() {
        let source = format!(
            "flowchart LR\n{}",
            (0..513).map(|n| format!("N{n};")).collect::<String>()
        );
        assert!(
            render(&source, PALETTE)
                .err()
                .unwrap()
                .to_string()
                .contains("512")
        );
        let dark = render("flowchart LR\nA --> B", PALETTE).unwrap();
        let light = render(
            "flowchart LR\nA --> B",
            Palette {
                dark: false,
                background: 0xedf0f5,
                surface: 0xffffff,
                text: 0x303642,
                border: 0xd3d9e2,
                accents: [0x245da8; 8],
                ..PALETTE
            },
        )
        .unwrap();
        assert_eq!((dark.width, dark.height), (light.width, light.height));
        assert_ne!(dark.pixels, light.pixels);
    }

    #[test]
    fn detail_raster_reuses_vector_and_has_a_hard_pixel_bound() {
        let base = render("flowchart LR\nA[Inspect] --> B[Detail]", PALETTE).unwrap();
        let detail = render_detail(base.vector.clone(), 6.).unwrap();
        assert!(Arc::ptr_eq(&base.vector, &detail.vector));
        assert_eq!(base.logical_width, detail.logical_width);
        assert!(detail.width > base.width);
        let bounded = render_detail(base.vector.clone(), 1000.).unwrap();
        assert!(bounded.width <= 3200 && bounded.height <= 3200);
        assert!(render_detail(base.vector, f32::NAN).is_err());
    }

    #[test]
    fn fractional_canvas_covers_the_last_row_and_column_at_every_zoom() {
        // Mermaid sizes the canvas from measured labels. Model its non-zero
        // viewBox origin and fractional dimensions without depending on fonts.
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100%" viewBox="5 5 120.01 80.01">
            <rect x="5" y="5" width="120.01" height="80.01" fill="#f6f8fa"/>
        </svg>"##;
        let vector = Arc::new(Vector {
            tree: usvg::Tree::from_str(svg, &svg_options(None)).unwrap(),
        });
        for raster in [
            rasterize(vector.clone(), 2., MAX_RASTER_SIDE).unwrap(),
            render_detail(vector, 2.17 * 1.5).unwrap(),
        ] {
            assert!(
                raster
                    .pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|p| *p == [250, 248, 246, 255]),
                "canvas did not cover the full {}x{} raster",
                raster.width,
                raster.height
            );
        }
    }
}
