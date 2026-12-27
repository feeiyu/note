//! Semantic UI and syntax palettes, separate from language analysis.
//! Like Zed, an application-global selection resolves to an active theme.
//! Switching colors refreshes windows, not buffers, parsers or undo histories.
use gpui::{App, Global, Window, WindowAppearance};
mod document;
mod overrides;
mod paper;
mod registry;
pub use document::{BLOCK_MARGIN_RANGE, BlockMargin, DocumentStyle, DocumentStyleOverride};
pub use overrides::ThemeOverride;
pub use paper::on_paper;
use registry::{BUILTINS, Family};
pub use registry::{DARK, LIGHT};
pub const LIGHT_NAME: &str = "One Light";
pub const DARK_NAME: &str = "One Dark";
pub type ThemeOverrides = std::collections::BTreeMap<String, ThemeOverride>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    #[default]
    Light,
    System,
}

struct ThemeState {
    mode: ThemeMode,
    families: Vec<Family>,
    active: Family,
}
impl Default for ThemeState {
    fn default() -> Self {
        Self {
            mode: ThemeMode::default(),
            families: BUILTINS.to_vec(),
            active: BUILTINS[0].clone(),
        }
    }
}
impl Global for ThemeState {}

impl ThemeState {
    fn base_family(&self, name: &str) -> &Family {
        self.families
            .iter()
            .find(|family| family.name == name)
            .unwrap_or(&BUILTINS[0])
    }
}

pub fn init(cx: &mut App) {
    cx.set_global(ThemeState::default());
}

pub fn mode(cx: &App) -> ThemeMode {
    cx.global::<ThemeState>().mode
}

pub fn set_mode(mode: ThemeMode, cx: &mut App) {
    if self::mode(cx) != mode {
        cx.global_mut::<ThemeState>().mode = mode;
        cx.refresh_windows();
    }
}

pub fn theme(cx: &App) -> Theme {
    let Some(state) = cx.try_global::<ThemeState>() else {
        return *LIGHT;
    };
    state.active.resolve(state.mode, cx.window_appearance())
}

/// The active variant's own typography, before user overrides are applied.
pub fn base_document_style(cx: &App) -> DocumentStyle {
    let Some(state) = cx.try_global::<ThemeState>() else {
        return LIGHT.markdown;
    };
    state
        .base_family(&state.active.name)
        .resolve(state.mode, cx.window_appearance())
        .markdown
}

pub fn active_name(cx: &App) -> String {
    let Some(state) = cx.try_global::<ThemeState>() else {
        return LIGHT_NAME.to_owned();
    };
    state.active.variant_name(theme(cx).is_dark)
}

pub fn family_names(cx: &App) -> impl Iterator<Item = &str> {
    let families = cx
        .try_global::<ThemeState>()
        .map_or(BUILTINS.as_slice(), |state| state.families.as_slice());
    families.iter().map(|family| family.name.as_str())
}

pub fn builtin_names() -> [&'static str; 3] {
    BUILTINS.each_ref().map(|family| family.name.as_str())
}

pub fn load_families(directory: Option<&std::path::Path>, cx: &mut App) {
    cx.global_mut::<ThemeState>().families = registry::catalog(directory);
}

pub fn configure(family: &str, mode: ThemeMode, overrides: &ThemeOverrides, cx: &mut App) {
    let state = cx.global_mut::<ThemeState>();
    state.active = state.base_family(family).overridden(overrides);
    state.mode = mode;
    cx.refresh_windows();
}

impl Family {
    fn resolve(&self, mode: ThemeMode, system: WindowAppearance) -> Theme {
        match mode {
            ThemeMode::Light => self.light,
            ThemeMode::Dark => self.dark,
            ThemeMode::System => match system {
                WindowAppearance::Light | WindowAppearance::VibrantLight => self.light,
                WindowAppearance::Dark | WindowAppearance::VibrantDark => self.dark,
            },
        }
    }
}

/// Keep the subscription attached to the window lifetime.
pub fn observe_system(window: &Window) {
    window
        .observe_window_appearance(|_, cx| {
            if mode(cx) == ThemeMode::System {
                cx.refresh_windows();
            }
        })
        .detach();
}

