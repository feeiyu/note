use serde::{Deserialize, Serialize};
use std::borrow::Cow;

/// Scene units, never device pixels. Linear points are relative to (x, y).
#[derive(Clone, Debug, PartialEq)]
pub struct Geometry {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub stroke_color: String,
    pub background_color: String,
    pub fill_style: FillStyle,
    pub roughness: f64,
    pub stroke_width: f64,
    pub stroke_style: StrokeStyle,
    pub roundness: Option<Roundness>,
    /// Excalidraw uses 0..=100, not 0..=1.
    pub opacity: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StrokeStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FillStyle {
    Hachure,
    CrossHatch,
    #[default]
    Solid,
    Zigzag,
}

/// Preserve the official radius algorithm and optional adaptive radius.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roundness {
    #[serde(rename = "type")]
    pub kind: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
}

impl Roundness {
    pub fn for_kind(kind: &ElementKind) -> Option<Self> {
        let kind = match kind {
            ElementKind::Rectangle
            | ElementKind::Embeddable
            | ElementKind::Iframe
            | ElementKind::StickyNote { .. }
            | ElementKind::Image(_) => 3,
            ElementKind::Diamond | ElementKind::Line { .. } => 2,
            _ => return None,
        };
        Some(Self { kind, value: None })
    }

    pub fn radius(self, side: f64) -> f64 {
        let proportional = side * 0.25;
        if self.kind == 3 {
            proportional.min(self.value.unwrap_or(32.))
        } else {
            proportional
        }
    }
}

impl Default for Style {
    fn default() -> Self {
        Self {
            stroke_color: "#1e1e1e".into(),
            background_color: "transparent".into(),
            fill_style: FillStyle::Solid,
            roughness: 0.,
            stroke_width: 2.0,
            stroke_style: StrokeStyle::Solid,
            roundness: None,
            opacity: 100.,
        }
    }
}

/// Persisted metadata, not the document's undo/save state ID.
#[derive(Clone, Debug, PartialEq)]
pub struct Metadata {
    pub seed: u32,
    pub version: u32,
    pub version_nonce: u32,
    pub updated: u64,
    /// Newer official exports include a nullable creation timestamp.
    pub created: Option<u64>,
    /// None lets the official importer assign fractional indices in array order.
    pub index: Option<String>,
    /// Legacy line/arrow creation state, not a geometry vertex. Preserve even
    /// when stale; native editing and rendering use ElementKind's points.
    pub last_committed_point: Option<[f64; 2]>,
}

