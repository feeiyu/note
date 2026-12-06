//! Sparse, theme-name-scoped refinements, following Zed's theme_overrides.
use crate::{DocumentStyleOverride, Theme};
use serde::{Deserialize, Serialize};

// Keep token names identical to Theme's semantic roles. RGB and RGBA remain
// distinct because existing painters use rgb() and rgba() respectively.
macro_rules! overrides {
    ($($rgb:ident),*; $($rgba:ident),*) => {
        #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(default)]
        pub struct ThemeOverride {
            pub markdown: DocumentStyleOverride,
            #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
            pub syntax: std::collections::BTreeMap<String, SyntaxOverride>,
            #[serde(skip_serializing_if = "Option::is_none")]
            pub diagram_accents: Option<[String; 8]>,
            #[serde(skip_serializing_if = "Option::is_none")]
            pub vim_yank_foreground: Option<String>,
            $(#[serde(skip_serializing_if = "Option::is_none")]
            pub $rgb: Option<String>,)*
            $(#[serde(skip_serializing_if = "Option::is_none")]
            pub $rgba: Option<String>,)*
            #[serde(flatten)]
            extra: serde_json::Map<String, serde_json::Value>,
        }
        impl ThemeOverride {
            pub fn validate(&self) -> Result<(), String> {
                self.markdown.validate()?;
                for value in self.syntax.values() {
                    if let Some(value) = &value.color { color(value, false)?; }
                }
                if let Some(accents) = &self.diagram_accents {
                    for value in accents { color(value, false)?; }
                }
                if let Some(value) = &self.vim_yank_foreground { color(value, false)?; }
                $(if let Some(value) = &self.$rgb { color(value, false)?; })*
                $(if let Some(value) = &self.$rgba { color(value, true)?; })*
                Ok(())
            }
            pub fn apply(&self, theme: &mut Theme) {
                self.markdown.apply(&mut theme.markdown);
                for (key, value) in &self.syntax {
                    if let Some(value) = value.color.as_ref().and_then(|v| color(v, false).ok()) {
                        apply_syntax(theme, key, value);
                    }
                }
                if let Some(accents) = &self.diagram_accents {
                    for (target, value) in theme.diagram_accents.iter_mut().zip(accents) {
                        if let Ok(value) = color(value, false) { *target = value; }
                    }
                }
                if let Some(value) = self.vim_yank_foreground.as_ref().and_then(|v| color(v, false).ok()) {
                    theme.vim_yank_foreground = Some(value);
                }
                $(if let Some(value) = self.$rgb.as_ref().and_then(|v| color(v, false).ok()) {
                    theme.$rgb = value;
                })*
                $(if let Some(value) = self.$rgba.as_ref().and_then(|v| color(v, true).ok()) {
                    theme.$rgba = value;
                })*
            }
        }
    };
}

overrides!(
    background, text, editor_text, muted, border, border_variant, panel_focused_border, panel,
    outline_background, outline_hover, outline_selected, workspace_background,
    title_bar, tab_bar, line_number, hover, accent, menu, menu_selected, button, button_hover,
    danger, danger_hover, on_danger, modal, table_header, table_body, table_border, table_alternate,
    quote, quote_border, warning, caution, tip, important, code_block, rule, caret;
    scrim, selection, scrollbar, vim_yank_background
);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyntaxOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

fn apply_syntax(theme: &mut Theme, key: &str, value: u32) {
    let target = match key {
        "heading" => &mut theme.syntax.heading,
        "bold" => &mut theme.syntax.bold,
        "italic" => &mut theme.syntax.italic,
        "string" => &mut theme.syntax.string,
        "keyword" => &mut theme.syntax.keyword,
        "function" => &mut theme.syntax.function,
        "type" => &mut theme.syntax.type_name,
        "operator" => &mut theme.syntax.operator,
        "property" => &mut theme.syntax.property,
        "constant" => &mut theme.syntax.constant,
        "punctuation" => &mut theme.syntax.punctuation,
        "comment.doc" => &mut theme.syntax.comment_doc,
        "number" => &mut theme.syntax.number,
        "comment" => &mut theme.syntax.comment,
        "inline_code_background" => &mut theme.syntax.inline_code_background,
        _ => return,
    };
    *target = value;
}

fn color(value: &str, alpha: bool) -> Result<u32, String> {
    let hex = value
        .strip_prefix('#')
        .ok_or(i18n::t!("validation.color_prefix"))?;
    if hex.len() != 6 && !(alpha && hex.len() == 8) {
        return Err(i18n::t!("validation.color_format").into());
    }
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(i18n::t!("validation.color").into());
    }
    let rgb = u32::from_str_radix(hex, 16).map_err(|_| i18n::t!("validation.color"))?;
    Ok(if alpha && hex.len() == 6 {
        (rgb << 8) | 255
    } else {
        rgb
    })
}