/// RGB tokens. Names describe roles rather than colors so components do not
/// need light/dark branches. Scrim, selection and scrollbar are RGBA tokens.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Theme {
    pub markdown: DocumentStyle,
    pub is_dark: bool,
    pub diagram_accents: [u32; 8],
    pub background: u32,
    pub text: u32,
    pub editor_text: u32,
    pub muted: u32,
    pub border: u32,
    pub border_variant: u32,
    pub panel_focused_border: u32,
    pub panel: u32,
    pub outline_background: u32,
    pub tab_bar: u32,
    pub outline_hover: u32,
    pub outline_selected: u32,
    pub workspace_background: u32,
    pub title_bar: u32,
    pub line_number: u32,
    pub hover: u32,
    pub accent: u32,
    pub menu: u32,
    pub menu_selected: u32,
    pub button: u32,
    pub button_hover: u32,
    pub danger: u32,
    pub danger_hover: u32,
    pub on_danger: u32,
    pub modal: u32,
    pub scrim: u32,
    pub table_header: u32,
    pub table_body: u32,
    pub table_border: u32,
    pub table_alternate: u32,
    pub quote: u32,
    pub quote_border: u32,
    pub warning: u32,
    pub caution: u32,
    pub tip: u32,
    pub important: u32,
    pub code_block: u32,
    pub rule: u32,
    pub selection: u32,
    /// RGBA flash after a Vim yank; foreground is an optional RGB override.
    pub vim_yank_background: u32,
    pub vim_yank_foreground: Option<u32>,
    pub caret: u32,
    pub scrollbar: u32,
    pub syntax: SyntaxTheme,
}

impl Theme {
    /// Tabs share the surrounding surfaces rather than duplicate palette
    /// entries that could diverge when switching themes.
    pub fn tab_background(&self, selected: bool) -> u32 {
        if selected {
            self.background
        } else {
            self.tab_bar
        }
    }

