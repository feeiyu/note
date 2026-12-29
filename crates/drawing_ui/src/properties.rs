//! One set of applicability/selection rules for both controls and edits.
use super::*;

pub(crate) const SMALL_FONT_SIZE: f64 = drawing::StickyNoteFont::DEFAULT_SIZE;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Value<T> {
    #[default]
    Unavailable,
    Mixed,
    Common(T),
}

impl<T> Value<T> {
    pub fn available(&self) -> bool {
        !matches!(self, Self::Unavailable)
    }
}

impl<T: PartialEq> Value<T> {
    fn include(&mut self, value: T) {
        match self {
            Self::Unavailable => *self = Self::Common(value),
            Self::Common(previous) if *previous != value => *self = Self::Mixed,
            _ => {}
        }
    }
}

impl Value<String> {
    fn include_color(&mut self, color: &str) {
        // Repeated canonical colors need neither parsing nor another String.
        if matches!(self, Self::Mixed) || matches!(self, Self::Common(current) if current == color)
        {
            return;
        }
        self.include(normalize_hex(color).unwrap_or_else(|| color.to_owned()));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Property {
    Stroke,
    Fill,
    FillStyle,
    Width,
    StrokeStyle,
    Roughness,
    Roundness,
    Polygon,
    StartHead,
    EndHead,
    Opacity,
    FontSize,
    Align,
    VerticalAlign,
    ArrowType,
}

impl Property {
    pub fn key(self) -> &'static str {
        match self {
            Self::Stroke => "stroke",
            Self::Fill => "fill",
            Self::FillStyle => "fill-style",
            Self::Width => "width",
            Self::StrokeStyle => "stroke-style",
            Self::Roughness => "roughness",
            Self::Roundness => "roundness",
            Self::Polygon => "polygon",
            Self::StartHead => "start-head",
            Self::EndHead => "end-head",
            Self::Opacity => "opacity",
            Self::FontSize => "font-size",
            Self::Align => "align",
            Self::VerticalAlign => "vertical-align",
            Self::ArrowType => "arrow-type",
        }
    }

    pub fn supports(self, kind: &ElementKind) -> bool {
        if self == Self::Polygon {
            return matches!(kind, ElementKind::Line { .. });
        }
        if matches!(kind, ElementKind::Image(_)) {
            return matches!(self, Self::Opacity | Self::Roundness);
        }
        if matches!(
            kind,
            ElementKind::Frame { .. } | ElementKind::MagicFrame { .. }
        ) {
            return self == Self::Opacity;
        }
        if self == Self::VerticalAlign {
            return matches!(kind, ElementKind::Text(t) if t.container_id.is_some());
        }
        self.supports_tool(match kind {
            ElementKind::Rectangle => Tool::Rectangle,
            ElementKind::Embeddable | ElementKind::Iframe => Tool::Embeddable,
            ElementKind::StickyNote { .. } => Tool::StickyNote,
            ElementKind::Ellipse => Tool::Ellipse,
            ElementKind::Diamond => Tool::Diamond,
            ElementKind::Line { .. } => Tool::Line,
            ElementKind::Arrow { .. } => Tool::Arrow,
            ElementKind::FreeDraw(_) => Tool::FreeDraw,
            ElementKind::Text(_) => Tool::Text,
            _ => return false,
        })
    }

    fn supports_element(self, element: &Element, scene: &Scene, sticky_markdown: bool) -> bool {
        if sticky_markdown
            && matches!(self, Self::Align | Self::VerticalAlign)
            && super::sticky_note::owner(element, scene).is_some()
        {
            return false;
        }
        self.supports(&element.kind)
            && (self != Self::FillStyle
                || !drawing::color::is_transparent(&element.style.background_color))
            && (self != Self::Polygon || drawing::linear::can_toggle_polygon(element))
            && (self != Self::VerticalAlign
                || element
                    .container_id()
                    .is_some_and(|id| scene.elements.iter().any(|e| e.id == id && e.is_shape())))
    }

    fn supports_tool(self, tool: Tool) -> bool {
        if self == Self::Roughness {
            return matches!(
                tool,
                Tool::Rectangle
                    | Tool::Embeddable
                    | Tool::Diamond
                    | Tool::Ellipse
                    | Tool::Line
                    | Tool::Arrow
                    | Tool::DrawToShape
                    | Tool::StickyNote
            );
        }
        if tool == Tool::StickyNote {
            return matches!(
                self,
                Self::Stroke | Self::Fill | Self::Roundness | Self::Opacity
            );
        }
        if self == Self::FillStyle {
            return Self::Fill.supports_tool(tool);
        }
        match tool {
            Tool::Select
            | Tool::Lasso
            | Tool::Hand
            | Tool::Frame
            | Tool::StickyNote
            | Tool::Eraser
            | Tool::Laser => false,
            Tool::DrawToShape => matches!(
                self,
                Self::Stroke | Self::Fill | Self::Width | Self::StrokeStyle
            ),
            Tool::Bucket => matches!(self, Self::Fill | Self::Opacity),
            Tool::FreeDraw => matches!(
                self,
                Self::Stroke | Self::Fill | Self::Width | Self::Opacity
            ),
            Tool::Text => matches!(
                self,
                Self::Stroke | Self::Opacity | Self::FontSize | Self::Align
            ),
            Tool::Line => matches!(
                self,
                Self::Stroke
                    | Self::Fill
                    | Self::Width
                    | Self::StrokeStyle
                    | Self::Roundness
                    | Self::Opacity
            ),
            Tool::Arrow => matches!(
                self,
                Self::Stroke
                    | Self::Width
                    | Self::StrokeStyle
                    | Self::StartHead
                    | Self::EndHead
                    | Self::ArrowType
                    | Self::Opacity
            ),
            Tool::Ellipse => matches!(
                self,
                Self::Stroke | Self::Fill | Self::Width | Self::StrokeStyle | Self::Opacity
            ),
            Tool::Rectangle | Tool::Embeddable | Tool::Diamond => matches!(
                self,
                Self::Stroke
                    | Self::Fill
                    | Self::Width
                    | Self::StrokeStyle
                    | Self::Roundness
                    | Self::Opacity
            ),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Change {
    Stroke(String),
    Fill(String),
    FillStyle(drawing::FillStyle),
    Width(f64),
    StrokeStyle(drawing::StrokeStyle),
    Roughness(f64),
    Roundness(bool),
    Polygon(bool),
    StartHead(drawing::Arrowhead),
    EndHead(drawing::Arrowhead),
    Opacity(u8),
    FontSize(f64),
    Align(TextAlign),
    VerticalAlign(drawing::VerticalAlign),
    ArrowType(drawing::ArrowType),
}

impl Change {
    pub fn property(&self) -> Property {
        match self {
            Self::Stroke(_) => Property::Stroke,
            Self::Fill(_) => Property::Fill,
            Self::FillStyle(_) => Property::FillStyle,
            Self::Width(_) => Property::Width,
            Self::StrokeStyle(_) => Property::StrokeStyle,
            Self::Roughness(_) => Property::Roughness,
            Self::Roundness(_) => Property::Roundness,
            Self::Polygon(_) => Property::Polygon,
            Self::StartHead(_) => Property::StartHead,
            Self::EndHead(_) => Property::EndHead,
            Self::Opacity(_) => Property::Opacity,
            Self::FontSize(_) => Property::FontSize,
            Self::Align(_) => Property::Align,
            Self::VerticalAlign(_) => Property::VerticalAlign,
            Self::ArrowType(_) => Property::ArrowType,
        }
    }

    fn valid(&self) -> bool {
        match self {
            Self::Stroke(color) | Self::Fill(color) => {
                color == "transparent" || normalize_hex(color).is_some()
            }
            Self::Width(value) => drawing::STROKE_WIDTH_RANGE.contains(value),
            Self::Roughness(value) => matches!(value, 0. | 1. | 2.),
            Self::Opacity(value) => *value <= 100,
            Self::FontSize(value) => drawing::FONT_SIZE_RANGE.contains(value),
            Self::Align(_)
            | Self::VerticalAlign(_)
            | Self::ArrowType(_)
            | Self::FillStyle(_)
            | Self::StrokeStyle(_)
            | Self::Roundness(_)
            | Self::Polygon(_)
            | Self::StartHead(_)
            | Self::EndHead(_) => true,
        }
    }

    pub(crate) fn apply(&self, element: &mut Element, sticky_label: bool) {
        match self {
            Self::FillStyle(_) => element.attributes.extensions.edited("fillStyle"),
            Self::StrokeStyle(_) => element.attributes.extensions.edited("strokeStyle"),
            Self::Width(_) => element.attributes.extensions.edited("strokeWidth"),
            Self::Roundness(_) => element.attributes.extensions.edited("roundness"),
            Self::StartHead(_) => element.attributes.extensions.edited("startArrowhead"),
            Self::EndHead(_) => element.attributes.extensions.edited("endArrowhead"),
            Self::FontSize(_) => element.attributes.extensions.edited("fontSize"),
            _ => {}
        }
        match self {
            Self::Stroke(value) => {
                element.style.stroke_color =
                    if matches!(element.kind, ElementKind::StickyNote { .. }) {
                        super::sticky_note::ink(value).into()
                    } else {
                        value.clone()
                    }
            }
            Self::Fill(value) => {
                element.style.background_color =
                    if matches!(element.kind, ElementKind::StickyNote { .. }) {
                        super::sticky_note::background(value).into()
                    } else {
                        value.clone()
                    }
            }
            Self::FillStyle(value) => element.style.fill_style = *value,
            Self::Width(value) => element.style.stroke_width = *value,
            Self::StrokeStyle(value) => element.style.stroke_style = *value,
            Self::Roughness(value) => element.style.roughness = *value,
            Self::Polygon(value) => {
                drawing::linear::set_polygon(element, *value);
                if !value {
                    element.style.background_color = "transparent".into();
                }
            }
            Self::Roundness(value) => {
                element.style.roundness = if *value {
                    drawing::Roundness::for_kind(&element.kind)
                } else {
                    None
                };
            }
            Self::StartHead(value) | Self::EndHead(value) => {
                if let ElementKind::Arrow { heads, .. } = &mut element.kind {
                    if matches!(self, Self::StartHead(_)) {
                        heads.start = *value;
                    } else {
                        heads.end = *value;
                    }
                }
            }
            Self::Opacity(value) => element.style.opacity = f64::from(*value),
            Self::FontSize(value) => {
                if let ElementKind::Text(text) = &mut element.kind {
                    text.font_size = *value;
                    if sticky_label || text.options.base_font_size.is_some() {
                        text.options.base_font_size = Some(*value);
                        text.options.fixed_font_size = true;
                    }
                    text.wrapped_text = None;
                }
            }
            Self::Align(value) => {
                if let ElementKind::Text(text) = &mut element.kind {
                    text.align = *value;
                }
            }
            Self::VerticalAlign(value) => {
                if let ElementKind::Text(text) = &mut element.kind {
                    text.vertical_align = *value;
                }
            }
            Self::ArrowType(value) => {
                if element.arrow_type() == *value {
                    return;
                }
                if let ElementKind::Arrow { elbow, .. } = &mut element.kind {
                    *elbow = (*value == drawing::ArrowType::Elbow).then(Default::default);
                    element.style.roundness =
                        (*value == drawing::ArrowType::Curved).then_some(drawing::Roundness {
                            kind: 2,
                            value: None,
                        });
                    if let Some(ends) = drawing::linear::endpoints(element) {
                        drawing::linear::route_elbow(element, ends, [None, None], true);
                    }
                }
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Properties {
    pub stroke: Value<String>,
    pub fill: Value<String>,
    pub fill_style: Value<drawing::FillStyle>,
    pub width: Value<f64>,
    pub stroke_style: Value<drawing::StrokeStyle>,
    pub roughness: Value<f64>,
    pub roundness: Value<bool>,
    pub polygon: Value<bool>,
    pub start_head: Value<drawing::Arrowhead>,
    pub end_head: Value<drawing::Arrowhead>,
    pub opacity: Value<f64>,
    pub font_size: Value<f64>,
    pub has_sticky_font_size: bool,
    pub align: Value<TextAlign>,
    pub vertical_align: Value<drawing::VerticalAlign>,
    pub arrow_type: Value<drawing::ArrowType>,
}

impl Properties {
    pub fn has_stroke_controls(&self) -> bool {
        self.width.available()
            || self.roundness.available()
            || self.roughness.available()
            || self.fill_style.available()
    }
}

/// All uncommitted slider state dies together on cancel, blur, or tool change.
pub(crate) struct OpacitySession {
    targets: HashSet<String>,
    pub value: u8,
    pub preview: Option<Scene>,
}

/// Canonicalize only valid RGB(A) literals. Never turn malformed input into black.
pub(crate) fn normalize_hex(value: &str) -> Option<String> {
    let value = value.trim().strip_prefix('#').unwrap_or(value.trim());
    drawing::color::parse(&format!("#{value}"))?;
    let value = if value.len() <= 4 {
        value.chars().flat_map(|c| [c, c]).collect()
    } else {
        value.to_owned()
    };
    Some(format!("#{}", value.to_ascii_lowercase()))
}

fn can_open_polygon(element: &Element) -> bool {
    drawing::linear::is_polygon(element) && drawing::linear::can_toggle_polygon(element)
}

impl DrawingEditor {
    pub(crate) fn sticky_context(&self) -> bool {
        (self.selected.is_empty() && self.tool == Tool::StickyNote)
            || self.scene().elements.iter().any(|e| {
                matches!(e.kind, ElementKind::StickyNote { .. })
                    && (self.selected.contains(&e.id)
                        || self
                            .text
                            .as_ref()
                            .is_some_and(|edit| edit.element.container_id() == Some(e.id.as_str())))
            })
    }

    /// Check the entire selection, including types that do not accept fill.
    fn selection_all(&self, predicate: impl Fn(&Element) -> bool) -> bool {
        if self.text.is_some() {
            return false;
        }
        let selected = drawing::relations::selection(self.scene(), &self.selected);
        let mut elements = self
            .scene()
            .elements
            .iter()
            .filter(|e| selected.contains(&e.id))
            .peekable();
        elements.peek().is_some() && elements.all(predicate)
    }

    /// Availability needs target kinds, not aggregate values. Used before
    /// dismissing stale chrome so the frame aggregates only the final state.
    pub(crate) fn property_available(&self, property: Property) -> bool {
        if self.selected.is_empty() && self.text.is_none() {
            property.supports_tool(self.tool)
        } else {
            !self.property_targets(property).is_empty()
        }
    }

    pub(crate) fn property_targets(&self, property: Property) -> HashSet<String> {
        if property == Property::Polygon && !self.selection_all(can_open_polygon) {
            return HashSet::new();
        }
        let supports =
            |e: &Element| property.supports_element(e, self.scene(), self.sticky_markdown);
        if let Some(edit) = &self.text {
            let target = if property == Property::Fill {
                super::sticky_note::owner(&edit.element, self.scene()).unwrap_or(&edit.element)
            } else {
                &edit.element
            };
            let in_session = !matches!(&self.popup, Some(Popup::Color(session))
                if session.property == property && !session.targets.contains(&target.id));
            return if in_session && supports(target) {
                HashSet::from([target.id.clone()])
            } else {
                HashSet::new()
            };
        }
        if let Some(Popup::Color(session)) = &self.popup
            && session.property == property
        {
            return self
                .scene()
                .elements
                .iter()
                .filter(|e| session.targets.contains(&e.id) && supports(e))
                .map(|e| e.id.clone())
                .collect();
        }
        let selected = drawing::relations::selection(self.scene(), &self.selected);
        self.scene()
            .elements
            .iter()
            .filter(|e| selected.contains(&e.id) && supports(e))
            .map(|e| e.id.clone())
            .collect()
    }

    /// One selection expansion and one scene traversal for all controls.
    /// This is a frame-local value, never a cache requiring invalidation.
    pub(crate) fn properties(&self) -> Properties {
        let mut result = Properties::default();
        if self.selected.is_empty() && self.text.is_none() {
            macro_rules! default {
                ($field:ident, $property:ident, $value:expr) => {
                    if Property::$property.supports_tool(self.tool) {
                        result.$field = Value::Common($value);
                    }
                };
            }
            default!(stroke, Stroke, self.style.stroke_color.clone());
            default!(
                fill,
                Fill,
                if self.tool == Tool::StickyNote {
                    super::sticky_note::background(&self.style.background_color).into()
                } else if self.tool == Tool::Bucket {
                    self.bucket_color().into()
                } else {
                    self.style.background_color.clone()
                }
            );
            if self.tool == Tool::Bucket
                || !drawing::color::is_transparent(&self.style.background_color)
            {
                default!(fill_style, FillStyle, self.style.fill_style);
            }
            default!(width, Width, self.style.stroke_width);
            default!(stroke_style, StrokeStyle, self.style.stroke_style);
            default!(roughness, Roughness, self.style.roughness);
            default!(
                roundness,
                Roundness,
                if matches!(self.tool, Tool::Rectangle | Tool::Embeddable) {
                    self.rectangle_rounded
                } else {
                    self.style.roundness.is_some()
                }
            );
            default!(start_head, StartHead, self.arrowheads.start);
            default!(end_head, EndHead, self.arrowheads.end);
            default!(opacity, Opacity, self.style.opacity);
            default!(font_size, FontSize, self.font_size);
            default!(align, Align, self.align);
            default!(arrow_type, ArrowType, self.arrow_type);
            return result;
        }
        let selected_ids = if self.text.is_some() {
            HashSet::new()
        } else {
            drawing::relations::selection(self.scene(), &self.selected)
        };
        let color = match &self.popup {
            Some(Popup::Color(session)) => Some(session),
            _ => None,
        };
        let stroke_selection = color
            .filter(|session| session.property == Property::Stroke)
            .map_or(&selected_ids, |session| &session.targets);
        let mut include = |element: &Element| {
            let selected = self.text.is_some() || selected_ids.contains(&element.id);
            let color_target = color.is_some_and(|session| session.targets.contains(&element.id));
            if !selected && !color_target {
                return;
            }
            let accepts = |property: Property| {
                property.supports_element(element, self.scene(), self.sticky_markdown)
                    && if let Some(session) = color
                        && session.property == property
                    {
                        color_target
                    } else {
                        selected
                    }
            };
            macro_rules! include {
                ($field:ident, $property:ident, $value:expr) => {
                    if !matches!(result.$field, Value::Mixed) && accepts(Property::$property) {
                        result.$field.include($value);
                    }
                };
            }
            // A selected container supplies the displayed color. Its bound
            // label joins a stroke change but doesn't determine the swatch.
            if (!element
                .container_id()
                .is_some_and(|id| stroke_selection.contains(id))
                || self.text.is_some())
                && accepts(Property::Stroke)
            {
                result.stroke.include_color(&element.style.stroke_color);
            }
            if accepts(Property::Fill) {
                result.fill.include_color(&element.style.background_color);
            }
            include!(width, Width, element.style.stroke_width);
            include!(fill_style, FillStyle, element.style.fill_style);
            include!(stroke_style, StrokeStyle, element.style.stroke_style);
            include!(roughness, Roughness, element.style.roughness);
            include!(roundness, Roundness, element.style.roundness.is_some());
            include!(polygon, Polygon, drawing::linear::is_polygon(element));
            include!(
                opacity,
                Opacity,
                self.draft_opacity().unwrap_or(element.style.opacity)
            );
            if let ElementKind::Arrow { heads, .. } = &element.kind {
                include!(start_head, StartHead, heads.start);
                include!(end_head, EndHead, heads.end);
                include!(arrow_type, ArrowType, element.arrow_type());
            }
            if let ElementKind::Text(text) = &element.kind {
                if accepts(Property::FontSize) {
                    result
                        .font_size
                        .include(text.options.base_font_size.unwrap_or(text.font_size));
                    result.has_sticky_font_size |=
                        super::sticky_note::owner(element, self.scene()).is_some();
                }
                include!(align, Align, text.align);
                include!(vertical_align, VerticalAlign, text.vertical_align);
            }
        };
        if let Some(edit) = &self.text {
            include(&edit.element);
            if let Some(note) = self.scene().elements.iter().find(|e| {
                edit.element.container_id() == Some(e.id.as_str())
                    && matches!(e.kind, ElementKind::StickyNote { .. })
            }) {
                result.fill = Value::Common(
                    edit.sticky_background
                        .clone()
                        .unwrap_or_else(|| note.style.background_color.clone()),
                );
            }
        } else {
            for element in &self.scene().elements {
                include(element);
            }
        }
        if result.polygon.available() && !self.selection_all(can_open_polygon) {
            result.polygon = Value::Unavailable;
        }
        result
    }

    pub(crate) fn remember_property(&mut self, change: &Change) {
        match change {
            Change::Stroke(v) => self.style.stroke_color = v.clone(),
            Change::Fill(v) => self.style.background_color = v.clone(),
            Change::FillStyle(v) => self.style.fill_style = *v,
            Change::Width(v) => self.style.stroke_width = *v,
            Change::StrokeStyle(v) => self.style.stroke_style = *v,
            Change::Roughness(v) => self.style.roughness = *v,
            Change::Roundness(v) if matches!(self.tool, Tool::Rectangle | Tool::Embeddable) => {
                self.rectangle_rounded = *v
            }
            Change::Roundness(v) => {
                self.style.roundness = v.then_some(drawing::Roundness {
                    kind: 3,
                    value: None,
                })
            }
            Change::StartHead(v) => self.arrowheads.start = *v,
            Change::EndHead(v) => self.arrowheads.end = *v,
            Change::Opacity(v) => self.style.opacity = f64::from(*v),
            Change::FontSize(v) => self.font_size = *v,
            Change::Align(v) => self.align = *v,
            Change::VerticalAlign(_) => {}
            Change::Polygon(_) => {}
            Change::ArrowType(v) => self.arrow_type = *v,
        }
    }

    pub(crate) fn apply_property(
        &mut self,
        change: Change,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editable() || !change.valid() {
            return;
        }
        // Capture targets before committing text expands selection to its container.
        let targets = self.property_targets(change.property());
        let defaults_only = self.selected.is_empty()
            && self.text.is_none()
            && change.property().supports_tool(self.tool);
        if targets.is_empty() && !defaults_only {
            return;
        }
        if let Some(edit) = &mut self.text
            && matches!(change, Change::Stroke(_) | Change::Fill(_))
        {
            let note = super::sticky_note::owner(&edit.element, self.document.scene());
            match &change {
                Change::Stroke(value) => {
                    let ink = if note.is_some() {
                        super::sticky_note::ink(value)
                    } else {
                        value
                    };
                    edit.element.style.stroke_color = ink.into();
                    if let Some(note) = note {
                        let ink = (note.style.stroke_color != ink).then(|| ink.into());
                        edit.set_sticky_ink(ink);
                    }
                }
                Change::Fill(value) => {
                    if let Some(note) = note {
                        let background = super::sticky_note::background(value);
                        let background =
                            (note.style.background_color != background).then(|| background.into());
                        edit.set_sticky_background(background);
                    }
                }
                _ => unreachable!(),
            }
            self.remember_property(&change);
            self.focus_text_or_canvas(window, cx);
            cx.notify();
            return;
        }
        if let Some(edit) = &mut self.text
            && matches!(change, Change::FontSize(_))
        {
            let sticky = super::sticky_note::owner(&edit.element, self.document.scene()).is_some();
            // Size is part of the drawing draft, not the buffer's text undo.
            change.apply(&mut edit.element, sticky);
            self.remember_property(&change);
            self.focus_text_or_canvas(window, cx);
            cx.notify();
            return;
        }
        if let Some(edit) = &mut self.text
            && matches!(change, Change::Align(_) | Change::VerticalAlign(_))
        {
            edit.change_alignment(
                if let Change::Align(value) = change {
                    Some(value)
                } else {
                    None
                },
                if let Change::VerticalAlign(value) = change {
                    Some(value)
                } else {
                    None
                },
            );
            self.remember_property(&change);
            // Keep the draft, selection, caret and local undo history alive.
            // Reflow is derived from the changed draft on the next paint.
            self.focus_text_or_canvas(window, cx);
            cx.notify();
            return;
        }
        let close_polygons = matches!(&change, Change::Fill(color) if !drawing::color::is_transparent(color))
            && self.selection_all(drawing::linear::can_toggle_polygon);
        self.finish_text(window, cx);
        if self.text.is_some() {
            return;
        }
        self.cancel_gesture();
        let mut scene = self.document.scene().clone();
        let sticky_ids: HashSet<_> = scene
            .elements
            .iter()
            .filter(|e| matches!(e.kind, ElementKind::StickyNote { .. }))
            .map(|e| e.id.clone())
            .collect();
        for element in scene
            .elements
            .iter_mut()
            .filter(|e| targets.contains(&e.id))
        {
            let sticky = element
                .container_id()
                .is_some_and(|id| sticky_ids.contains(id));
            change.apply(element, sticky);
            if close_polygons {
                drawing::linear::set_polygon(element, true);
            }
        }
        if let Change::Stroke(value) = &change {
            // Paper and its label share ink, including edits made inside text.
            let owners: HashSet<_> = scene
                .elements
                .iter()
                .filter(|e| targets.contains(&e.id))
                .map(|e| e.container_id().unwrap_or(&e.id))
                .collect();
            let notes: HashSet<_> = scene
                .elements
                .iter()
                .filter(|e| {
                    matches!(e.kind, ElementKind::StickyNote { .. })
                        && owners.contains(e.id.as_str())
                })
                .map(|e| e.id.clone())
                .collect();
            for element in &mut scene.elements {
                if notes.contains(&element.id)
                    || element.container_id().is_some_and(|id| notes.contains(id))
                {
                    element.style.stroke_color = super::sticky_note::ink(value).into();
                }
            }
        }
        // Color/opacity/line width cannot reflow text or move unrelated nodes.
        if self.sticky_markdown && matches!(change, Change::FontSize(_)) {
            self.markdown.measure_labels(
                &mut scene,
                &targets,
                self.path.as_deref(),
                None,
                window,
                cx,
            );
        }
        if matches!(change, Change::FontSize(_) | Change::Align(_)) {
            render::layout_labels(&mut scene, &targets, self.sticky_markdown, window);
        }
        if matches!(
            change,
            Change::Roundness(_)
                | Change::FontSize(_)
                | Change::Align(_)
                | Change::VerticalAlign(_)
                | Change::ArrowType(_)
        ) {
            drawing::relations::sync_after(self.document.scene(), &mut scene);
        }
        if let Err(error) = drawing::validate(&scene, Limits::default()) {
            self.error = Some(error.to_string());
            cx.notify();
            return;
        }
        self.remember_property(&change);
        self.commit(scene, cx);
        self.focus_after_property(window, cx);
    }

    pub(crate) fn begin_opacity(&mut self, x: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable() || !self.property_available(Property::Opacity) {
            return;
        }
        let targets = if self.text.is_some() {
            // During text editing the slider previews against the draft only.
            HashSet::new()
        } else {
            self.property_targets(Property::Opacity)
        };
        self.cancel_gesture();
        self.opacity = Some(OpacitySession {
            targets,
            value: self.style.opacity as u8,
            preview: None,
        });
        if self.text.is_some() {
            self.focus_text_or_canvas(window, cx);
        } else {
            self.focus_after_property(window, cx);
        }
        self.update_opacity(x, cx);
    }

    pub(crate) fn draft_opacity(&self) -> Option<f64> {
        self.text.as_ref()?;
        self.opacity
            .as_ref()
            .map(|session| f64::from(session.value))
    }

    pub(crate) fn update_opacity(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(session) = &mut self.opacity else {
            return;
        };
        let width = f32::from(self.opacity_bounds.size.width).max(1.);
        let value = ((f32::from(x - self.opacity_bounds.left()) / width).clamp(0., 1.) * 10.)
            .round() as u8
            * 10;
        session.value = value;
        // Draft and default previews don't require cloning the scene.
        if session.targets.is_empty() {
            cx.notify();
            return;
        }
        let scene = session
            .preview
            .get_or_insert_with(|| self.document.scene().clone());
        let change = Change::Opacity(value);
        for element in scene
            .elements
            .iter_mut()
            .filter(|e| session.targets.contains(&e.id))
        {
            change.apply(element, false);
        }
        cx.notify();
    }

    pub(crate) fn finish_opacity(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = self.opacity.take() {
            self.style.opacity = f64::from(session.value);
            if let Some(edit) = &mut self.text {
                edit.element.style.opacity = f64::from(session.value);
            } else if let Some(scene) = session.preview {
                self.commit(scene, cx);
            }
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Change, Limits};

    #[test]
    fn numeric_controls_and_scene_validation_share_boundaries() {
        let source = drawing::excalidraw::decode(
            include_bytes!("../../../tests/fixtures/drawings/basic.excalidraw"),
            Limits::default(),
        )
        .unwrap();
        for value in [
            f64::NAN,
            f64::NEG_INFINITY,
            -1.,
            0.,
            0.09,
            0.1,
            1.,
            32.,
            32.1,
            512.,
            513.,
            f64::INFINITY,
        ] {
            for change in [Change::Width(value), Change::FontSize(value)] {
                let mut scene = source.clone();
                let element = scene
                    .elements
                    .iter_mut()
                    .find(|e| change.property().supports(&e.kind))
                    .unwrap();
                change.apply(element, false);
                assert_eq!(
                    change.valid(),
                    drawing::validate(&scene, Limits::default()).is_ok(),
                    "{change:?}"
                );
            }
        }
    }
}