impl Default for Metadata {
    fn default() -> Self {
        Self {
            seed: 1,
            version: 1,
            version_nonce: 0,
            updated: 0,
            created: None,
            index: None,
            last_committed_point: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VerticalAlign {
    Top,
    #[default]
    Middle,
    Bottom,
}

/// Excalidraw font identities. Rendering may use a platform font
/// mapping, but that must never change the identity written back to the file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontFamily {
    Virgil,
    #[default]
    Helvetica,
    Cascadia,
    Excalifont,
    Nunito,
    LilitaOne,
    ComicShanns,
    LiberationSans,
    Assistant,
    /// Legacy/custom identity; use a native fallback for display only.
    Other(u32),
}

impl FontFamily {
    pub fn id(self) -> u32 {
        match self {
            Self::Virgil => 1,
            Self::Helvetica => 2,
            Self::Cascadia => 3,
            Self::Excalifont => 5,
            Self::Nunito => 6,
            Self::LilitaOne => 7,
            Self::ComicShanns => 8,
            Self::LiberationSans => 9,
            Self::Assistant => 10,
            Self::Other(id) => id,
        }
    }

    pub fn from_id(id: u32) -> Self {
        match id {
            1 => Self::Virgil,
            2 => Self::Helvetica,
            3 => Self::Cascadia,
            5 => Self::Excalifont,
            6 => Self::Nunito,
            7 => Self::LilitaOne,
            8 => Self::ComicShanns,
            9 => Self::LiberationSans,
            10 => Self::Assistant,
            id => Self::Other(id),
        }
    }

    /// Native defaults only. Imported nondefault line heights live in TextOptions.
    pub fn line_height(self) -> f64 {
        match self {
            Self::Cascadia => 1.2,
            _ => 1.25,
        }
    }

    /// Alphabetic baseline offset from the line-box center, in em units.
    /// Excalidraw common/font-metadata.ts: (ascender + descender) / (2 * unitsPerEm).
    pub fn baseline_offset(self) -> f64 {
        match self {
            Self::Excalifont => (886. - 374.) / (2. * 1000.),
            Self::Cascadia => (1900. - 480.) / (2. * 2048.),
            _ => (1577. - 471.) / (2. * 2048.),
        }
    }
}

/// Width/height are supplied by the caller's text measurer, not guessed by I/O.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub text: String,
    pub font_family: FontFamily,
    pub font_size: f64,
    pub align: TextAlign,
    pub vertical_align: VerticalAlign,
    /// Normalized arc length for an arrow label. None means the path midpoint.
    pub label_position: Option<f64>,
    pub container_id: Option<String>,
    /// Layout's soft line breaks. `text` remains the user's original text.
    pub wrapped_text: Option<String>,
    pub options: TextOptions,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextOptions {
    pub auto_resize: bool,
    pub base_font_size: Option<f64>,
    /// A sidebar-selected sticky-note size must not be reduced by auto-fitting.
    pub fixed_font_size: bool,
    /// Line spacing in em units. None uses the font default.
    pub line_height: Option<f64>,
}

impl Default for TextOptions {
    fn default() -> Self {
        Self {
            auto_resize: true,
            base_font_size: None,
            fixed_font_size: false,
            line_height: None,
        }
    }
}

impl Text {
    /// Convert user input to the editable scene's LF and space format.
    pub fn normalize_input(value: &str) -> Cow<'_, str> {
        if value.contains(['\r', '\t']) {
            value
                .replace("\r\n", "\n")
                .replace('\r', "\n")
                .replace('\t', "    ")
                .into()
        } else {
            value.into()
        }
    }

    /// Shared by layout, painting, text input and serialization.
    pub fn line_height(&self) -> f64 {
        self.options
            .line_height
            .unwrap_or_else(|| self.font_family.line_height())
    }

    pub fn displayed(&self) -> &str {
        self.wrapped_text.as_deref().unwrap_or(&self.text)
    }
}

/// Read both historical focus/gap bindings and current fixed-point bindings.
/// The schema is retained on save; changing an endpoint creates a fixed anchor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PointBinding {
    pub element_id: String,
    #[serde(flatten)]
    pub anchor: BindingAnchor,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum BindingAnchor {
    Legacy(LegacyAnchor),
    Fixed(FixedAnchor),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LegacyAnchor {
    pub focus: f64,
    pub gap: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed_point: Option<[f64; 2]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FixedAnchor {
    pub fixed_point: [f64; 2],
    pub mode: BindMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BindMode {
    Inside,
    Orbit,
    Skip,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixedSegment {
    pub start: [f64; 2],
    pub end: [f64; 2],
    /// Index of the segment's second point, as in Excalidraw.
    pub index: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ElbowRouting {
    pub fixed_segments: Option<Vec<FixedSegment>>,
    pub start_is_special: Option<bool>,
    pub end_is_special: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ArrowType {
    #[default]
    Straight,
    Curved,
    Elbow,
}

impl ArrowType {
    pub fn key(self) -> &'static str {
        match self {
            Self::Straight => "straight",
            Self::Curved => "curved",
            Self::Elbow => "elbow",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ElementKind {
    Rectangle,
    Ellipse,
    Diamond,
    Selection,
    StickyNote {
        base_height: f64,
        /// The label owns its font when present; this keeps it while empty.
        empty_font: Option<StickyNoteFont>,
    },
    Image(Image),
    FreeDraw(FreeDraw),
    Frame {
        name: Option<String>,
    },
    MagicFrame {
        name: Option<String>,
    },
    Iframe,
    Embeddable,
    Text(Text),
    /// Local editable vertices, including an initial [0, 0].
    Line {
        points: Vec<[f64; 2]>,
        properties: LineProperties,
    },
    Arrow {
        points: Vec<[f64; 2]>,
        heads: Arrowheads,
        start_binding: Option<PointBinding>,
        end_binding: Option<PointBinding>,
        elbow: Option<ElbowRouting>,
    },
}

impl ElementKind {
    pub fn sticky_note(base_height: f64) -> Self {
        Self::StickyNote {
            base_height,
            empty_font: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StickyNoteFont {
    pub size: f64,
    pub fixed: bool,
}

impl StickyNoteFont {
    pub const DEFAULT_SIZE: f64 = 16.;
}

#[derive(Clone, Debug, PartialEq)]
pub struct LineProperties {
    pub polygon: bool,
    pub heads: Arrowheads,
    pub start_binding: Option<PointBinding>,
    pub end_binding: Option<PointBinding>,
}

impl Default for LineProperties {
    fn default() -> Self {
        Self {
            polygon: false,
            heads: Arrowheads {
                start: Arrowhead::None,
                end: Arrowhead::None,
            },
            start_binding: None,
            end_binding: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Image {
    pub file_id: Option<String>,
    pub status: ImageStatus,
    pub scale: [f64; 2],
    pub crop: Option<ImageCrop>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageStatus {
    Pending,
    Saved,
    Error,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImageCrop {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub natural_width: f64,
    pub natural_height: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FreeDraw {
    pub points: Vec<[f64; 2]>,
    pub pressures: Vec<f64>,
    pub simulate_pressure: bool,
    pub stroke_options: StrokeOptions,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StrokeOptions {
    pub variability: StrokeVariability,
    pub streamline: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StrokeVariability {
    Variable,
    Constant,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum MagicGenerationData {
    Pending,
    Done {
        html: String,
    },
    Error {
        message: Option<String>,
        code: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoundElement {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: BoundElementKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BoundElementKind {
    Arrow,
    Text,
}

/// Imported model data distinguishes an explicit null from native derived data.
/// Both serialize as official `boundElements`, never as an internal enum tag.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum ReverseBindings {
    #[default]
    Derived,
    Explicit(Option<Vec<BoundElement>>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ElementAttributes {
    /// Uninterpreted extension fields travel with the element, including on copy.
    pub extra_fields: serde_json::Map<String, serde_json::Value>,
    pub extensions: crate::ElementExtensions,
    pub is_deleted: bool,
    pub locked: bool,
    pub frame_id: Option<String>,
    pub link: Option<String>,
    pub custom_data: Option<serde_json::Map<String, serde_json::Value>>,
    /// Editable imports repair then use Derived, avoiding a second live
    /// relationship source. Full-model imports retain explicit null/lists.
    pub bound_elements: ReverseBindings,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arrowhead {
    #[default]
    None,
    Arrow,
    Bar,
    Circle,
    CircleOutline,
    Triangle,
    TriangleOutline,
    Diamond,
    DiamondOutline,
    CardinalityOne,
    CardinalityMany,
    CardinalityOneOrMany,
    CardinalityExactlyOne,
    CardinalityZeroOrOne,
    CardinalityZeroOrMany,
}

impl Arrowhead {
    pub const ALL: [Self; 15] = [
        Self::None,
        Self::Arrow,
        Self::Bar,
        Self::Circle,
        Self::CircleOutline,
        Self::Triangle,
        Self::TriangleOutline,
        Self::Diamond,
        Self::DiamondOutline,
        Self::CardinalityOne,
        Self::CardinalityMany,
        Self::CardinalityOneOrMany,
        Self::CardinalityExactlyOne,
        Self::CardinalityZeroOrOne,
        Self::CardinalityZeroOrMany,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Arrow => "arrow",
            Self::Bar => "bar",
            Self::Circle => "circle",
            Self::CircleOutline => "circle_outline",
            Self::Triangle => "triangle",
            Self::TriangleOutline => "triangle_outline",
            Self::Diamond => "diamond",
            Self::DiamondOutline => "diamond_outline",
            Self::CardinalityOne => "cardinality_one",
            Self::CardinalityMany => "cardinality_many",
            Self::CardinalityOneOrMany => "cardinality_one_or_many",
            Self::CardinalityExactlyOne => "cardinality_exactly_one",
            Self::CardinalityZeroOrOne => "cardinality_zero_or_one",
            Self::CardinalityZeroOrMany => "cardinality_zero_or_many",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arrowheads {
    pub start: Arrowhead,
    pub end: Arrowhead,
}

impl Default for Arrowheads {
    fn default() -> Self {
        Self {
            start: Arrowhead::None,
            end: Arrowhead::Arrow,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub id: String,
    pub geometry: Geometry,
    /// Clockwise radians around the element center.
    pub angle: f64,
    /// Deepest group first, outermost group last (official ordering).
    pub group_ids: Vec<String>,
    pub style: Style,
    pub metadata: Metadata,
    pub kind: ElementKind,
    pub attributes: ElementAttributes,
}

impl Element {
    /// IDs are assigned by the caller and must be unique within a scene.
    pub fn new(id: impl Into<String>, geometry: Geometry, kind: ElementKind) -> Self {
        Self {
            id: id.into(),
            geometry,
            angle: 0.,
            group_ids: Vec::new(),
            kind,
            style: Style::default(),
            metadata: Metadata::default(),
            attributes: ElementAttributes::default(),
        }
    }

    pub fn is_shape(&self) -> bool {
        matches!(
            self.kind,
            ElementKind::Rectangle
                | ElementKind::Ellipse
                | ElementKind::Diamond
                | ElementKind::StickyNote { .. }
        )
    }

    pub fn is_frame(&self) -> bool {
        matches!(
            self.kind,
            ElementKind::Frame { .. } | ElementKind::MagicFrame { .. }
        )
    }

    pub fn is_embed(&self) -> bool {
        matches!(self.kind, ElementKind::Embeddable | ElementKind::Iframe)
    }

    pub fn frame_id(&self) -> Option<&str> {
        self.attributes.frame_id.as_deref()
    }

    /// Labels belong to their container; only independent text is an arrow target.
    pub fn is_bindable(&self) -> bool {
        self.is_shape()
            || self.is_embed()
            || matches!(self.kind, ElementKind::Image(_))
            || matches!(&self.kind, ElementKind::Text(text) if text.container_id.is_none())
    }

    pub fn container_id(&self) -> Option<&str> {
        match &self.kind {
            ElementKind::Text(text) => text.container_id.as_deref(),
            _ => None,
        }
    }

    pub fn is_text_container(&self) -> bool {
        self.is_shape() || matches!(self.kind, ElementKind::Arrow { .. })
    }

    pub fn points(&self) -> Option<&[[f64; 2]]> {
        match &self.kind {
            ElementKind::Line { points, .. } | ElementKind::Arrow { points, .. } => Some(points),
            _ => None,
        }
    }

    pub fn heads(&self) -> Option<Arrowheads> {
        match &self.kind {
            ElementKind::Arrow { heads, .. } => Some(*heads),
            ElementKind::Line { properties, .. } => Some(properties.heads),
            _ => None,
        }
    }

    pub fn arrow_type(&self) -> ArrowType {
        if matches!(self.kind, ElementKind::Arrow { elbow: Some(_), .. }) {
            ArrowType::Elbow
        } else if self.style.roundness.is_some() {
            ArrowType::Curved
        } else {
            ArrowType::Straight
        }
    }
}