    /// Subtle when idle, accent-tinted when selected. Like Zed's selected
    /// button style, hovering the selected state darkens its own tint rather
    /// than replacing it with the unselected hover color.
    pub fn toggle_background(&self, selected: bool, hovered: bool) -> Option<gpui::Hsla> {
        match (selected, hovered) {
            (false, false) => None,
            (false, true) => Some(gpui::rgb(self.hover).into()),
            (true, _) => {
                let mut color: gpui::Hsla = gpui::rgb(self.accent).into();
                color.a = 0.15;
                if hovered {
                    color.l = (color.l - if self.is_dark { 0.2 } else { 0.05 }).max(0.);
                }
                Some(color)
            }
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct SyntaxTheme {
    pub heading: u32,
    pub bold: u32,
    pub italic: u32,
    pub string: u32,
    pub keyword: u32,
    pub function: u32,
    pub type_name: u32,
    pub operator: u32,
    pub property: u32,
    pub constant: u32,
    pub punctuation: u32,
    pub comment_doc: u32,
    pub number: u32,
    pub comment: u32,
    pub inline_code_background: u32,
}

#[cfg(test)]
mod tests {
    use super::{BUILTINS, DARK, LIGHT, ThemeMode};

    fn overridden(base: &super::Theme, overrides: &super::ThemeOverrides) -> super::Theme {
        let pair = BUILTINS[0].overridden(overrides);
        if base.is_dark { pair.dark } else { pair.light }
    }

    #[test]
    fn vim_yank_colors_are_independent_optional_and_validated() {
        for base in [&super::DARK, &super::LIGHT] {
            assert_eq!(base.vim_yank_foreground, None);
            assert_ne!(base.vim_yank_background & 0xff, 0);
        }
        let overrides: super::ThemeOverrides = serde_json::from_value(serde_json::json!({
            "One Dark": {
                "vim_yank_background": "#abcdef80",
                "vim_yank_foreground": "#123456"
            },
            "One Light": {
                "vim_yank_background": "#112233",
                "vim_yank_foreground": null
            }
        }))
        .unwrap();
        for value in overrides.values() {
            value.validate().unwrap();
        }
        let dark = overridden(&DARK, &overrides);
        assert_eq!(dark.vim_yank_background, 0xabcdef80);
        assert_eq!(dark.vim_yank_foreground, Some(0x123456));
        assert_eq!(dark.selection, super::DARK.selection);
        let light = overridden(&LIGHT, &overrides);
        assert_eq!(light.vim_yank_background, 0x112233ff);
        assert_eq!(light.vim_yank_foreground, None);
        let saved = serde_json::to_value(&overrides).unwrap();
        assert_eq!(saved["One Dark"]["vim_yank_foreground"], "#123456");
        assert_eq!(
            overridden(&DARK, &Default::default()).vim_yank_foreground,
            None
        );
        for value in [
            serde_json::json!({"vim_yank_background": "blue"}),
            serde_json::json!({"vim_yank_foreground": "#11223344"}),
            serde_json::json!({"vim_yank_foreground": "#gggggg"}),
        ] {
            let value: super::ThemeOverride = serde_json::from_value(value).unwrap();
            assert!(value.validate().is_err());
        }
    }

    #[test]
    fn github_markdown_is_an_independent_light_theme_with_sparse_overrides() {
        let base = &*LIGHT;
        for appearance in [WindowAppearance::Dark, WindowAppearance::Light] {
            assert!(BUILTINS[0].resolve(ThemeMode::Light, appearance) == *base);
        }
        assert!(!base.is_dark);
        assert_eq!(base.background, 0xffffff);
        assert_eq!(base.editor_text, 0x1f2328);
        assert_eq!(base.accent, 0x0969da);
        assert_eq!(base.code_block, 0xf6f8fa);
        assert_eq!(base.markdown.line_height, 24);
        assert_eq!(base.markdown.code_line_height, 21);
        assert_eq!(base.markdown.quote_padding, 16);
        let overrides = serde_json::from_value(serde_json::json!({
            "One Light": {"markdown": {"quote_padding": 6}, "accent": "#123456"}
        }))
        .unwrap();
        let custom = overridden(base, &overrides);
        assert_eq!(custom.markdown.quote_padding, 6);
        assert_eq!(custom.accent, 0x123456);
        assert_eq!(custom.code_block, base.code_block);
        assert_eq!(overridden(&DARK, &overrides).accent, DARK.accent);
    }

    #[test]
    fn sparse_named_overrides_preserve_base_and_reset_without_accumulating() {
        let overrides: super::ThemeOverrides = serde_json::from_value(serde_json::json!({
            "One Dark": {
                "quote": "#123456",
                "selection": "#abcdef80",
                "markdown": {"quote_padding": 4, "code_line_height": 24},
                "syntax": {"comment": {"color": "#aabbcc"}}
            },
            "One Light": {"markdown": {"quote_padding": 12}}
        }))
        .unwrap();
        for value in overrides.values() {
            value.validate().unwrap();
        }
        let dark = overridden(&DARK, &overrides);
        assert_eq!(dark.quote, 0x123456);
        assert_eq!(dark.selection, 0xabcdef80);
        assert_eq!(dark.syntax.comment, 0xaabbcc);
        assert_eq!(dark.syntax.keyword, DARK.syntax.keyword);
        assert_eq!(dark.markdown.quote_indent(), 7.);
        assert_eq!(dark.markdown.line_height, DARK.markdown.line_height);
        assert_eq!(overridden(&LIGHT, &overrides).markdown.quote_padding, 12);
        assert_eq!(overridden(&DARK, &Default::default()).quote, DARK.quote);
        assert_eq!(DARK.markdown.quote_padding, 8);
    }

    #[test]
    fn theme_override_geometry_and_colors_are_validated() {
        for value in [
            serde_json::json!({"markdown": {"quote_padding": 65}}),
            serde_json::json!({"markdown": {"quote_border_width": 0}}),
            serde_json::json!({"markdown": {"code_line_height": 15}}),
            serde_json::json!({"markdown": {"code_margin": 65}}),
            serde_json::json!({"markdown": {"code_margin": -1}}),
            serde_json::json!({"markdown": {"code_vertical_padding": 65}}),
            serde_json::json!({"markdown": {"code_vertical_padding": -1}}),
        ] {
            assert!(serde_json::from_value::<super::ThemeOverride>(value).is_err());
        }
        for value in ["red", "#gggggg", "#12345678", "#+12345"] {
            let overrides: super::ThemeOverride =
                serde_json::from_value(serde_json::json!({"quote": value})).unwrap();
            assert!(overrides.validate().is_err());
        }
    }

    #[test]
    fn code_padding_and_margin_are_independent_named_overrides() {
        for (padding, vertical, margin) in [(0, 0, 0), (6, 12, 0), (0, 6, 24), (64, 0, 64)] {
            let overrides: super::ThemeOverrides = serde_json::from_value(serde_json::json!({
                "One Light": { "markdown": { "code_padding": padding, "code_vertical_padding": vertical, "code_margin": margin } }
            }))
            .unwrap();
            overrides["One Light"].validate().unwrap();
            let light = overridden(&LIGHT, &overrides);
            assert_eq!(light.markdown.code_padding, padding);
            assert_eq!(light.markdown.code_vertical_padding, vertical);
            assert_eq!(light.markdown.code_margin, margin);
            assert_eq!(overridden(&DARK, &overrides).markdown, DARK.markdown);
            let saved = serde_json::to_value(&overrides).unwrap();
            assert_eq!(saved["One Light"]["markdown"]["code_margin"], margin);
            assert_eq!(
                saved["One Light"]["markdown"]["code_vertical_padding"],
                vertical
            );
        }
        let horizontal_only = serde_json::from_value(serde_json::json!({
            "One Light": { "markdown": { "code_padding": 0 } }
        }))
        .unwrap();
        assert_eq!(
            overridden(&LIGHT, &horizontal_only)
                .markdown
                .code_vertical_padding,
            LIGHT.markdown.code_vertical_padding
        );
        assert_eq!(
            overridden(&LIGHT, &Default::default()).markdown,
            LIGHT.markdown
        );
    }

    #[test]
    fn built_in_themes_share_line_heights_and_outer_block_spacing() {
        use super::BlockMargin;

        for style in [LIGHT.markdown, DARK.markdown] {
            assert_eq!((style.line_height, style.code_line_height), (24, 21));
            assert_eq!(
                [
                    style.heading_line_height,
                    style.list_line_height,
                    style.quote_line_height,
                    style.table_line_height,
                ],
                [None; 4],
            );
        }
        assert_eq!(LIGHT.markdown.code_margin, 16);
        for &margin in BlockMargin::ALL {
            assert_eq!(
                margin.get(&DARK.markdown),
                margin.get(&LIGHT.markdown),
                "{}",
                margin.key()
            );
        }
    }

    #[test]
    fn block_margins_are_sparse_validated_named_overrides() {
        use super::BlockMargin;

        for &margin in BlockMargin::ALL {
            for value in [0, 64] {
                let overrides: super::ThemeOverrides = serde_json::from_value(serde_json::json!({
                    "One Light": {"markdown": {(margin.key()): value}},
                    "One Dark": {"markdown": {(margin.key()): null}},
                }))
                .unwrap();
                let light = overridden(&LIGHT, &overrides);
                assert_eq!(margin.get(&light.markdown), value);
                assert_eq!(overridden(&DARK, &overrides).markdown, DARK.markdown);
                let saved = serde_json::to_value(&overrides).unwrap();
                assert_eq!(saved["One Light"]["markdown"][margin.key()], value);
                for &other in BlockMargin::ALL.iter().filter(|&&other| other != margin) {
                    assert_eq!(other.get(&light.markdown), other.get(&LIGHT.markdown));
                }
            }
            assert!(
                serde_json::from_value::<super::ThemeOverride>(serde_json::json!({
                    "markdown": {(margin.key()): 65}
                }))
                .is_err()
            );
            let mut overrides = super::DocumentStyleOverride::default();
            margin.set_override(&mut overrides, Some(65));
            assert!(overrides.validate().is_err());
        }
    }

    #[test]
    fn focused_panel_border_is_an_independent_named_theme_override() {
        let overrides: super::ThemeOverrides = serde_json::from_value(serde_json::json!({
            "One Light": {"panel_focused_border": "#0088ff"}
        }))
        .unwrap();
        overrides["One Light"].validate().unwrap();
        let light = overridden(&LIGHT, &overrides);
        assert_eq!(light.panel_focused_border, 0x0088ff);
        assert_eq!(light.outline_selected, LIGHT.outline_selected);
        assert_eq!(light.accent, LIGHT.accent);
        assert_eq!(
            overridden(&DARK, &overrides).panel_focused_border,
            DARK.panel_focused_border
        );
        let invalid: super::ThemeOverride = serde_json::from_value(serde_json::json!({
            "panel_focused_border": "#notrgb"
        }))
        .unwrap();
        assert!(invalid.validate().is_err());
    }

    use gpui::WindowAppearance;

    #[test]
    fn menu_hover_and_selection_are_distinct_in_every_palette() {
        for family in BUILTINS.iter() {
            for theme in [family.light, family.dark] {
                assert_ne!(theme.menu, theme.hover);
                assert_ne!(theme.menu, theme.menu_selected);
                assert_ne!(theme.hover, theme.menu_selected);
            }
        }
    }

    #[test]
    fn outline_states_are_distinct_in_both_themes() {
        for theme in [&DARK, &LIGHT] {
            assert_ne!(theme.outline_background, theme.outline_hover);
            assert_ne!(theme.outline_background, theme.outline_selected);
            assert_ne!(theme.outline_hover, theme.outline_selected);
        }
    }

    #[test]
    fn toggle_background_has_four_distinct_states_in_both_themes() {
        for theme in [&DARK, &LIGHT] {
            assert_eq!(theme.toggle_background(false, false), None);
            let idle_selected = theme.toggle_background(true, false).unwrap();
            let hover_selected = theme.toggle_background(true, true).unwrap();
            let hover = theme.toggle_background(false, true).unwrap();
            assert_ne!(idle_selected, hover_selected);
            assert_ne!(idle_selected, hover);
            assert_ne!(hover_selected, hover);
            assert_eq!(idle_selected.a, hover_selected.a);
            assert!(hover_selected.l < idle_selected.l);
        }
    }

    #[test]
    fn explicit_modes_ignore_system_and_system_includes_vibrant_variants() {
        for appearance in [
            WindowAppearance::Light,
            WindowAppearance::VibrantLight,
            WindowAppearance::Dark,
            WindowAppearance::VibrantDark,
        ] {
            for family in BUILTINS.iter() {
                assert!(family.resolve(ThemeMode::Dark, appearance) == family.dark);
                assert!(family.resolve(ThemeMode::Light, appearance) == family.light);
            }
        }
        for appearance in [WindowAppearance::Light, WindowAppearance::VibrantLight] {
            for family in BUILTINS.iter() {
                assert!(family.resolve(ThemeMode::System, appearance) == family.light);
            }
        }
        for appearance in [WindowAppearance::Dark, WindowAppearance::VibrantDark] {
            for family in BUILTINS.iter() {
                assert!(family.resolve(ThemeMode::System, appearance) == family.dark);
            }
        }
    }

    fn luminance(rgb: u32) -> f64 {
        let linear = |v: u32| {
            let v = f64::from(v & 255) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(rgb >> 16) + 0.7152 * linear(rgb >> 8) + 0.0722 * linear(rgb)
    }

    #[test]
    fn body_and_ui_text_have_readable_contrast_in_both_palettes() {
        for family in BUILTINS.iter() {
            for t in [family.light, family.dark] {
                for background in [
                    t.background,
                    t.outline_background,
                    t.outline_hover,
                    t.outline_selected,
                    t.workspace_background,
                    t.title_bar,
                    t.code_block,
                    t.table_body,
                    t.table_header,
                    t.quote,
                ] {
                    for text in [t.text, t.editor_text, t.muted] {
                        let a = luminance(text);
                        let b = luminance(background);
                        assert!(
                            (a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5,
                            "{}: {text:06x} on {background:06x}",
                            family.variant_name(t.is_dark)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn tabs_share_chrome_colors_in_explicit_and_system_modes() {
        // Preserve the title and card-gap colors from the 4803186 baseline.
        assert_eq!(DARK.title_bar, 0x3b414d);
        assert_eq!(DARK.workspace_background, 0x1e2229);
        assert_eq!(LIGHT.title_bar, 0xf6f8fa);
        assert_eq!(LIGHT.workspace_background, 0xf6f8fa);
        assert_eq!(LIGHT.tab_bar, 0xeaeef2);
        assert!(luminance(LIGHT.tab_bar) < luminance(LIGHT.title_bar));
        for theme in BUILTINS
            .iter()
            .flat_map(|family| [family.light, family.dark])
        {
            assert_eq!(theme.tab_background(true), theme.background);
            assert_eq!(theme.tab_background(false), theme.tab_bar);
            assert_ne!(theme.tab_bar, theme.background);
            assert_ne!(theme.background, theme.workspace_background);
        }
    }

    #[test]
    fn markdown_code_blocks_have_a_separate_background() {
        assert_eq!(DARK.code_block, 0x1e2229);
        for theme in [&DARK, &LIGHT] {
            assert!(luminance(theme.code_block) < luminance(theme.background));
            assert_ne!(theme.code_block, theme.quote);
        }
    }

    #[test]
    fn one_dark_editor_and_syntax_match_zed_including_comments_and_alpha() {
        assert_eq!(DARK.background, 0x282c33);
        assert_eq!(DARK.editor_text, 0xacb2be);
        assert_eq!(DARK.text, 0xdce0e5);
        assert_eq!(DARK.panel, 0x2f343e);
        assert_eq!(DARK.border, 0x464b57);
        assert_eq!(DARK.selection, 0x74ade83d);
        assert_eq!(DARK.scrollbar, 0xc8ccd44c);
        assert_eq!(DARK.caret, 0x74ade8);
        assert_eq!(DARK.syntax.keyword, 0xb477cf);
        assert_eq!(DARK.syntax.function, 0x73ade9);
        assert_eq!(DARK.syntax.type_name, 0x6eb4bf);
        assert_eq!(DARK.syntax.string, 0xa1c181);
        assert_eq!(DARK.syntax.number, 0xbf956a);
        // Fidelity to upstream intentionally takes precedence over raising
        // comment contrast to 4.5:1. Do not silently brighten this token.
        assert_eq!(DARK.syntax.comment, 0x5d636f);
        assert_eq!(DARK.syntax.comment_doc, 0x878e98);
    }
}
