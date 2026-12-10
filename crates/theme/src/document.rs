//! Theme-owned Markdown geometry. Missing overrides retain the base theme.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocumentStyle {
    pub line_height: u8,
    pub code_line_height: u8,
    pub heading_line_height: Option<u8>,
    pub list_line_height: Option<u8>,
    pub quote_line_height: Option<u8>,
    pub table_line_height: Option<u8>,
    pub quote_padding: u8,
    pub quote_border_width: u8,
    pub code_padding: u8,
    pub code_vertical_padding: u8,
    pub code_margin: u8,
    pub paragraph_margin: u8,
    pub heading_margin: u8,
    pub quote_margin: u8,
    pub quote_paragraph_margin: u8,
    pub table_margin: u8,
    pub mermaid_margin: u8,
    pub rule_margin: u8,
    pub formula_margin: u8,
    pub image_margin: u8,
}

pub const BLOCK_MARGIN_RANGE: std::ops::RangeInclusive<u8> = 0..=64;

impl DocumentStyle {
    pub const DEFAULT: Self = Self {
        // Both built-ins use One Light's line-height defaults.
        line_height: 24,
        code_line_height: 21,
        heading_line_height: None,
        list_line_height: None,
        quote_line_height: None,
        table_line_height: None,
        quote_padding: 8,
        quote_border_width: 3,
        code_padding: 12,
        code_vertical_padding: 12,
        // Both built-ins inherit the same block spacing.
        code_margin: 16,
        paragraph_margin: 12,
        heading_margin: 16,
        quote_margin: 12,
        quote_paragraph_margin: 12,
        table_margin: 20,
        mermaid_margin: 15,
        // A rule already occupies a full caret row; only add a small outer gap.
        rule_margin: 4,
        formula_margin: 16,
        image_margin: 12,
    };

    pub fn quote_indent(&self) -> f32 {
        f32::from(self.quote_border_width) + f32::from(self.quote_padding)
    }
}

impl Default for DocumentStyle {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DocumentStyleOverride {
    #[serde(deserialize_with = "height", skip_serializing_if = "Option::is_none")]
    pub line_height: Option<u8>,
    #[serde(deserialize_with = "height", skip_serializing_if = "Option::is_none")]
    pub code_line_height: Option<u8>,
    #[serde(deserialize_with = "height", skip_serializing_if = "Option::is_none")]
    pub heading_line_height: Option<u8>,
    #[serde(deserialize_with = "height", skip_serializing_if = "Option::is_none")]
    pub list_line_height: Option<u8>,
    #[serde(deserialize_with = "height", skip_serializing_if = "Option::is_none")]
    pub quote_line_height: Option<u8>,
    #[serde(deserialize_with = "height", skip_serializing_if = "Option::is_none")]
    pub table_line_height: Option<u8>,
    #[serde(deserialize_with = "padding", skip_serializing_if = "Option::is_none")]
    pub quote_padding: Option<u8>,
    #[serde(deserialize_with = "border", skip_serializing_if = "Option::is_none")]
    pub quote_border_width: Option<u8>,
    #[serde(deserialize_with = "padding", skip_serializing_if = "Option::is_none")]
    pub code_padding: Option<u8>,
    #[serde(deserialize_with = "padding", skip_serializing_if = "Option::is_none")]
    pub code_vertical_padding: Option<u8>,
    #[serde(
        deserialize_with = "block_margin",
        skip_serializing_if = "Option::is_none"
    )]
    pub code_margin: Option<u8>,
    #[serde(
        deserialize_with = "block_margin",
        skip_serializing_if = "Option::is_none"
    )]
    pub paragraph_margin: Option<u8>,
    #[serde(
        deserialize_with = "block_margin",
        skip_serializing_if = "Option::is_none"
    )]
    pub heading_margin: Option<u8>,
    #[serde(
        deserialize_with = "block_margin",
        skip_serializing_if = "Option::is_none"
    )]
    pub quote_margin: Option<u8>,
    #[serde(
        deserialize_with = "block_margin",
        skip_serializing_if = "Option::is_none"
    )]
    pub quote_paragraph_margin: Option<u8>,
    #[serde(
        deserialize_with = "block_margin",
        skip_serializing_if = "Option::is_none"
    )]
    pub table_margin: Option<u8>,
    #[serde(
        deserialize_with = "block_margin",
        skip_serializing_if = "Option::is_none"
    )]
    pub mermaid_margin: Option<u8>,
    #[serde(
        deserialize_with = "block_margin",
        skip_serializing_if = "Option::is_none"
    )]
    pub rule_margin: Option<u8>,
    #[serde(
        deserialize_with = "block_margin",
        skip_serializing_if = "Option::is_none"
    )]
    pub formula_margin: Option<u8>,
    #[serde(
        deserialize_with = "block_margin",
        skip_serializing_if = "Option::is_none"
    )]
    pub image_margin: Option<u8>,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

