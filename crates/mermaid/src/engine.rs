//! The host supplies presentation and resource limits. Only Merman interprets
//! the source, including front matter, directives and diagram selection.
use crate::{MAX_SOURCE_BYTES, Palette, measurement, svg_options};
use i18n::Message;
use merman::{
    MermaidEngine, OperationControl, RenderRequest, Renderer, SourcePresentationConfig,
    SvgEnvironment, SvgRequest,
    svg::{RenderResourcePolicy, ResourceLimitId, SvgPipeline, SvgRenderOptions},
    theme::{Appearance, ThemeCompiler, ThemeSelection},
};
use serde_json::json;
use std::sync::Arc;

const MAX_SVG_BYTES: usize = 2 * 1024 * 1024;

fn theme(p: Palette, family: &str) -> Result<ThemeSelection, String> {
    let appearance = if p.dark {
        Appearance::Dark
    } else {
        Appearance::Light
    };
    let color = |rgb: u32| format!("#{rgb:06x}");
    let accents = p.accents.map(color);
    let document = json!({
        "schema_version": 2,
        "seed": {
            "canvas": color(p.background), "surface": color(p.surface),
            "ink": color(p.text), "accent": accents[0],
            "warn": color(p.warning), "danger": color(p.danger),
        },
        "roles": {
            "surface.node": color(p.surface), "surface.container": color(p.container),
            "stroke.border": color(p.border), "text.primary": color(p.text),
        },
        "typography": {
            "sans": [family, "sans-serif"], "code_family": "sans",
            "base_size_px": 16, "title_weight": 700,
        },
        "form": { "edge_label_bg": "canvas" },
        "appearances": {
            (appearance.as_str()): {
                "data": { "ink": accents, "fill": accents, "fill_ink": "auto" },
            },
        },
        // Match Zed's node color treatment. Other diagrams retain semantic
        // colors (e.g. people vs. systems in C4), not insertion-order colors.
        "overrides": [{
            "families": ["flowchart", "state", "mindmap", "block", "architecture", "kanban"],
            "node_ordinal_palette": true,
        }],
    });
    let document = serde_json::from_value(document).map_err(|e| e.to_string())?;
    ThemeCompiler::new()
        .with_auto_fix_contrast(true)
        .compile(&document, Some(appearance))
        .map(ThemeSelection::compiled)
        .map_err(|e| e.to_string())
}

fn config(family: &str) -> SourcePresentationConfig {
    SourcePresentationConfig::from_value(json!({
        "look": "classic",
        "securityLevel": "strict",
        // Merman adds these locks to the built-in secure keys.
        "secure": ["themeVariables", "fontSize", "fontFamily", "themeCSS"],
        "fontFamily": family,
        "htmlLabels": true,
        "flowchart": { "htmlLabels": true, "padding": 16, "wrappingWidth": 200, "minNodeWidth": 0 },
        "state": { "wrappingWidth": 200, "minNodeWidth": 0 },
    }))
}

fn limits() -> Result<RenderResourcePolicy, String> {
    use ResourceLimitId as Limit;
    let mut policy = RenderResourcePolicy::default();
    for (limit, value) in [
        (Limit::MaxSourceBytes, MAX_SOURCE_BYTES),
        (Limit::MaxModelItems, 512),
        (Limit::MaxModelTextBytes, MAX_SOURCE_BYTES * 2),
        (Limit::MaxModelNestingDepth, 32),
        (Limit::MaxSvgBytes, MAX_SVG_BYTES),
        (Limit::MaxSvgElements, 20_000),
        (Limit::MaxLayoutWorkUnits, 1_000_000),
    ] {
        policy = policy.with_limit(limit, value).map_err(|e| e.to_string())?;
    }
    Ok(policy)
}

pub fn render_svg(source: &str, palette: Palette) -> Result<String, Message> {
    render_svg_with_font(source, palette, None)
}

pub fn render_svg_with_font(
    source: &str,
    palette: Palette,
    family: Option<&str>,
) -> Result<String, Message> {
    render_controlled(
        source,
        palette,
        svg_options(family),
        OperationControl::new(),
    )
}

pub(super) fn render_controlled(
    source: &str,
    palette: Palette,
    options: Arc<resvg::usvg::Options<'static>>,
    control: OperationControl,
) -> Result<String, Message> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(Message::new("media.diagram_limit"));
    }
    if options.fontdb.is_empty() {
        return Err(Message::new("media.no_system_fonts"));
    }
    // Theme v2 limits individual family names to 64 characters. The generic
    // family still resolves to the requested face in the SVG database.
    let family = if options.font_family.chars().count() <= 64 {
        options.font_family.as_str()
    } else {
        "system-ui"
    };
    let (measurement, failure) = measurement::policy(control.clone(), options.clone())?;
    let request = SvgRequest {
        environment: SvgEnvironment::deterministic()
            .with_resource_policy(limits()?)
            .with_text_measurement_policy(measurement),
        options: SvgRenderOptions {
            diagram_id: Some("note-mermaid".into()),
            ..Default::default()
        },
        pipeline: Some(SvgPipeline::resvg_safe()),
        ..Default::default()
    }
    .with_native_theme(theme(palette, family)?);
    let result = Renderer::new()
        .with_presentation_engine(MermaidEngine::new().with_site_config(config(family)))
        .render_svg_data(RenderRequest::svg(source, control, request));
    if let Some(error) = failure.get() {
        return Err(error.clone());
    }
    let svg = result
        .map_err(|e| e.to_string())?
        .ok_or_else(|| Message::new("media.empty_diagram"))?;
    if svg.len() > MAX_SVG_BYTES {
        return Err(Message::new("media.svg_limit"));
    }
    Ok(svg)
}
