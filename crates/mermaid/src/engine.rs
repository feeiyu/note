//! Merman adapter for the six supported diagram families. The renderer version,
//! layout/text options and palette roles are pinned to the Zed 1.23.3 reference.
//! Styling is implemented here independently as SVG attribute refinements.
use crate::{MAX_SOURCE_BYTES, Palette};
use merman::svg::{
    CssOverridePostprocessor, HeadlessRenderer, RenderResourcePolicy, ResourceLimitId, SvgPipeline,
};
use quick_xml::{
    Reader, Writer, XmlVersion,
    events::{BytesStart, Event},
};
use serde_json::{Value, json};

pub const FONT_FAMILY: &str = "IBM Plex Sans, sans-serif";

fn config(p: Palette) -> merman::MermaidConfig {
    let color = |rgb| Value::String(format!("#{rgb:06x}"));
    let mut vars = serde_json::Map::new();
    for (names, rgb) in [
        ("background edgeLabelBackground", p.background),
        (
            "primaryColor mainBkg clusterBkg noteBkgColor attributeBackgroundColorOdd",
            p.surface,
        ),
        (
            "secondaryColor actorBkg attributeBackgroundColorEven",
            p.secondary,
        ),
        ("tertiaryColor activationBkgColor", p.hover),
        (
            "primaryBorderColor nodeBorder lineColor actorBorder activationBorderColor pieStrokeColor pieOuterStrokeColor",
            p.border,
        ),
        ("clusterBorder noteBorderColor", p.border_variant),
        (
            "primaryTextColor secondaryTextColor tertiaryTextColor textColor nodeTextColor titleColor noteTextColor actorTextColor labelTextColor loopTextColor signalColor signalTextColor classText labelColor pieTitleTextColor pieSectionTextColor pieLegendTextColor",
            p.text,
        ),
    ] {
        for name in names.split_whitespace() {
            vars.insert(name.into(), color(rgb));
        }
    }
    vars.insert("fontFamily".into(), FONT_FAMILY.into());
    for (i, rgb) in p.accents.iter().enumerate() {
        vars.insert(format!("cScale{i}"), color(*rgb));
        vars.insert(format!("cScaleLabel{i}"), color(p.text));
        vars.insert(format!("pie{}", i + 1), color(*rgb));
    }
    merman::MermaidConfig::from_value(json!({
        "theme": "base", "darkMode": p.dark, "fontFamily": FONT_FAMILY,
        "securityLevel": "strict", "htmlLabels": true,
        "flowchart": { "htmlLabels": true, "padding": 16 },
        "themeVariables": vars,
    }))
}

pub fn render_svg(source: &str, palette: Palette) -> Result<String, i18n::Message> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(i18n::Message::new("media.diagram_limit"));
    }
    let kind = source
        .lines()
        .map(str::trim)
        .find(|s| !s.is_empty() && !s.starts_with("%%"))
        .and_then(|s| s.split_whitespace().next())
        .unwrap_or("");
    if !matches!(
        kind,
        "flowchart"
            | "graph"
            | "sequenceDiagram"
            | "classDiagram"
            | "stateDiagram"
            | "stateDiagram-v2"
            | "erDiagram"
            | "pie"
    ) {
        return Err(i18n::Message::new("media.diagram_type"));
    }
    let mut policy = RenderResourcePolicy::default();
    for (limit, value) in [
        (ResourceLimitId::MaxSourceBytes, MAX_SOURCE_BYTES),
        (ResourceLimitId::MaxModelItems, 512),
        (ResourceLimitId::MaxModelTextBytes, MAX_SOURCE_BYTES * 2),
        (ResourceLimitId::MaxModelNestingDepth, 32),
        (ResourceLimitId::MaxSvgBytes, 2 * 1024 * 1024),
        (ResourceLimitId::MaxSvgElements, 20_000),
        (ResourceLimitId::MaxLayoutWorkUnits, 1_000_000),
    ] {
        policy = policy.with_limit(limit, value).map_err(|e| e.to_string())?;
    }
    let renderer = HeadlessRenderer::new()
        .with_site_config(config(palette))
        .with_vendored_text_measurer()
        .with_resource_policy(policy)
        .with_diagram_id("note-mermaid");
    let pipeline = SvgPipeline::resvg_safe()
        .with_postprocessor(CssOverridePostprocessor::strip_existing_important());
    let svg = renderer
        .render_svg_with_pipeline_sync(source, &pipeline)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| i18n::Message::new("media.empty_diagram"))?;
    let svg = style_svg(&svg, palette, kind)?;
    if svg.len() > 2 * 1024 * 1024 {
        return Err(i18n::Message::new("media.svg_limit"));
    }
    Ok(svg)
}

fn attr(element: &BytesStart<'_>, name: &str) -> Result<String, String> {
    element
        .try_get_attribute(name)
        .map_err(|e| e.to_string())?
        .map(|attr| {
            attr.normalized_value(XmlVersion::Implicit1_0)
                .map(|v| v.into_owned())
                .map_err(|e| e.to_string())
        })
        .transpose()
        .map(Option::unwrap_or_default)
}

fn mixed(foreground: u32, background: u32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |rgb, shift| {
        let a = (foreground >> shift) & 255;
        let b = (background >> shift) & 255;
        rgb | ((((a as f32 / 255.0 * 0.15 + b as f32 / 255.0 * 0.85) * 255.0).round() as u32)
            << shift)
    })
}