// One field map for measuring, applying, scaling and editing block margins.
macro_rules! block_margins {
    ($($kind:ident => $field:ident),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum BlockMargin { $($kind),+ }

        impl BlockMargin {
            pub const ALL: &'static [Self] = &[$(Self::$kind),+];

            pub fn key(self) -> &'static str {
                match self { $(Self::$kind => stringify!($field)),+ }
            }

            pub fn title_key(self) -> &'static str {
                match self { $(Self::$kind => concat!("settings.", stringify!($field))),+ }
            }

            pub fn get(self, style: &DocumentStyle) -> u8 {
                match self { $(Self::$kind => style.$field),+ }
            }

            pub fn set_override(self, style: &mut DocumentStyleOverride, value: Option<u8>) {
                match self { $(Self::$kind => style.$field = value),+ }
            }
        }

        impl DocumentStyle {
            pub fn scale_block_margins(&mut self, scale: impl Fn(u8) -> u8) {
                $(self.$field = scale(self.$field);)+
            }
        }

        impl DocumentStyleOverride {
            fn apply_block_margins(&self, style: &mut DocumentStyle) {
                $(if let Some(value) = self.$field { style.$field = value; })+
            }

            fn validate_block_margins(&self) -> Result<(), String> {
                $(validate(self.$field, *BLOCK_MARGIN_RANGE.start(), *BLOCK_MARGIN_RANGE.end())?;)+
                Ok(())
            }
        }
    };
}

block_margins!(
    Paragraph => paragraph_margin,
    Heading => heading_margin,
    Quote => quote_margin,
    QuoteParagraph => quote_paragraph_margin,
    Table => table_margin,
    Code => code_margin,
    Mermaid => mermaid_margin,
    Rule => rule_margin,
    Formula => formula_margin,
    Image => image_margin,
);

impl DocumentStyleOverride {
    pub fn apply(&self, style: &mut DocumentStyle) {
        macro_rules! apply {
            ($($field:ident),*) => { $(if let Some(value) = self.$field { style.$field = value; })* };
        }
        apply!(
            line_height,
            code_line_height,
            quote_padding,
            quote_border_width,
            code_padding,
            code_vertical_padding
        );
        self.apply_block_margins(style);
        macro_rules! apply_optional {
            ($($field:ident),*) => { $(if self.$field.is_some() { style.$field = self.$field; })* };
        }
        apply_optional!(
            heading_line_height,
            list_line_height,
            quote_line_height,
            table_line_height
        );
    }

    pub fn validate(&self) -> Result<(), String> {
        for value in [
            self.line_height,
            self.code_line_height,
            self.heading_line_height,
            self.list_line_height,
            self.quote_line_height,
            self.table_line_height,
        ] {
            validate(value, 16, 96)?;
        }
        validate(self.quote_padding, 0, 64)?;
        validate(self.code_padding, 0, 64)?;
        validate(self.code_vertical_padding, 0, 64)?;
        self.validate_block_margins()?;
        validate(self.quote_border_width, 1, 8)
    }
}

fn validate(value: Option<u8>, min: u8, max: u8) -> Result<(), String> {
    if value.is_some_and(|value| !(min..=max).contains(&value)) {
        Err(i18n::t!("validation.theme_range", min = min, max = max))
    } else {
        Ok(())
    }
}

fn read<'de, D: serde::Deserializer<'de>>(d: D, min: u8, max: u8) -> Result<Option<u8>, D::Error> {
    let value = Option::<u8>::deserialize(d)?;
    validate(value, min, max).map_err(serde::de::Error::custom)?;
    Ok(value)
}
fn height<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u8>, D::Error> {
    read(d, 16, 96)
}
fn padding<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u8>, D::Error> {
    read(d, 0, 64)
}
fn block_margin<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u8>, D::Error> {
    read(d, *BLOCK_MARGIN_RANGE.start(), *BLOCK_MARGIN_RANGE.end())
}
fn border<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u8>, D::Error> {
    read(d, 1, 8)
}
