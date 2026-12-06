//! Semantic UI and syntax palettes, separate from language analysis.
//! Like Zed, an application-global selection resolves to an active theme.
//! Switching colors refreshes windows, not buffers, parsers or undo histories.
use gpui::{App, Global, Window, WindowAppearance};
mod document;
mod github;
mod overrides;
mod paper;
pub use document::{BLOCK_MARGIN_RANGE, BlockMargin, DocumentStyle, DocumentStyleOverride};
pub use github::GITHUB_MARKDOWN;
pub use overrides::ThemeOverride;
pub use paper::on_paper;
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
    overrides: ThemeOverrides,
    dark: Theme,
    light: Theme,
}
impl Default for ThemeState {
    fn default() -> Self {
        Self {
            mode: ThemeMode::default(),
            overrides: ThemeOverrides::new(),
            dark: DARK,
            light: LIGHT,
        }
    }
}
impl Global for ThemeState {}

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
        return GITHUB_MARKDOWN;
    };
    if resolve(state.mode, cx.window_appearance()).is_dark {
        state.dark
    } else {
        state.light
    }
}

pub fn overridden(base: &Theme, overrides: &ThemeOverrides) -> Theme {
    let mut theme = *base;
    if let Some(value) = overrides.get(base.name) {
        value.apply(&mut theme);
    }
    theme
}

pub fn set_overrides(overrides: ThemeOverrides, cx: &mut App) {
    if cx.global::<ThemeState>().overrides != overrides {
        let state = cx.global_mut::<ThemeState>();
        state.dark = overridden(&DARK, &overrides);
        state.light = overridden(&LIGHT, &overrides);
        state.overrides = overrides;
        cx.refresh_windows();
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

pub fn resolve(mode: ThemeMode, system: WindowAppearance) -> &'static Theme {
    match mode {
        ThemeMode::Light => &LIGHT,
        ThemeMode::Dark => &DARK,
        ThemeMode::System => match system {
            WindowAppearance::Light | WindowAppearance::VibrantLight => &LIGHT,
            WindowAppearance::Dark | WindowAppearance::VibrantDark => &DARK,
        },
    }
}

pub fn by_name(name: &str) -> Option<&'static Theme> {
    [&DARK, &LIGHT].into_iter().find(|theme| theme.name == name)
}

/// RGB tokens. Names describe roles rather than colors so components do not
/// need light/dark branches. Scrim, selection and scrollbar are RGBA tokens.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub name: &'static str,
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

#[derive(Clone, Copy, PartialEq, Eq)]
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

// Zed assets/themes/one/one.json, revision
// a3f6ef252b6de19d22a1223952fc335253163642. See docs/themes.md for role mappings.
pub const DARK: Theme = Theme {
    name: "One Dark",
    markdown: DocumentStyle::DEFAULT,
    is_dark: true,
    diagram_accents: [
        0x74ade8, 0xbe5046, 0xbf956a, 0xb477cf, 0x6eb4bf, 0xd07277, 0xdec184, 0xa1c181,
    ],
    background: 0x282c33,
    text: 0xdce0e5,
    editor_text: 0xacb2be,
    muted: 0xa9afbc,
    border: 0x464b57,
    border_variant: 0x363c46,
    panel_focused_border: 0x74ade8,
    panel: 0x2f343e,
    outline_background: 0x2b3038,
    tab_bar: 0x2b3038,
    outline_hover: 0x363c46,
    outline_selected: 0x304056,
    workspace_background: 0x1e2229,
    title_bar: 0x3b414d,
    line_number: 0x4e5a5f,
    hover: 0x363c46,
    accent: 0x74ade8,
    menu: 0x2f343e,
    menu_selected: 0x454a56,
    button: 0x2e343e,
    button_hover: 0x363c46,
    danger: 0x4c2b2c,
    danger_hover: 0xd07277,
    on_danger: 0xdce0e5,
    modal: 0x2f343e,
    scrim: 0x00000088,
    table_header: 0x2f343e,
    table_body: 0x282c33,
    table_border: 0x464b57,
    table_alternate: 0x2c313a,
    quote: 0x2f343e,
    quote_border: 0x74ade8,
    warning: 0xdec184,
    caution: 0xd07277,
    tip: 0xa1c181,
    important: 0xb477cf,
    // Markdown blocks need separation from the surrounding editor surface.
    code_block: 0x1e2229,
    rule: 0x464b57,
    selection: 0x74ade83d,
    vim_yank_background: 0x74ade866,
    vim_yank_foreground: None,
    caret: 0x74ade8,
    scrollbar: 0xc8ccd44c,
    syntax: SyntaxTheme {
        heading: 0xd07277,
        bold: 0xbf956a,
        italic: 0x74ade8,
        string: 0xa1c181,
        keyword: 0xb477cf,
        function: 0x73ade9,
        type_name: 0x6eb4bf,
        operator: 0x6eb4bf,
        property: 0xd07277,
        constant: 0xdfc184,
        punctuation: 0xb2b9c6,
        comment_doc: 0x878e98,
        number: 0xbf956a,
        comment: 0x5d636f,
        inline_code_background: 0x2f343e,
    },
};

