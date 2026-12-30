//! User settings are independent of their UI. Publish changes only after a
//! successful atomic save, so the interface never claims an unsaved value.
use gpui::{App, Global};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

mod proxy;
pub mod shortcuts;
mod units;
pub use i18n::{Language, Locale};
pub use proxy::ProxySetting;
pub use release_channel::UpdateSource;
pub use units::{
    BuiltinUnitRule, OutputUnit, UnitRule, default_unit_rules, validate as validate_unit_rules,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    Dark,
    #[default]
    #[serde(alias = "github_markdown")]
    Light,
    System,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelPosition {
    #[default]
    Left,
    Right,
}

/// Left-to-right preferences for each side, independent of panel placement.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatusBarPanelOrder {
    pub left: Vec<String>,
    pub right: Vec<String>,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelSettings {
    pub dock: PanelPosition,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectPanelSettings {
    pub dock: PanelPosition,
    pub hide_gitignore: bool,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

impl From<Appearance> for theme::ThemeMode {
    fn from(value: Appearance) -> Self {
        match value {
            Appearance::Dark => Self::Dark,
            Appearance::Light => Self::Light,
            Appearance::System => Self::System,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodeIndentStyle {
    #[default]
    Space,
    Tab,
}

impl CodeIndentStyle {
    pub fn unit(self, width: usize) -> String {
        match self {
            Self::Space => " ".repeat(width),
            Self::Tab => "\t".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageCopyMode {
    Current,
    #[default]
    Assets,
    DocumentAssets,
    Custom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageUploader {
    #[default]
    Disabled,
    Picgo,
    Custom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewEditTrigger {
    Caret,
    VimI,
    Enter,
    DoubleClick,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewEditTriggers {
    pub caret: bool,
    pub vim_i: bool,
    pub enter: bool,
    pub double_click: bool,
}

impl Default for PreviewEditTriggers {
    fn default() -> Self {
        Self {
            caret: false,
            vim_i: true,
            enter: true,
            double_click: true,
        }
    }
}

impl PreviewEditTriggers {
    pub fn enabled(self, trigger: PreviewEditTrigger) -> bool {
        match trigger {
            PreviewEditTrigger::Caret => self.caret,
            PreviewEditTrigger::VimI => self.vim_i,
            PreviewEditTrigger::Enter => self.enter,
            PreviewEditTrigger::DoubleClick => self.double_click,
        }
    }

    pub fn set(&mut self, trigger: PreviewEditTrigger, enabled: bool) {
        match trigger {
            PreviewEditTrigger::Caret => self.caret = enabled,
            PreviewEditTrigger::VimI => self.vim_i = enabled,
            PreviewEditTrigger::Enter => self.enter = enabled,
            PreviewEditTrigger::DoubleClick => self.double_click = enabled,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewKind {
    Image,
    Mermaid,
    Formula,
    Drawing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewEditMode {
    SourceOnly,
    SourceAbove,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewEditModes {
    pub image: PreviewEditMode,
    pub mermaid: PreviewEditMode,
    pub formula: PreviewEditMode,
    pub drawing: PreviewEditMode,
}

impl Default for PreviewEditModes {
    fn default() -> Self {
        Self {
            image: PreviewEditMode::SourceAbove,
            mermaid: PreviewEditMode::SourceOnly,
            formula: PreviewEditMode::SourceAbove,
            drawing: PreviewEditMode::SourceAbove,
        }
    }
}

impl PreviewEditModes {
    pub fn get(self, kind: PreviewKind) -> PreviewEditMode {
        match kind {
            PreviewKind::Image => self.image,
            PreviewKind::Mermaid => self.mermaid,
            PreviewKind::Formula => self.formula,
            PreviewKind::Drawing => self.drawing,
        }
    }

    pub fn set(&mut self, kind: PreviewKind, mode: PreviewEditMode) {
        match kind {
            PreviewKind::Image => self.image = mode,
            PreviewKind::Mermaid => self.mermaid = mode,
            PreviewKind::Formula => self.formula = mode,
            PreviewKind::Drawing => self.drawing = mode,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewEditing {
    pub triggers: PreviewEditTriggers,
    pub modes: PreviewEditModes,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub language: Language,
    pub auto_update: bool,
    pub update_source: UpdateSource,
    pub proxy: ProxySetting,
    pub theme: Appearance,
    pub theme_family: String,
    pub theme_overrides: theme::ThemeOverrides,
    pub source_mode: bool,
    pub preview_edit: PreviewEditing,
    pub image_copy_mode: ImageCopyMode,
    pub image_custom_path: String,
    pub image_uploader: ImageUploader,
    pub picgo_path: String,
    pub image_upload_command: String,
    pub image_auto_upload: bool,
    /// Maximum width of rendered Markdown in logical pixels. `None` follows the window.
    #[serde(deserialize_with = "deserialize_markdown_content_width")]
    pub markdown_content_width: Option<u16>,
    pub sticky_note_markdown: bool,
    pub sticky_note_vim_mode: bool,
    pub vim_mode: bool,
    #[serde(deserialize_with = "deserialize_vim_insert_exit")]
    pub vim_insert_exit: String,
    #[serde(
        deserialize_with = "shortcuts::deserialize",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    pub key_bindings: shortcuts::Overrides,
    #[serde(deserialize_with = "deserialize_tab_size")]
    pub tab_size: u8,
    pub code_indent_style: CodeIndentStyle,
    pub cursor_blink: bool,
    pub toolbar_shortcut_hints: bool,
    #[serde(deserialize_with = "deserialize_section_number_depth")]
    pub section_number_depth: u8,
    pub cursor_animation: bool,
    #[serde(deserialize_with = "deserialize_cursor_trail_strength")]
    pub cursor_trail_strength: f32,
    pub table_vertical_borders: bool,
    pub math_prediction: MathPrediction,
    #[serde(deserialize_with = "units::deserialize")]
    pub unit_rules: Vec<UnitRule>,
    pub project_panel: ProjectPanelSettings,
    pub file_scan_exclusions: Vec<String>,
    pub file_scan_inclusions: Vec<String>,
    pub outline_panel: PanelSettings,
    pub comments_panel: PanelSettings,
    pub timeline_panel: PanelSettings,
    pub drawing_tools_panel: PanelSettings,
    pub search_panel: PanelSettings,
    pub status_bar_panel_order: StatusBarPanelOrder,
    #[serde(flatten)]
    pub typography: Typography,
    #[serde(flatten)]
    pub interface: Interface,
    // Retain settings introduced by newer versions when updating known fields.
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: Language::default(),
            auto_update: true,
            update_source: UpdateSource::default(),
            proxy: ProxySetting::default(),
            theme: Appearance::default(),
            theme_family: "One".into(),
            theme_overrides: Default::default(),
            source_mode: false,
            preview_edit: PreviewEditing::default(),
            image_copy_mode: ImageCopyMode::default(),
            image_custom_path: "./assets/${YYYYMMDD}".into(),
            image_uploader: ImageUploader::Disabled,
            picgo_path: "picgo".into(),
            image_upload_command: String::new(),
            image_auto_upload: false,
            markdown_content_width: Some(DEFAULT_MARKDOWN_CONTENT_WIDTH),
            sticky_note_markdown: true,
            sticky_note_vim_mode: false,
            vim_mode: false,
            vim_insert_exit: "j k".into(),
            key_bindings: Default::default(),
            tab_size: 4,
            code_indent_style: CodeIndentStyle::default(),
            cursor_blink: true,
            toolbar_shortcut_hints: true,
            section_number_depth: 3,
            cursor_animation: true,
            cursor_trail_strength: 1.0,
            table_vertical_borders: true,
            math_prediction: MathPrediction::default(),
            unit_rules: default_unit_rules(),
            project_panel: ProjectPanelSettings::default(),
            file_scan_exclusions: [
                "**/.git",
                "**/.svn",
                "**/.hg",
                "**/.jj",
                "**/.sl",
                "**/.repo",
                "**/CVS",
                "**/.DS_Store",
                "**/Thumbs.db",
                "**/.classpath",
                "**/.settings",
            ]
            .map(str::to_owned)
            .to_vec(),
            file_scan_inclusions: vec![".env*".into()],
            outline_panel: PanelSettings::default(),
            comments_panel: PanelSettings {
                dock: PanelPosition::Right,
                ..Default::default()
            },
            timeline_panel: PanelSettings::default(),
            drawing_tools_panel: PanelSettings::default(),
            search_panel: PanelSettings::default(),
            status_bar_panel_order: StatusBarPanelOrder::default(),
            typography: Typography::default(),
            interface: Interface::default(),
            extra: Default::default(),
        }
    }
}

/// GPUI/Zed key notation: whitespace separates strokes; empty disables the mapping.
pub fn validate_vim_insert_exit(value: &str) -> Result<(), String> {
    if value.split_whitespace().count() > 3 {
        return Err("vim_insert_exit accepts at most three space-separated keystrokes".into());
    }
    for stroke in value.split_whitespace() {
        shortcuts::parse_for_validation(stroke)
            .map_err(|error| format!("vim_insert_exit: {error}"))?;
    }
    Ok(())
}

fn deserialize_vim_insert_exit<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<String, D::Error> {
    let value = String::deserialize(deserializer)?;
    validate_vim_insert_exit(&value).map_err(serde::de::Error::custom)?;
    Ok(value)
}

/// Local arithmetic edit prediction appearance, with an optional font override.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MathPrediction {
    pub enabled: bool,
    /// None inherits the current editor font.
    pub font_family: Option<String>,
    pub font_size: u8,
    /// None follows the current theme; explicit colors use #RRGGBB.
    pub color: Option<String>,
}

impl<'de> Deserialize<'de> for MathPrediction {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Deserialize the fields, then use the same validation as programmatic saves.
        #[derive(Deserialize)]
        #[serde(remote = "MathPrediction", default = "MathPrediction::default")]
        struct Fields {
            enabled: bool,
            font_family: Option<String>,
            font_size: u8,
            color: Option<String>,
        }
        let value = Fields::deserialize(deserializer)?;
        value.validate().map_err(serde::de::Error::custom)?;
        Ok(value)
    }
}

impl Default for MathPrediction {
    fn default() -> Self {
        Self {
            enabled: true,
            font_family: None,
            font_size: 14,
            color: None,
        }
    }
}

impl MathPrediction {
    pub fn color_rgb(&self) -> Option<u32> {
        self.color.as_deref().and_then(parse_prediction_color)
    }

    fn validate(&self) -> Result<(), String> {
        if self
            .font_family
            .as_deref()
            .is_some_and(|family| !valid_font_family(family))
        {
            return Err(i18n::t!(
                "validation.font",
                key = "math_prediction.font_family"
            ));
        }
        if !FONT_SIZES.contains(&self.font_size) {
            return Err(i18n::t!(
                "validation.range",
                key = "math_prediction.font_size",
                min = 10,
                max = 48
            ));
        }
        if self.color.is_some() && self.color_rgb().is_none() {
            return Err("math_prediction.color must be null or #RRGGBB".into());
        }
        Ok(())
    }
}

fn parse_prediction_color(value: &str) -> Option<u32> {
    let hex = value.strip_prefix('#')?;
    (hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
}

/// UI zoom is independent of display DPI and document typography.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Interface {
    pub card_layout: bool,
    #[serde(deserialize_with = "deserialize_font_family")]
    pub ui_font_family: String,
    #[serde(deserialize_with = "deserialize_ui_font_size")]
    pub ui_font_size: u8,
    #[serde(deserialize_with = "deserialize_ui_scale")]
    pub ui_scale: u16,
}

pub const UI_FONT_SIZES: std::ops::RangeInclusive<u8> = 10..=24;
pub const UI_SCALES: [u16; 6] = [75, 100, 125, 150, 175, 200];

impl Default for Interface {
    fn default() -> Self {
        Self {
            card_layout: true,
            ui_font_family: ".SystemUIFont".into(),
            ui_font_size: 13,
            ui_scale: 100,
        }
    }
}

impl Interface {
    /// Scale spacing and controls with text to avoid clipping larger UI fonts.
    pub fn scale(&self) -> f32 {
        f32::from(self.ui_font_size) / 13. * f32::from(self.ui_scale) / 100.
    }

    fn validate(&self) -> Result<(), String> {
        if !valid_font_family(&self.ui_font_family) {
            return Err(i18n::t!("validation.font", key = "ui_font_family"));
        }
        if !UI_FONT_SIZES.contains(&self.ui_font_size) {
            return Err(i18n::t!(
                "validation.range",
                key = "ui_font_size",
                min = 10,
                max = 24
            ));
        }
        if !UI_SCALES.contains(&self.ui_scale) {
            return Err(i18n::t!("validation.scale").into());
        }
        Ok(())
    }
}

fn deserialize_ui_font_size<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<u8, D::Error> {
    let value = u8::deserialize(deserializer)?;
    if UI_FONT_SIZES.contains(&value) {
        Ok(value)
    } else {
        Err(serde::de::Error::custom(i18n::t!(
            "validation.range",
            key = "ui_font_size",
            min = 10,
            max = 24
        )))
    }
}

fn deserialize_ui_scale<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<u16, D::Error> {
    let value = u16::deserialize(deserializer)?;
    if UI_SCALES.contains(&value) {
        Ok(value)
    } else {
        Err(serde::de::Error::custom(i18n::t!("validation.scale")))
    }
}

/// Document typography only; UI labels and search fields keep their UI font.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Typography {
    #[serde(deserialize_with = "deserialize_buffer_font_family")]
    pub buffer_font_family: String,
    #[serde(deserialize_with = "deserialize_font_size")]
    pub buffer_font_size: u8,
    /// `None` uses the platform monospace font for source, blocks and inline code.
    #[serde(deserialize_with = "deserialize_font_override")]
    pub code_font_family: Option<String>,
    #[serde(deserialize_with = "deserialize_font_size")]
    pub code_font_size: u8,
    #[serde(deserialize_with = "deserialize_font_override")]
    pub mermaid_font_family: Option<String>,
    #[serde(deserialize_with = "deserialize_font_override")]
    pub svg_font_family: Option<String>,
    #[serde(deserialize_with = "deserialize_font_override")]
    pub pdf_font_family: Option<String>,
    /// Resolved theme geometry, never serialized as editor preferences.
    #[serde(skip)]
    pub document: theme::DocumentStyle,
}

pub const DEFAULT_LINE_HEIGHT: u8 = theme::DocumentStyle::DEFAULT.line_height;
pub const FONT_SIZES: std::ops::RangeInclusive<u8> = 10..=48;
pub const LINE_HEIGHTS: std::ops::RangeInclusive<u8> = 16..=96;

impl Default for Typography {
    fn default() -> Self {
        Self {
            buffer_font_family: match (std::env::consts::OS, Language::System.resolve()) {
                ("macos", Locale::SimplifiedChinese) => "PingFang SC",
                ("windows", Locale::SimplifiedChinese) => "Microsoft YaHei",
                (_, Locale::SimplifiedChinese) => "Noto Sans CJK SC",
                ("macos", _) => ".SystemUIFont",
                ("windows", _) => "Segoe UI",
                _ => "Noto Sans",
            }
            .into(),
            buffer_font_size: 16,
            code_font_family: None,
            code_font_size: 14,
            mermaid_font_family: None,
            svg_font_family: None,
            pdf_font_family: None,
            document: Default::default(),
        }
    }
}

impl Typography {
    pub fn code_family(&self) -> &str {
        self.code_font_family
            .as_deref()
            .unwrap_or(if cfg!(target_os = "macos") {
                "Menlo"
            } else if cfg!(target_os = "windows") {
                "Consolas"
            } else {
                "DejaVu Sans Mono"
            })
    }

    pub fn mermaid_family(&self) -> &str {
        self.mermaid_font_family
            .as_deref()
            .unwrap_or(&self.buffer_font_family)
    }

    pub fn svg_family(&self) -> &str {
        self.svg_font_family
            .as_deref()
            .unwrap_or(&self.buffer_font_family)
    }

    pub fn pdf_family(&self) -> &str {
        self.pdf_font_family
            .as_deref()
            .unwrap_or(&self.buffer_font_family)
    }

    pub fn font_size(&self, code: bool, heading: u8) -> f32 {
        if code {
            f32::from(self.code_font_size)
        } else {
            f32::from(self.buffer_font_size)
                * match heading {
                    1 => 2.,
                    2 => 1.8,
                    3 => 1.6,
                    4 => 1.4,
                    5 => 1.2,
                    6 => 1.,
                    _ => 1.,
                }
        }
    }

    pub fn minimum_row_height(&self, code: bool, heading: u8) -> f32 {
        let style = &self.document;
        let minimum = if code {
            style.code_line_height
        } else if heading > 0 {
            style.heading_line_height.unwrap_or(style.line_height)
        } else {
            style.line_height
        };
        f32::from(minimum)
    }

    fn validate(&self) -> Result<(), String> {
        for (key, value) in [
            ("buffer_font_family", self.buffer_font_family.as_str()),
            ("code_font_family", self.code_family()),
            ("mermaid_font_family", self.mermaid_family()),
            ("svg_font_family", self.svg_family()),
            ("pdf_font_family", self.pdf_family()),
        ] {
            if !valid_font_family(value) {
                return Err(i18n::t!("validation.font", key = key));
            }
        }
        for (key, value) in [
            ("buffer_font_size", self.buffer_font_size),
            ("code_font_size", self.code_font_size),
        ] {
            if !FONT_SIZES.contains(&value) {
                return Err(i18n::t!("validation.range", key = key, min = 10, max = 48));
            }
        }
        Ok(())
    }
}

impl Settings {
    fn apply_theme(&self, cx: &mut App) {
        theme::configure(
            &self.theme_family,
            self.theme.into(),
            &self.theme_overrides,
            cx,
        );
    }

    pub fn theme_style_override(&mut self, name: &str) -> &mut theme::DocumentStyleOverride {
        &mut self
            .theme_overrides
            .entry(name.into())
            .or_default()
            .markdown
    }

    pub fn resolved_typography(&self, theme: &theme::Theme) -> Typography {
        Typography {
            document: theme.markdown,
            ..self.typography.clone()
        }
    }
}

fn valid_font_family(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 128 && !value.chars().any(char::is_control)
}

fn deserialize_font_override<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    let value = Option::<String>::deserialize(deserializer)?;
    if value
        .as_deref()
        .is_some_and(|name| !valid_font_family(name))
    {
        return Err(serde::de::Error::custom(i18n::t!(
            "validation.invalid_font"
        )));
    }
    Ok(value)
}

// Earlier builds saved the automatic body font as null. Treat it like an
// omitted key, but keep serializing the resolved family as a string.
fn deserialize_buffer_font_family<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<String, D::Error> {
    Ok(deserialize_font_override(deserializer)?
        .unwrap_or_else(|| Typography::default().buffer_font_family))
}

fn deserialize_font_family<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<String, D::Error> {
    let value = String::deserialize(deserializer)?;
    if valid_font_family(&value) {
        Ok(value)
    } else {
        Err(serde::de::Error::custom(i18n::t!(
            "validation.invalid_font"
        )))
    }
}

fn deserialize_font_size<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<u8, D::Error> {
    let value = u8::deserialize(deserializer)?;
    if FONT_SIZES.contains(&value) {
        Ok(value)
    } else {
        Err(serde::de::Error::custom(i18n::t!(
            "validation.range",
            key = "font_size",
            min = 10,
            max = 48
        )))
    }
}

pub const TAB_SIZES: std::ops::RangeInclusive<u8> = 1..=8;
pub const SECTION_NUMBER_DEPTHS: std::ops::RangeInclusive<u8> = 1..=6;
pub const DEFAULT_MARKDOWN_CONTENT_WIDTH: u16 = 900;
pub const MARKDOWN_CONTENT_WIDTHS: std::ops::RangeInclusive<u16> = 320..=3840;

fn deserialize_cursor_trail_strength<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<f32, D::Error> {
    let value = f32::deserialize(deserializer)?;
    if (0.0..=1.0).contains(&value) {
        Ok(value)
    } else {
        Err(serde::de::Error::custom(i18n::t!("validation.trail")))
    }
}

fn deserialize_tab_size<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u8, D::Error> {
    let value = u8::deserialize(deserializer)?;
    if TAB_SIZES.contains(&value) {
        Ok(value)
    } else {
        Err(serde::de::Error::custom(i18n::t!(
            "validation.range",
            key = "tab_size",
            min = 1,
            max = 8
        )))
    }
}

fn validate_section_number_depth(value: u8) -> Result<(), String> {
    if SECTION_NUMBER_DEPTHS.contains(&value) {
        Ok(())
    } else {
        Err(i18n::t!(
            "validation.range",
            key = "section_number_depth",
            min = SECTION_NUMBER_DEPTHS.start(),
            max = SECTION_NUMBER_DEPTHS.end()
        ))
    }
}

fn deserialize_section_number_depth<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<u8, D::Error> {
    let value = u8::deserialize(deserializer)?;
    validate_section_number_depth(value).map_err(serde::de::Error::custom)?;
    Ok(value)
}

fn validate_markdown_content_width(value: Option<u16>) -> Result<(), String> {
    if value.is_none_or(|width| MARKDOWN_CONTENT_WIDTHS.contains(&width)) {
        Ok(())
    } else {
        Err(i18n::t!(
            "validation.range",
            key = "markdown_content_width",
            min = MARKDOWN_CONTENT_WIDTHS.start(),
            max = MARKDOWN_CONTENT_WIDTHS.end()
        ))
    }
}

fn deserialize_markdown_content_width<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<u16>, D::Error> {
    let value = Option::<u16>::deserialize(deserializer)?;
    validate_markdown_content_width(value).map_err(serde::de::Error::custom)?;
    Ok(value)
}

pub struct SettingsStore {
    value: Settings,
    path: Option<PathBuf>,
    error: Option<String>,
}
impl Global for SettingsStore {}

pub fn config_path() -> Option<PathBuf> {
    let base = if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
    };
    base.map(|base| base.join(release_channel::DIRECTORY).join("settings.json"))
}

/// Use the same location for startup discovery and the settings window, even
/// when the application was initialized with an explicit settings path.
pub fn themes_directory(cx: &App) -> Option<PathBuf> {
    theme_folder_for(cx.try_global::<SettingsStore>()?.path.as_deref()?)
}

fn theme_folder_for(settings_path: &Path) -> Option<PathBuf> {
    Some(settings_path.parent()?.join("themes"))
}

fn load(path: &Path) -> Result<Settings, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let mut json: serde_json::Value =
                serde_json::from_str(&text).map_err(|error| error.to_string())?;
            migrate_theme_names(&mut json);
            migrate_theme_spacing(&mut json)?;
            let value: Settings =
                serde_json::from_value(json).map_err(|error| error.to_string())?;
            for overrides in value.theme_overrides.values() {
                overrides.validate()?;
            }
            Ok(value)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(error) => Err(error.to_string()),
    }
}

/// Preserve the renamed theme's customizations; an explicit new name wins.
/// Removed Note Light overrides remain stored but do not alter One Light.
fn migrate_theme_names(json: &mut serde_json::Value) {
    if let Some(overrides) = json
        .get_mut("theme_overrides")
        .and_then(|value| value.as_object_mut())
        && let Some(legacy) = overrides.remove("GitHub Markdown")
    {
        overrides.entry("One Light").or_insert(legacy);
    }
}

/// Old global spacing applies to the original One pair. Explicit named overrides win.
/// Migration is in-memory until the next successful atomic settings save.
fn migrate_theme_spacing(json: &mut serde_json::Value) -> Result<(), String> {
    let Some(root) = json.as_object_mut() else {
        return Ok(());
    };
    let mut legacy = serde_json::Map::new();
    for key in [
        "line_height",
        "code_line_height",
        "heading_line_height",
        "list_line_height",
        "quote_line_height",
        "table_line_height",
    ] {
        if let Some(value) = root.remove(key) {
            legacy.insert(key.into(), value);
        }
    }
    if legacy.is_empty() {
        return Ok(());
    }
    serde_json::from_value::<theme::DocumentStyleOverride>(legacy.clone().into())
        .map_err(|error| error.to_string())?;
    let overrides = root
        .entry("theme_overrides")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .ok_or_else(|| i18n::t!("validation.object", key = "theme_overrides"))?;
    for name in [theme::DARK_NAME, theme::LIGHT_NAME] {
        let theme = overrides
            .entry(name)
            .or_insert_with(|| serde_json::json!({}))
            .as_object_mut()
            .ok_or_else(|| i18n::t!("validation.object", key = "theme override"))?;
        let markdown = theme
            .entry("markdown")
            .or_insert_with(|| serde_json::json!({}))
            .as_object_mut()
            .ok_or_else(|| i18n::t!("validation.object", key = "markdown"))?;
        for (key, value) in &legacy {
            markdown.entry(key.clone()).or_insert_with(|| value.clone());
        }
    }
    Ok(())
}

fn save(path: &Path, value: &Settings) -> Result<(), String> {
    value.typography.validate()?;
    value.interface.validate()?;
    value.math_prediction.validate()?;
    validate_vim_insert_exit(&value.vim_insert_exit)?;
    shortcuts::validate(&value.key_bindings)?;
    validate_section_number_depth(value.section_number_depth)?;
    validate_markdown_content_width(value.markdown_content_width)?;
    units::validate(&value.unit_rules)?;
    if !(0.0..=1.0).contains(&value.cursor_trail_strength) {
        return Err(i18n::t!("validation.trail").into());
    }
    for overrides in value.theme_overrides.values() {
        overrides.validate()?;
    }
    // UI/programmatic edits must obey the same rule as deserialized files.
    if !TAB_SIZES.contains(&value.tab_size) {
        return Err(i18n::t!(
            "validation.range",
            key = "tab_size",
            min = 1,
            max = 8
        ));
    }
    let save = || -> Result<(), Box<dyn std::error::Error>> {
        let parent = path.parent().ok_or("settings path has no parent")?;
        std::fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        use std::io::Write;
        writeln!(file, "{}", serde_json::to_string_pretty(value)?)?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    };
    save().map_err(|error| error.to_string())
}

pub fn init(cx: &mut App) {
    initialize(config_path(), cx);
}

/// Initialize an explicitly chosen settings file without changing process-wide
/// environment variables. Also lets integration tests use isolated storage.
pub fn init_at(path: PathBuf, cx: &mut App) {
    initialize(Some(path), cx);
}

fn initialize(path: Option<PathBuf>, cx: &mut App) {
    let result = path
        .as_deref()
        .ok_or_else(|| i18n::t!("validation.config_directory").into())
        .and_then(load);
    let (value, error) = match result {
        Ok(value) => (value, None),
        Err(error) => (Settings::default(), Some(error)),
    };
    let directory = path.as_deref().and_then(theme_folder_for);
    theme::load_families(directory.as_deref(), cx);
    value.apply_theme(cx);
    i18n::set_language(value.language);
    cx.set_global(SettingsStore { value, path, error });
    shortcuts::sync(cx);
}

pub fn defaults() -> &'static Settings {
    static DEFAULTS: std::sync::LazyLock<Settings> = std::sync::LazyLock::new(Settings::default);
    &DEFAULTS
}

pub fn get(cx: &App) -> &Settings {
    cx.try_global::<SettingsStore>()
        .map(|store| &store.value)
        .unwrap_or_else(|| defaults())
}

pub fn error(cx: &App) -> Option<&str> {
    cx.try_global::<SettingsStore>()
        .and_then(|store| store.error.as_deref())
}

pub fn locale(cx: &App) -> Locale {
    get(cx).language.resolve()
}

pub fn update(cx: &mut App, change: impl FnOnce(&mut Settings)) {
    let Some(store) = cx.try_global::<SettingsStore>() else {
        return;
    };
    let path = store.path.clone();
    // Reload before each edit to preserve external edits and never overwrite
    // malformed settings with defaults.
    let result = path
        .as_deref()
        .ok_or_else(|| i18n::t!("validation.config_directory").into())
        .and_then(|path| {
            let mut value = load(path)?;
            change(&mut value);
            save(path, &value)?;
            Ok(value)
        });
    match result {
        Ok(value) => {
            if value.theme != store.value.theme
                || value.theme_family != store.value.theme_family
                || value.theme_overrides != store.value.theme_overrides
            {
                value.apply_theme(cx);
            }
            i18n::set_language(value.language);
            let store = cx.global_mut::<SettingsStore>();
            store.value = value;
            store.error = None;
            shortcuts::sync(cx);
        }
        Err(error) => cx.global_mut::<SettingsStore>().error = Some(error),
    }
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_source_defaults_to_auto_and_round_trips_independently_of_polling() {
        let mut settings: Settings = serde_json::from_str(r#"{"auto_update":false}"#).unwrap();
        assert_eq!(settings.update_source, UpdateSource::Auto);
        for (source, key) in [
            (UpdateSource::Auto, "auto"),
            (UpdateSource::GitHub, "github"),
            (UpdateSource::GitCode, "gitcode"),
        ] {
            settings.update_source = source;
            let json = serde_json::to_value(&settings).unwrap();
            assert_eq!(json["update_source"], key);
            let loaded: Settings = serde_json::from_value(json).unwrap();
            assert_eq!(loaded.update_source, source);
            assert!(!loaded.auto_update);
        }
        assert!(serde_json::from_str::<Settings>(r#"{"update_source":"other"}"#).is_err());
    }

    #[gpui::test]
    fn preview_edit_settings_have_independent_defaults_and_persist(cx: &mut gpui::TestAppContext) {
        use PreviewEditMode::{SourceAbove, SourceOnly};

        let defaults = serde_json::from_str::<Settings>("{}").unwrap().preview_edit;
        assert!(!defaults.triggers.caret);
        assert!(
            defaults.triggers.vim_i && defaults.triggers.enter && defaults.triggers.double_click
        );
        assert_eq!(defaults.modes.mermaid, SourceOnly);
        for mode in [
            defaults.modes.image,
            defaults.modes.formula,
            defaults.modes.drawing,
        ] {
            assert_eq!(mode, SourceAbove);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            r#"{"preview_edit":{"triggers":{"enter":false},"modes":{"formula":"source_only"}}}"#,
        )
        .unwrap();
        cx.update(|cx| {
            theme::init(cx);
            init_at(path.clone(), cx);
            let mut expected = defaults;
            expected.triggers.enter = false;
            expected.modes.formula = SourceOnly;
            assert_eq!(get(cx).preview_edit, expected);
            update(cx, |value| {
                value.preview_edit.triggers.caret = true;
                value.preview_edit.modes.mermaid = SourceAbove;
            });
            expected.triggers.caret = true;
            expected.modes.mermaid = SourceAbove;
            assert_eq!(load(&path).unwrap().preview_edit, expected);
        });
        assert!(
            serde_json::from_str::<Settings>(
                r#"{"preview_edit":{"modes":{"image":"not_a_mode"}}}"#
            )
            .is_err()
        );
    }

    #[gpui::test]
    fn vim_insert_exit_defaults_validation_and_persistence(cx: &mut gpui::TestAppContext) {
        assert_eq!(
            serde_json::from_str::<Settings>("{}")
                .unwrap()
                .vim_insert_exit,
            "j k"
        );
        for keys in ["j k", "j j", "k j", "ctrl-[", "j k l", ""] {
            let json = serde_json::json!({ "vim_insert_exit": keys });
            assert_eq!(
                serde_json::from_value::<Settings>(json)
                    .unwrap()
                    .vim_insert_exit,
                keys
            );
        }
        for keys in ["bad-key", "j k l m"] {
            let json = serde_json::json!({ "vim_insert_exit": keys });
            assert!(serde_json::from_value::<Settings>(json).is_err());
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            init_at(path.clone(), cx);
            for keys in ["j j", ""] {
                update(cx, |value| value.vim_insert_exit = keys.into());
                assert!(error(cx).is_none());
                assert_eq!(load(&path).unwrap().vim_insert_exit, keys);
            }
            let saved = std::fs::read_to_string(&path).unwrap();
            update(cx, |value| value.vim_insert_exit = "bad-key".into());
            assert!(error(cx).is_some());
            assert_eq!(get(cx).vim_insert_exit, "");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
        });
    }

    #[gpui::test]
    fn math_prediction_defaults_validation_and_persistence(cx: &mut gpui::TestAppContext) {
        let legacy: Settings = serde_json::from_str("{}").unwrap();
        assert!(legacy.math_prediction.enabled);
        assert_eq!(legacy.math_prediction.font_family, None);
        assert_eq!(legacy.math_prediction.font_size, 14);
        assert_eq!(legacy.math_prediction.color, None);
        let inherit: Settings = serde_json::from_str(
            r#"{"buffer_font_family":"Liberation Sans","math_prediction":{"font_family":null}}"#,
        )
        .unwrap();
        assert_eq!(inherit.math_prediction.font_family, None);
        let explicit: Settings =
            serde_json::from_str(r#"{"math_prediction":{"font_family":"DejaVu Sans"}}"#).unwrap();
        assert_eq!(
            explicit.math_prediction.font_family.as_deref(),
            Some("DejaVu Sans")
        );
        for json in [
            r#"{"math_prediction":{"font_size":9}}"#,
            r#"{"math_prediction":{"font_size":49}}"#,
            r#"{"math_prediction":{"font_family":""}}"#,
            r#"{"math_prediction":{"color":"red"}}"#,
            r##"{"math_prediction":{"color":"#zzzzzz"}}"##,
        ] {
            assert!(serde_json::from_str::<Settings>(json).is_err(), "{json}");
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            init_at(path.clone(), cx);
            update(cx, |value| {
                value.math_prediction = MathPrediction {
                    enabled: false,
                    font_family: Some("DejaVu Sans Mono".into()),
                    font_size: 24,
                    color: Some("#aAbBcC".into()),
                };
            });
            let saved = get(cx).clone();
            assert_eq!(saved.math_prediction.color_rgb(), Some(0xaabbcc));
            assert_eq!(load(&path).unwrap(), saved);
            let contents = std::fs::read_to_string(&path).unwrap();
            for edit in [
                |s: &mut Settings| s.math_prediction.font_size = 0,
                |s: &mut Settings| s.math_prediction.font_family = Some(String::new()),
                |s: &mut Settings| s.math_prediction.color = Some("invalid".into()),
            ] {
                update(cx, edit);
                assert!(error(cx).is_some());
                assert_eq!(get(cx), &saved);
                assert_eq!(std::fs::read_to_string(&path).unwrap(), contents);
            }
            update(cx, |value| value.math_prediction.font_family = None);
            assert!(error(cx).is_none());
            assert!(load(&path).unwrap().math_prediction.font_family.is_none());
            assert_eq!(get(cx).math_prediction.font_size, 24);
        });
    }

    #[test]
    fn language_defaults_and_round_trips_without_changing_other_settings() {
        let legacy: Settings = serde_json::from_str(r#"{"vim_mode":true}"#).unwrap();
        assert_eq!(legacy.language, Language::System);
        assert!(legacy.vim_mode);
        for language in [
            Language::System,
            Language::English,
            Language::SimplifiedChinese,
        ] {
            let value = Settings {
                language,
                ..legacy.clone()
            };
            let restored: Settings =
                serde_json::from_str(&serde_json::to_string(&value).unwrap()).unwrap();
            assert_eq!(restored.language, language);
            assert!(restored.vim_mode);
        }
        assert!(serde_json::from_str::<Settings>(r#"{"language":"invalid"}"#).is_err());
    }

    #[gpui::test]
    fn language_changes_only_after_successful_save(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            init_at(path.clone(), cx);
            update(cx, |value| value.language = Language::English);
            assert_eq!(get(cx).language, Language::English);
            assert_eq!(locale(cx), Locale::English);
            assert_eq!(i18n::t!("welcome.start"), "Get started");
            assert_eq!(load(&path).unwrap().language, Language::English);
            std::fs::write(&path, "{invalid json").unwrap();
            update(cx, |value| value.language = Language::SimplifiedChinese);
            assert_eq!(get(cx).language, Language::English);
            assert!(error(cx).is_some());
            assert_eq!(i18n::t!("welcome.start"), "Get started");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "{invalid json");
        });
    }

    #[test]
    fn legacy_light_themes_migrate_to_one_light() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for old in ["github_markdown", "light"] {
            std::fs::write(
                &path,
                serde_json::json!({
                    "theme": old,
                    "theme_overrides": {
                        "GitHub Markdown": {"markdown": {"quote_padding": 6}},
                        "Note Light": {"markdown": {"quote_padding": 9}}
                    }
                })
                .to_string(),
            )
            .unwrap();
            let value = load(&path).unwrap();
            assert_eq!(value.theme, Appearance::Light);
            assert_eq!(value.theme_family, "One");
            assert_eq!(
                value.theme_overrides["One Light"].markdown.quote_padding,
                Some(6)
            );
            assert!(value.theme_overrides.contains_key("Note Light"));
            assert_eq!(serde_json::to_value(value).unwrap()["theme"], "light");
        }
        let mut value = serde_json::json!({"theme_overrides": {
            "GitHub Markdown": {"accent": "#123456"},
            "One Light": {"accent": "#abcdef"}
        }});
        migrate_theme_names(&mut value);
        assert_eq!(value["theme_overrides"]["One Light"]["accent"], "#abcdef");
    }

    #[gpui::test]
    fn local_themes_are_isolated_from_settings_and_each_other(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let themes = dir.path().join("themes");
        std::fs::create_dir(&themes).unwrap();
        std::fs::write(
            &path,
            r##"{
            "theme_family":"竹", "theme":"dark", "vim_mode":true,
            "theme_overrides":{"竹 Dark":{"accent":"#112233"},"One Dark":{"background":"#111111"}}
        }"##,
        )
        .unwrap();
        for (name, content) in [
            (
                "a.json",
                r##"{"name":"竹","light":{},"dark":{"accent":"#778899","syntax":{"keyword":{"color":"#123456"}}}}"##,
            ),
            ("b.json", r#"{"name":"竹","light":{},"dark":{}}"#),
            (
                "shadow.json",
                r##"{"name":"One","light":{"text":"#abcdef"},"dark":{}}"##,
            ),
            ("bad.json", "{"),
            (
                "invalid.json",
                r#"{"name":"Bad","light":{"text":"bad"},"dark":{}}"#,
            ),
            (
                "layout.json",
                r#"{"name":"Spacing","light":{},"dark":{"markdown":{"quote_padding":255}}}"#,
            ),
            ("missing.json", r#"{"name":"Missing","light":{}}"#),
            ("ignore.txt", r#"{"name":"Ignored","light":{},"dark":{}}"#),
        ] {
            std::fs::write(themes.join(name), content).unwrap();
        }
        cx.update(|cx| {
            theme::init(cx);
            init_at(path.clone(), cx);
            assert!(error(cx).is_none() && get(cx).vim_mode);
            assert_eq!(
                theme::family_names(cx).collect::<Vec<_>>(),
                ["One", "Ayu", "Gruvbox", "竹"]
            );
            assert_eq!(theme::active_name(cx), "竹 Dark");
            assert_eq!(theme::theme(cx).accent, 0x112233);
            assert_eq!(theme::theme(cx).syntax.keyword, 0x123456);
            assert_eq!(theme::theme(cx).background, theme::DARK.background);
            update(cx, |value| {
                value.theme_overrides.remove("竹 Dark");
            });
            assert_eq!(theme::theme(cx).accent, 0x778899);
            update(cx, |value| value.theme_family = "Ayu".into());
            assert_eq!(theme::theme(cx).background, 0x0d1016);
            update(cx, |value| value.theme_family = "Missing".into());
            assert_eq!(theme::active_name(cx), "One Dark");
            assert_eq!(theme::theme(cx).background, 0x111111);
            assert_eq!(load(&path).unwrap().theme_family, "Missing");
            update(cx, |value| value.theme = Appearance::Light);
            assert!(theme::theme(cx) == *theme::LIGHT);
        });
    }

    #[gpui::test]
    fn github_is_default_without_replacing_explicit_theme_choices(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            assert_eq!(theme::active_name(cx), theme::LIGHT_NAME);
            theme::init(cx);
            assert_eq!(theme::mode(cx), theme::ThemeMode::Light);
            init_at(path.clone(), cx);
            assert_eq!(get(cx).theme, Appearance::Light);
            assert_eq!(theme::theme(cx).markdown.line_height, 24);
            for json in [
                "{}",
                r#"{"theme":"dark"}"#,
                r#"{"theme":"light"}"#,
                r#"{"theme":"system"}"#,
            ] {
                std::fs::write(&path, json).unwrap();
                init_at(path.clone(), cx);
                let expected: Settings = serde_json::from_str(json).unwrap();
                assert_eq!(get(cx).theme, expected.theme);
                assert_eq!(theme::mode(cx), expected.theme.into());
                update(cx, |value| value.cursor_blink = false);
                assert_eq!(load(&path).unwrap().theme, expected.theme);
            }
        });
    }

    #[gpui::test]
    fn updates_apply_after_save_and_leave_invalid_files_untouched(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            cx.set_global(SettingsStore {
                value: Settings::default(),
                path: Some(path.clone()),
                error: None,
            });
            update(cx, |value| value.theme = Appearance::Light);
            assert_eq!(get(cx).theme, Appearance::Light);
            assert_eq!(theme::mode(cx), theme::ThemeMode::Light);
            assert_eq!(load(&path).unwrap().theme, Appearance::Light);
            assert!(error(cx).is_none());

            std::fs::write(&path, "{broken").unwrap();
            update(cx, |value| value.theme = Appearance::Dark);
            assert!(error(cx).is_some());
            assert_eq!(get(cx).theme, Appearance::Light);
            assert_eq!(theme::mode(cx), theme::ThemeMode::Light);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "{broken");

            std::fs::write(&path, r#"{"future":42,"source_mode":true}"#).unwrap();
            update(cx, |value| value.theme = Appearance::System);
            assert!(error(cx).is_none());
            assert!(get(cx).source_mode);
            assert_eq!(get(cx).extra["future"], 42);
            assert_eq!(theme::mode(cx), theme::ThemeMode::System);
        });
    }

    #[test]
    fn panel_positions_default_validate_and_round_trip() {
        let defaults: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(defaults.project_panel.dock, PanelPosition::Left);
        assert_eq!(defaults.outline_panel.dock, PanelPosition::Left);
        assert_eq!(defaults.timeline_panel.dock, PanelPosition::Left);
        assert_eq!(defaults.search_panel.dock, PanelPosition::Left);
        let settings: Settings = serde_json::from_str(
            r#"{"project_panel":{"dock":"right","future":42},"outline_panel":{"dock":"left"},"search_panel":{"dock":"right"}}"#,
        )
        .unwrap();
        assert_eq!(settings.project_panel.dock, PanelPosition::Right);
        assert_eq!(settings.search_panel.dock, PanelPosition::Right);
        let encoded = serde_json::to_string(&settings).unwrap();
        assert_eq!(
            serde_json::from_str::<Settings>(&encoded).unwrap(),
            settings
        );
        assert_eq!(settings.project_panel.extra["future"], 42);
        for panel in ["outline_panel", "search_panel", "timeline_panel"] {
            assert!(
                serde_json::from_value::<Settings>(
                    serde_json::json!({(panel): {"dock": "bottom"}})
                )
                .is_err()
            );
        }
    }

    #[test]
    fn config_path_uses_build_channel() {
        if let Some(path) = config_path() {
            let directory = release_channel::DIRECTORY;
            assert!(path.ends_with(Path::new(directory).join("settings.json")));
        }
    }

    #[test]
    fn defaults_round_trip_and_preserve_unknown_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note/settings.json");
        assert_eq!(load(&path).unwrap(), Settings::default());
        let mut value: Settings = serde_json::from_str(r#"{"future":42}"#).unwrap();
        value.theme = Appearance::System;
        value.source_mode = true;
        save(&path, &value).unwrap();
        assert_eq!(load(&path).unwrap(), value);
        assert_eq!(load(&path).unwrap().extra["future"], 42);
    }

    #[test]
    fn malformed_settings_are_not_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, "{broken").unwrap();
        assert!(load(&path).is_err());
        assert!(serde_json::from_str::<Settings>(r#"{"theme":"unknown"}"#).is_err());
    }

    #[test]
    fn cursor_trail_strength_validates_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut value: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(value.cursor_trail_strength, 1.0);
        for strength in [0.0, 0.12345, 0.5, 1.0] {
            value.cursor_trail_strength = strength;
            save(&path, &value).unwrap();
            assert_eq!(load(&path).unwrap(), value);
        }
        let saved = std::fs::read(&path).unwrap();
        for strength in [-0.1, 1.1, f32::NAN, f32::INFINITY] {
            value.cursor_trail_strength = strength;
            assert!(save(&path, &value).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), saved);
        }
        for invalid in ["-0.1", "1.1", "null", "\"0.5\"", "true"] {
            assert!(
                serde_json::from_str::<Settings>(&format!(
                    r#"{{"cursor_trail_strength":{invalid}}}"#
                ))
                .is_err()
            );
        }
    }

    #[test]
    fn editor_defaults_remain_compatible_and_round_trip() {
        let old: Settings = serde_json::from_str(r#"{"source_mode":true}"#).unwrap();
        assert!(!old.vim_mode);
        assert_eq!(old.tab_size, 4);
        assert_eq!(old.code_indent_style, CodeIndentStyle::Space);
        assert!(old.cursor_blink && old.cursor_animation);
        assert!(old.toolbar_shortcut_hints);
        let value: Settings = serde_json::from_str(
            r#"{"vim_mode":true,"tab_size":8,"cursor_blink":false,"cursor_animation":false,"toolbar_shortcut_hints":false,"future":42}"#
        ).unwrap();
        assert!(!value.toolbar_shortcut_hints);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        save(&path, &value).unwrap();
        assert_eq!(load(&path).unwrap(), value);
    }

    #[test]
    fn code_indent_style_is_validated_and_persisted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for (style, unit) in [("space", "   "), ("tab", "\t")] {
            let value: Settings = serde_json::from_str(&format!(
                r#"{{"code_indent_style":"{style}","tab_size":3}}"#
            ))
            .unwrap();
            assert_eq!(value.code_indent_style.unit(value.tab_size.into()), unit);
            save(&path, &value).unwrap();
            assert_eq!(load(&path).unwrap(), value);
        }
        for invalid in [r#""invalid""#, "null", "true", "4"] {
            assert!(
                serde_json::from_str::<Settings>(&format!(r#"{{"code_indent_style":{invalid}}}"#))
                    .is_err()
            );
        }
    }

    #[test]
    fn code_defaults_to_monospace_while_diagrams_and_pdf_follow_prose() {
        let mut value: Settings =
            serde_json::from_str(r#"{"buffer_font_family":"First"}"#).unwrap();
        let t = &mut value.typography;
        let mono = match std::env::consts::OS {
            "macos" => "Menlo",
            "windows" => "Consolas",
            _ => "DejaVu Sans Mono",
        };
        assert!(t.code_font_family.is_none());
        assert_eq!(
            [
                t.code_family(),
                t.mermaid_family(),
                t.svg_family(),
                t.pdf_family()
            ],
            [mono, "First", "First", "First"]
        );
        t.code_font_family = Some("First".into());
        t.svg_font_family = Some("Vector".into());
        t.buffer_font_family = "Second".into();
        assert_eq!(
            [
                t.code_family(),
                t.mermaid_family(),
                t.svg_family(),
                t.pdf_family()
            ],
            ["First", "Second", "Vector", "Second"]
        );
        let mut json = serde_json::to_value(&value).unwrap();
        assert!(json["pdf_font_family"].is_null());
        assert_eq!(
            serde_json::from_value::<Settings>(json.clone()).unwrap(),
            value
        );
        json["code_font_family"] = serde_json::Value::Null;
        let restored: Settings = serde_json::from_value(json).unwrap();
        assert_eq!(restored.typography.code_family(), mono);
        assert_eq!(restored.typography.code_font_size, 14);
    }

    #[gpui::test]
    fn null_body_font_loads_as_default_and_saves_as_a_string(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let json = r#"{"buffer_font_family":null,"buffer_font_size":22,"future":42}"#;
        std::fs::write(&path, json).unwrap();
        cx.update(|cx| {
            theme::init(cx);
            init_at(path.clone(), cx);
            assert_eq!(error(cx), None);
            assert_eq!(get(cx).typography.buffer_font_size, 22);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), json);
            update(cx, |value| value.cursor_blink = false);
            assert_eq!(error(cx), None);
            let saved: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(
                saved["buffer_font_family"],
                Typography::default().buffer_font_family
            );
            assert_eq!(saved["future"], 42);
            assert!(!load(&path).unwrap().cursor_blink);
        });
    }

    #[test]
    fn typography_is_flat_compatible_validated_and_round_trips() {
        let old: Settings = serde_json::from_str(r#"{"theme":"light","future":42}"#).unwrap();
        assert_eq!(old.typography, Typography::default());
        let json = r#"{"buffer_font_family":"Noto Sans","buffer_font_size":24,"code_font_family":"Noto Sans Mono","code_font_size":20,"future":42}"#;
        let value: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(value.typography.buffer_font_size, 24);
        assert!(
            !serde_json::to_string(&value)
                .unwrap()
                .contains("\"line_height\"")
        );
        let output = serde_json::to_string(&value).unwrap();
        assert_eq!(output.matches("\"buffer_font_size\"").count(), 1);
        assert!(!output.contains("\"typography\""));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        save(&path, &value).unwrap();
        assert_eq!(load(&path).unwrap(), value);
        assert_eq!(load(&path).unwrap().extra["future"], 42);
        for (key, invalid) in [
            ("buffer_font_size", "9"),
            ("code_font_size", "49"),
            ("buffer_font_size", "16.5"),
            ("buffer_font_family", "\"  \""),
            ("code_font_family", "\"bad\\nfont\""),
            ("mermaid_font_family", "\"\""),
            ("svg_font_family", "\"bad\\nfont\""),
            ("pdf_font_family", "42"),
        ] {
            assert!(
                serde_json::from_str::<Settings>(&format!("{{\"{key}\":{invalid}}}")).is_err(),
                "{key}"
            );
        }
        let before = std::fs::read(&path).unwrap();
        let mut invalid = value.clone();
        invalid.typography.code_font_size = 255;
        assert!(save(&path, &invalid).is_err());
        assert_eq!(std::fs::read(path).unwrap(), before);
    }

    #[test]
    fn legacy_spacing_migrates_without_overwriting_named_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, r#"{"line_height":40,"code_line_height":24,"future":42,"theme_overrides":{"One Dark":{"markdown":{"line_height":44},"future_color":"kept"}}}"#).unwrap();
        let value = load(&path).unwrap();
        assert_eq!(
            value.theme_overrides[theme::DARK_NAME].markdown.line_height,
            Some(44)
        );
        assert_eq!(
            value.theme_overrides[theme::LIGHT_NAME]
                .markdown
                .line_height,
            Some(40)
        );
        assert_eq!(
            value.theme_overrides[theme::DARK_NAME]
                .markdown
                .code_line_height,
            Some(24)
        );
        save(&path, &value).unwrap();
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(json.get("line_height").is_none());
        assert_eq!(json["future"], 42);
        assert_eq!(json["theme_overrides"]["One Dark"]["future_color"], "kept");
        assert_eq!(load(&path).unwrap(), value);
    }

    #[gpui::test]
    fn theme_overrides_publish_only_after_valid_save(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            init_at(path.clone(), cx);
            update(cx, |value| {
                value.theme = Appearance::Dark;
                value.theme_style_override(theme::DARK_NAME).quote_padding = Some(4)
            });
            assert_eq!(theme::theme(cx).markdown.quote_padding, 4);
            let before = std::fs::read(&path).unwrap();
            update(cx, |value| {
                value
                    .theme_overrides
                    .get_mut(theme::DARK_NAME)
                    .unwrap()
                    .quote = Some("bad".into())
            });
            assert!(error(cx).is_some());
            assert_eq!(theme::theme(cx).quote, theme::DARK.quote);
            assert_eq!(std::fs::read(&path).unwrap(), before);
            update(cx, |value| value.theme = Appearance::Light);
            assert_eq!(
                theme::theme(cx).markdown.quote_padding,
                theme::LIGHT.markdown.quote_padding
            );
            update(cx, |value| {
                value.theme = Appearance::Dark;
                value.theme_overrides.clear();
            });
            assert_eq!(theme::theme(cx).markdown.quote_padding, 8);
        });
    }

    #[test]
    fn block_line_heights_validate_and_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for key in [
            "code_line_height",
            "heading_line_height",
            "list_line_height",
            "quote_line_height",
            "table_line_height",
        ] {
            for invalid in ["15", "97", "22.5", "\"22\""] {
                assert!(
                    serde_json::from_value::<Settings>(serde_json::json!({
                        "theme_overrides": {"One Dark": {"markdown": {
                            key: serde_json::from_str::<serde_json::Value>(invalid).unwrap()
                        }}}
                    }))
                    .is_err()
                );
            }
            let value: Settings = serde_json::from_value(serde_json::json!({
                "theme_overrides": {"One Dark": {"markdown": {key: 28}}}
            }))
            .unwrap();
            save(&path, &value).unwrap();
            assert_eq!(load(&path).unwrap(), value);
        }
        let mut value = Settings::default();
        value
            .theme_style_override(theme::DARK_NAME)
            .table_line_height = Some(0);
        assert!(save(&path, &value).is_err());
        value
            .theme_style_override(theme::DARK_NAME)
            .table_line_height = None;
        value.typography.document.heading_line_height = Some(44);
        assert_eq!(value.typography.minimum_row_height(false, 1), 44.);
        assert_eq!(value.typography.minimum_row_height(true, 1), 21.);
    }

    #[test]
    fn minimum_row_height_resolves_theme_and_heading_inheritance() {
        let typography = Typography::default();
        assert_eq!(typography.minimum_row_height(false, 0), 24.);
        assert_eq!(typography.minimum_row_height(false, 1), 24.);
        let sizes: Vec<_> = (1..=6)
            .map(|level| typography.font_size(false, level))
            .collect();
        assert_eq!(sizes, [32., 28.8, 25.6, 22.4, 19.2, 16.]);
        assert!(sizes.windows(2).all(|pair| pair[0] > pair[1]));
        assert_eq!(typography.minimum_row_height(true, 0), 21.);
        let mut typography = Typography {
            buffer_font_size: 48,
            ..typography
        };
        typography.document.line_height = 16;
        assert_eq!(typography.minimum_row_height(false, 1), 16.);
    }

    #[test]
    fn interface_defaults_validation_and_persistence() {
        let old: Settings = serde_json::from_str(r#"{"buffer_font_size":24}"#).unwrap();
        assert_eq!(old.interface, Interface::default());
        assert!(old.interface.card_layout);
        assert_eq!(old.interface.scale(), 1.);
        let mut value: Settings = serde_json::from_str(
            r#"{"ui_font_family":"DejaVu Sans","ui_font_size":20,"ui_scale":150,"card_layout":false,"future":42}"#,
        )
        .unwrap();
        assert!(!value.interface.card_layout);
        assert!((value.interface.scale() - 20. / 13. * 1.5).abs() < 0.0001);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        save(&path, &value).unwrap();
        assert_eq!(load(&path).unwrap(), value);
        assert_eq!(
            serde_json::to_string(&value)
                .unwrap()
                .matches("\"ui_scale\"")
                .count(),
            1
        );
        let before = std::fs::read(&path).unwrap();
        for (key, bad) in [
            ("ui_font_size", "9"),
            ("ui_font_size", "25"),
            ("ui_scale", "0"),
            ("ui_scale", "201"),
            ("ui_scale", "110"),
            ("ui_scale", "1.5"),
            ("ui_font_family", "\"\\n\""),
            ("card_layout", "\"false\""),
        ] {
            assert!(serde_json::from_str::<Settings>(&format!("{{\"{key}\":{bad}}}")).is_err());
        }
        value.interface.ui_scale = 0;
        assert!(save(&path, &value).is_err());
        assert_eq!(std::fs::read(path).unwrap(), before);
    }

    #[test]
    fn tab_width_validation_rejects_invalid_files_and_programmatic_edits() {
        for value in ["0", "9", "-1", "256", "2.5", "\"4\"", "null"] {
            assert!(
                serde_json::from_str::<Settings>(&format!("{{\"tab_size\":{value}}}")).is_err(),
                "{value}"
            );
        }
        for width in TAB_SIZES {
            assert_eq!(
                serde_json::from_str::<Settings>(&format!("{{\"tab_size\":{width}}}"))
                    .unwrap()
                    .tab_size,
                width
            );
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        save(&path, &Settings::default()).unwrap();
        let before = std::fs::read(&path).unwrap();
        let invalid = Settings {
            tab_size: 0,
            ..Default::default()
        };
        assert!(save(&path, &invalid).is_err());
        assert_eq!(std::fs::read(path).unwrap(), before);
    }

    #[test]
    fn section_number_depth_defaults_and_rejects_out_of_range_values() {
        assert_eq!(
            serde_json::from_str::<Settings>("{}")
                .unwrap()
                .section_number_depth,
            3
        );
        for depth in [0, 1, 6, 7] {
            let decoded =
                serde_json::from_str::<Settings>(&format!(r#"{{"section_number_depth":{depth}}}"#));
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("settings.json");
            let edited = Settings {
                section_number_depth: depth,
                ..Default::default()
            };
            let valid = (1..=6).contains(&depth);
            assert_eq!(decoded.is_ok(), valid);
            assert_eq!(save(&path, &edited).is_ok(), valid);
            if valid {
                assert_eq!(decoded.unwrap().section_number_depth, depth);
                assert_eq!(load(&path).unwrap().section_number_depth, depth);
            }
        }
    }

    #[test]
    fn markdown_content_width_defaults_to_fixed_and_null_follows_window() {
        let defaults: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(defaults.markdown_content_width, Some(900));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for width in [None, Some(320), Some(675), Some(3840)] {
            let value: Settings = serde_json::from_value(serde_json::json!({
                "markdown_content_width": width,
            }))
            .unwrap();
            assert_eq!(value.markdown_content_width, width);
            save(&path, &value).unwrap();
            assert_eq!(load(&path).unwrap().markdown_content_width, width);
        }
        for invalid in ["0", "319", "3841", "-1", "675.5", r#""675""#] {
            assert!(
                serde_json::from_str::<Settings>(&format!(
                    r#"{{"markdown_content_width":{invalid}}}"#
                ))
                .is_err(),
                "{invalid}"
            );
        }
        let before = std::fs::read(&path).unwrap();
        let invalid = Settings {
            markdown_content_width: Some(3841),
            ..Default::default()
        };
        assert!(save(&path, &invalid).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[gpui::test]
    fn rejected_width_does_not_publish_or_overwrite(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        cx.update(|cx| {
            theme::init(cx);
            init_at(path.clone(), cx);
            update(cx, |value| value.tab_size = 2);
            update(cx, |value| value.tab_size = 9);
            assert_eq!(get(cx).tab_size, 2);
            assert_eq!(load(&path).unwrap().tab_size, 2);
            assert!(error(cx).is_some());
            update(cx, |value| value.cursor_blink = false);
            assert!(error(cx).is_none());
            assert!(!get(cx).cursor_blink);
        });
    }
}