#[derive(Clone, Default)]
struct Scope {
    accent: Option<usize>,
    edge: bool,
    row_fill: Option<u32>,
    edge_label: bool,
    er_marker: bool,
    state_cluster: bool,
}

fn style_svg(svg: &str, p: Palette, kind: &str) -> Result<String, String> {
    let mut reader = Reader::from_str(svg);
    let mut writer = Writer::new(Vec::with_capacity(svg.len()));
    let mut stack = vec![Scope::default()];
    let (mut node_index, mut top_actor, mut bottom_actor, mut pie_index) = (0, 0, 0, 0);
    let colored_nodes = matches!(
        kind,
        "flowchart" | "graph" | "classDiagram" | "stateDiagram" | "stateDiagram-v2"
    );
    loop {
        let event = reader.read_event().map_err(|e| e.to_string())?;
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Eof => break,
            Event::Start(element) | Event::Empty(element) => {
                let tag = String::from_utf8_lossy(element.name().as_ref()).into_owned();
                let classes = attr(&element, "class")?;
                let has = |name: &str| classes.split_whitespace().any(|c| c == name);
                let mut scope = stack.last().cloned().unwrap_or_default();
                if tag == "g"
                    && colored_nodes
                    && (has("node") || has("stateGroup"))
                    && attr(&element, "data-merman-foreignobject")? != "fallback"
                {
                    scope.accent = Some(node_index % 8);
                    node_index += 1;
                }
                scope.edge |= has("edgePaths");
                scope.edge_label |= has("edgeLabel");
                scope.er_marker |= tag == "marker" && has("er");
                scope.state_cluster |=
                    has("statediagram-cluster") || has("statediagram-cluster-alt");
                if has("row-rect-odd") {
                    scope.row_fill = Some(p.surface);
                }
                if has("row-rect-even") {
                    scope.row_fill = Some(p.secondary);
                }
                let mut accent = scope.accent;
                if tag == "rect" && (has("actor-top") || has("actor-bottom")) {
                    let counter = if has("actor-top") {
                        &mut top_actor
                    } else {
                        &mut bottom_actor
                    };
                    accent = Some(*counter % 8);
                    *counter += 1;
                }
                let mut style = attr(&element, "style")?;
                if !style.is_empty() {
                    style.push(';');
                }
                let mut rule = |property: &str, color: u32| {
                    use std::fmt::Write;
                    write!(style, "{property}:#{color:06x};").unwrap();
                };
                if matches!(
                    tag.as_str(),
                    "rect" | "path" | "circle" | "polygon" | "ellipse"
                ) {
                    if tag == "rect" && scope.state_cluster {
                        rule("fill", p.surface);
                        rule("stroke", p.border);
                    }
                    if let Some(index) = accent {
                        rule("fill", mixed(p.accents[index], p.background));
                        rule("stroke", p.accents[index]);
                    }
                    if let Some(fill) = scope.row_fill {
                        rule("fill", fill);
                    }
                    if has("pieCircle") {
                        rule("fill", p.accents[pie_index % 8]);
                        pie_index += 1;
                    }
                    if tag == "rect" && scope.edge_label {
                        rule("fill", p.background);
                    }
                }
                if tag == "svg" {
                    rule("background-color", p.background);
                }
                if has("actor-line") || has("transition") || has("relationshipLine") {
                    rule("stroke", p.border);
                }
                if has("loopLine") {
                    rule("stroke", p.border);
                    rule("fill", p.border);
                }
                if has("labelBox") || has("activation0") || has("activation1") || has("activation2")
                {
                    rule("fill", p.secondary);
                    rule("stroke", p.border);
                }
                if tag == "path" && scope.er_marker {
                    rule("stroke", p.border);
                    rule("fill", p.border);
                }
                if matches!(tag.as_str(), "text" | "tspan") {
                    rule("fill", p.text);
                    style.push_str("font-family:IBM Plex Sans, sans-serif;");
                    if has("merman-foreignobject-fallback-text") {
                        style.push_str("font-size:16px;");
                    }
                }
                if tag == "path" && scope.edge {
                    style.push_str("fill:none;");
                }
                if tag == "rect" && scope.edge_label {
                    style.push_str("opacity:1;");
                }
                if has("edge-thickness-normal") || has("relation") {
                    style.push_str("stroke-width:1px;");
                }
                let mut output = BytesStart::new(tag);
                for attribute in element.attributes() {
                    let attribute = attribute.map_err(|e| e.to_string())?;
                    if attribute.key.as_ref() != b"style" {
                        output.push_attribute(attribute);
                    }
                }
                if !style.is_empty() {
                    output.push_attribute(("style", style.as_str()));
                }
                writer
                    .write_event(if empty {
                        Event::Empty(output)
                    } else {
                        Event::Start(output)
                    })
                    .map_err(|e| e.to_string())?;
                if !empty {
                    stack.push(scope);
                }
            }
            Event::End(end) => {
                stack.pop();
                writer
                    .write_event(Event::End(end))
                    .map_err(|e| e.to_string())?;
            }
            other => writer.write_event(other).map_err(|e| e.to_string())?,
        }
    }
    String::from_utf8(writer.into_inner()).map_err(|e| e.to_string())
}