pub const LIGHT: Theme = GITHUB_MARKDOWN;

#[cfg(test)]
mod tests {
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
        let dark = super::overridden(&super::DARK, &overrides);
        assert_eq!(dark.vim_yank_background, 0xabcdef80);
        assert_eq!(dark.vim_yank_foreground, Some(0x123456));
        assert_eq!(dark.selection, super::DARK.selection);
        let light = super::overridden(&super::LIGHT, &overrides);
        assert_eq!(light.vim_yank_background, 0x112233ff);
        assert_eq!(light.vim_yank_foreground, None);
        let saved = serde_json::to_value(&overrides).unwrap();
        assert_eq!(saved["One Dark"]["vim_yank_foreground"], "#123456");
        assert_eq!(
            super::overridden(&super::DARK, &Default::default()).vim_yank_foreground,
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
        let base = &super::GITHUB_MARKDOWN;
        for appearance in [WindowAppearance::Dark, WindowAppearance::Light] {
            assert_eq!(resolve(ThemeMode::Light, appearance).name, base.name);
        }
        assert!(!base.is_dark);
        assert_eq!(base.background, 0xffffff);
        assert_eq!(base.editor_text, 0x1f2328);
        assert_eq!(base.accent, 0x0969da);
        assert_eq!(base.code_block, 0xf6f8fa);
        assert_eq!(base.markdown.line_height, 24);
        assert_eq!(base.markdown.code_line_height, 21);
        assert_eq!(
            super::by_name(base.name).unwrap().markdown.quote_padding,
            16
        );
        let overrides = serde_json::from_value(serde_json::json!({
            "One Light": {"markdown": {"quote_padding": 6}, "accent": "#123456"}
        }))
        .unwrap();
        let custom = super::overridden(base, &overrides);
        assert_eq!(custom.markdown.quote_padding, 6);
        assert_eq!(custom.accent, 0x123456);
        assert_eq!(custom.code_block, base.code_block);
        assert_eq!(super::overridden(&DARK, &overrides).accent, DARK.accent);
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
        let dark = super::overridden(&DARK, &overrides);
        assert_eq!(dark.quote, 0x123456);
        assert_eq!(dark.selection, 0xabcdef80);
        assert_eq!(dark.syntax.comment, 0xaabbcc);
        assert_eq!(dark.syntax.keyword, DARK.syntax.keyword);
        assert_eq!(dark.markdown.quote_indent(), 7.);
        assert_eq!(dark.markdown.line_height, DARK.markdown.line_height);
        assert_eq!(
            super::overridden(&LIGHT, &overrides).markdown.quote_padding,
            12
        );
        assert_eq!(
            super::overridden(&DARK, &Default::default()).quote,
            DARK.quote
        );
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
            let light = super::overridden(&LIGHT, &overrides);
            assert_eq!(light.markdown.code_padding, padding);
            assert_eq!(light.markdown.code_vertical_padding, vertical);
            assert_eq!(light.markdown.code_margin, margin);
            assert_eq!(super::overridden(&DARK, &overrides).markdown, DARK.markdown);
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
            super::overridden(&LIGHT, &horizontal_only)
                .markdown
                .code_vertical_padding,
            LIGHT.markdown.code_vertical_padding
        );
        assert_eq!(
            super::overridden(&LIGHT, &Default::default()).markdown,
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
                let light = super::overridden(&LIGHT, &overrides);
                assert_eq!(margin.get(&light.markdown), value);
                assert_eq!(super::overridden(&DARK, &overrides).markdown, DARK.markdown);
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
        let light = super::overridden(&LIGHT, &overrides);
        assert_eq!(light.panel_focused_border, 0x0088ff);
        assert_eq!(light.outline_selected, LIGHT.outline_selected);
        assert_eq!(light.accent, LIGHT.accent);
        assert_eq!(
            super::overridden(&DARK, &overrides).panel_focused_border,
            DARK.panel_focused_border
        );
        let invalid: super::ThemeOverride = serde_json::from_value(serde_json::json!({
            "panel_focused_border": "#notrgb"
        }))
        .unwrap();
        assert!(invalid.validate().is_err());
    }

    use super::{DARK, LIGHT, ThemeMode, resolve};
    use gpui::WindowAppearance;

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
            assert_eq!(resolve(ThemeMode::Dark, appearance).name, DARK.name);
            assert_eq!(resolve(ThemeMode::Light, appearance).name, LIGHT.name);
        }
        for appearance in [WindowAppearance::Light, WindowAppearance::VibrantLight] {
            assert_eq!(resolve(ThemeMode::System, appearance).name, LIGHT.name);
        }
        for appearance in [WindowAppearance::Dark, WindowAppearance::VibrantDark] {
            assert_eq!(resolve(ThemeMode::System, appearance).name, DARK.name);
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
        for t in [&DARK, &LIGHT, &super::GITHUB_MARKDOWN] {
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
                        t.name
                    );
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
        for theme in [
            &DARK,
            &LIGHT,
            resolve(ThemeMode::System, WindowAppearance::Dark),
            resolve(ThemeMode::System, WindowAppearance::Light),
        ] {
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
