use super::*;
use i18n::t;

/// Like Zed's onboarding: a bounded setup column, identity header, preferences
/// and an explicit finish action. Only Note's existing settings are offered.
pub(super) fn render(cx: &App, handler: &Handler, presentation: Presentation) -> impl IntoElement {
    let theme = theme::theme(cx);
    let preferences = settings::get(cx);
    let appearance = preferences.theme;
    let [one, ayu, gruvbox] = theme::builtin_names();
    page("onboarding-page", theme).child(
        div()
            .min_h_full()
            .w_full()
            .max_w(ui::u(720.))
            .mx_auto()
            .p_6()
            .flex()
            .flex_col()
            .justify_center()
            .gap_6()
            .child(
                div()
                    .debug_selector(|| "onboarding-header".into())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(heading(
                        t!("onboarding.title"),
                        t!("onboarding.subtitle"),
                        theme,
                        presentation,
                    )),
            )
            .child(
                div()
                    .border_t_1()
                    .border_color(rgb(theme.border))
                    .pt_6()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(t!("common.theme"))
                    .child(selector(
                        "onboarding-family-selector",
                        [
                            ("onboarding-one", one, one),
                            ("onboarding-ayu", ayu, ayu),
                            ("onboarding-gruvbox", gruvbox, gruvbox),
                        ],
                        preferences.theme_family.as_str(),
                        Intent::ThemeFamily,
                        handler,
                        theme,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(t!("settings.theme_mode"))
                    .child(selector(
                        "onboarding-theme-selector",
                        [
                            (
                                "onboarding-light",
                                t!("common.light"),
                                settings::Appearance::Light,
                            ),
                            (
                                "onboarding-dark",
                                t!("common.dark"),
                                settings::Appearance::Dark,
                            ),
                            (
                                "onboarding-system",
                                t!("common.system"),
                                settings::Appearance::System,
                            ),
                        ],
                        appearance,
                        Intent::Appearance,
                        handler,
                        theme,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(t!("language.title"))
                    .child(selector(
                        "onboarding-language-selector",
                        [
                            (
                                "onboarding-language-system",
                                t!("common.system"),
                                settings::Language::System,
                            ),
                            (
                                "onboarding-language-zh",
                                "简体中文",
                                settings::Language::SimplifiedChinese,
                            ),
                            (
                                "onboarding-language-en",
                                "English",
                                settings::Language::English,
                            ),
                        ],
                        preferences.language,
                        Intent::Language,
                        handler,
                        theme,
                    )),
            )
            .child(setting(
                t!("onboarding.cards"),
                t!("onboarding.cards_description"),
                "onboarding-card-layout",
                preferences.interface.card_layout,
                Intent::CardLayout(!preferences.interface.card_layout),
                handler,
                theme,
            ))
            .child(setting(
                t!("onboarding.vim"),
                t!("onboarding.vim_description"),
                "onboarding-vim-mode",
                preferences.vim_mode,
                Intent::VimMode(!preferences.vim_mode),
                handler,
                theme,
            ))
            .child(setting(
                t!("onboarding.cursor"),
                t!("onboarding.cursor_description"),
                "onboarding-cursor-animation",
                preferences.cursor_animation,
                Intent::CursorAnimation(!preferences.cursor_animation),
                handler,
                theme,
            ))
            .children(settings::error(cx).map(|error| {
                div()
                    .debug_selector(|| "onboarding-settings-error".into())
                    .child(t!("settings.save_failed", error = error))
            }))
            .child(
                div().flex().justify_center().child(
                    button(
                        "onboarding-finish",
                        t!("onboarding.finish"),
                        Intent::Finish,
                        handler,
                    )
                    .h(ui::u(36.))
                    .px_5()
                    .text_size(ui::u(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .justify_center()
                    .rounded(ui::u(6.))
                    .bg(rgb(theme.button))
                    .text_color(rgb(theme.text))
                    .hover(move |style| style.bg(rgb(theme.hover)))
                    .focus_visible(move |style| style.border_color(rgb(theme.accent))),
                ),
            ),
    )
}

/// Keep appearance and language choices visually identical, including focus
/// feedback and separators, without changing their independent settings.
fn selector<T: Copy + PartialEq<S>, S: Copy, const N: usize>(
    id: &'static str,
    options: [(&'static str, &'static str, T); N],
    selected: S,
    intent: fn(T) -> Intent,
    handler: &Handler,
    theme: theme::Theme,
) -> Div {
    div()
        .debug_selector(move || id.into())
        .flex()
        .flex_none()
        .border_1()
        .border_color(rgb(theme.border))
        .rounded(ui::u(4.))
        .overflow_hidden()
        .children(
            options
                .into_iter()
                .enumerate()
                .map(|(index, (id, label, value))| {
                    button(id, label, intent(value), handler)
                        .min_w(ui::u(60.))
                        .px_2()
                        .rounded_none()
                        .border_0()
                        .justify_center()
                        .text_size(ui::u(11.))
                        .when(index > 0, |button| {
                            button.border_l_1().border_color(rgb(theme.border))
                        })
                        .hover(move |style| style.bg(rgb(theme.hover)))
                        .focus_visible(move |style| {
                            style.bg(rgb(theme.hover)).border_color(rgb(theme.accent))
                        })
                        .when(value == selected, |button| {
                            button.bg(rgb(theme.button)).text_color(rgb(theme.accent))
                        })
                }),
        )
}

fn setting(
    title: &'static str,
    description: &'static str,
    id: &'static str,
    enabled: bool,
    intent: Intent,
    handler: &Handler,
    theme: theme::Theme,
) -> Div {
    let click = handler.clone();
    let key = handler.clone();
    let click_intent = intent.clone();
    let background = if enabled {
        Hsla::from(rgb(theme.accent)).opacity(0.3)
    } else {
        rgb(theme.button).into()
    };
    div()
        .debug_selector(move || format!("{id}-row"))
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .py_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2()
                .child(title)
                .child(
                    div()
                        .text_size(ui::u(12.))
                        .text_color(rgb(theme.muted))
                        .child(description),
                ),
        )
        .child(
            div()
                .id(id)
                .debug_selector(move || id.into())
                .tab_index(0)
                .flex_none()
                .p(px(1.))
                .border_2()
                .border_color(transparent_black())
                .rounded_full()
                .cursor_pointer()
                .focus_visible(move |style| style.border_color(rgb(theme.accent)))
                .on_click(move |_, window, cx| click(click_intent.clone(), window, cx))
                .on_key_down(move |event, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "space" | "enter") {
                        key(intent.clone(), window, cx);
                        cx.stop_propagation();
                    }
                })
                .child(
                    div()
                        .w(ui::u(32.))
                        .h(ui::u(20.))
                        .px(ui::u(2.))
                        .rounded_full()
                        .border_1()
                        .border_color(rgb(if enabled { theme.accent } else { theme.border }))
                        .bg(background)
                        .flex()
                        .items_center()
                        .when(enabled, |track| track.justify_end())
                        .child(
                            div()
                                .debug_selector(move || format!("{id}-thumb"))
                                .size(ui::u(12.))
                                .rounded_full()
                                .bg(rgb(theme.text))
                                .opacity(if enabled { 1. } else { 0.5 }),
                        ),
                ),
        )
}
