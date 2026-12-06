use super::*;
use i18n::t;

/// Compact, borderless action rows and section rules follow Zed's welcome page.
pub(super) fn render(recent_folders: &[PathBuf], cx: &App, handler: &Handler) -> impl IntoElement {
    let theme = theme::theme(cx);
    let command = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl+"
    };
    page("welcome-page", theme).child(
        div()
            .min_h_full()
            .w_full()
            .max_w(ui::u(520.))
            .mx_auto()
            .p_6()
            .flex()
            .flex_col()
            .justify_center()
            .gap_6()
            .child(
                div()
                    .flex()
                    .justify_center()
                    .items_center()
                    .gap_4()
                    .py_4()
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_size(ui::u(18.)).child(t!("welcome.title")))
                            .child(
                                div()
                                    .text_size(ui::u(12.))
                                    .italic()
                                    .text_color(rgb(theme.muted))
                                    .child(t!("onboarding.subtitle")),
                            ),
                    ),
            )
            .child(
                section(t!("welcome.start"), theme)
                    .child(row(
                        "welcome-open-folder",
                        t!("welcome.open_folder"),
                        ui::Icon::FolderOpen,
                        Some(format!("{command}K  {command}O")),
                        Intent::OpenFolder,
                        handler,
                        theme,
                    ))
                    .child(row(
                        "welcome-open-file",
                        t!("welcome.open_file"),
                        ui::Icon::File,
                        Some(format!("{command}O")),
                        Intent::OpenFile,
                        handler,
                        theme,
                    ))
                    .child(row(
                        "welcome-new-file",
                        t!("welcome.new_file"),
                        ui::Icon::Plus,
                        Some(format!("{command}N")),
                        Intent::NewFile,
                        handler,
                        theme,
                    )),
            )
            .child(
                section(t!("welcome.recent"), theme)
                    .when(recent_folders.is_empty(), |section| {
                        section.child(
                            div()
                                .px_2()
                                .py_1()
                                .text_color(rgb(theme.muted))
                                .text_size(ui::u(12.))
                                .child(t!("welcome.no_recent")),
                        )
                    })
                    .children(
                        recent_folders
                            .iter()
                            .take(RECENT_FOLDER_LIMIT)
                            .enumerate()
                            .map(|(index, path)| {
                                let label = path
                                    .file_name()
                                    .map(|name| name.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| path.display().to_string());
                                let tooltip = path.display().to_string();
                                row(
                                    format!("welcome-recent-{index}"),
                                    label,
                                    ui::Icon::Folder,
                                    Some(format!("{command}{}", index + 1)),
                                    Intent::OpenRecent(path.clone()),
                                    handler,
                                    theme,
                                )
                                .tooltip(move |_, cx| {
                                    cx.new(|_| PathTooltip(tooltip.clone())).into()
                                })
                            }),
                    ),
            )
            .child(section(t!("welcome.configure"), theme).child(row(
                "welcome-settings",
                t!("welcome.settings"),
                ui::Icon::Settings,
                Some(format!("{command},")),
                Intent::OpenSettings,
                handler,
                theme,
            )))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .debug_selector(|| "welcome-onboarding-divider".into())
                            .w_full()
                            .h(px(1.))
                            .bg(rgb(theme.border)),
                    )
                    .child(
                        action(
                            "welcome-onboarding",
                            Intent::ReturnToOnboarding,
                            handler,
                            theme,
                        )
                        .justify_center()
                        .child(
                            div()
                                .debug_selector(|| "welcome-onboarding-label".into())
                                .child(t!("welcome.onboarding")),
                        ),
                    ),
            ),
    )
}

fn section(label: &'static str, theme: theme::Theme) -> Div {
    div().flex().flex_col().child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .mb_2()
            .child(
                div()
                    .text_size(ui::u(10.))
                    .text_color(rgb(theme.muted))
                    .child(label),
            )
            .child(div().flex_1().h(px(1.)).bg(rgb(theme.border))),
    )
}

fn row(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    icon: ui::Icon,
    shortcut: Option<String>,
    intent: Intent,
    handler: &Handler,
    theme: theme::Theme,
) -> Stateful<Div> {
    action(id, intent, handler, theme)
        .child(icon.element(rgb(theme.muted).into()))
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
        .children(shortcut.map(|shortcut| {
            div()
                .flex_none()
                .text_size(ui::u(11.))
                .text_color(rgb(theme.muted))
                .child(shortcut)
        }))
}

fn action(
    id: impl Into<SharedString>,
    intent: Intent,
    handler: &Handler,
    theme: theme::Theme,
) -> Stateful<Div> {
    let id = id.into();
    let click = handler.clone();
    let key = handler.clone();
    let click_intent = intent.clone();
    div()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .tab_index(0)
        .min_w_0()
        .min_h(ui::u(28.))
        .line_height(ui::u(20.))
        .px_2()
        .py_1()
        .flex()
        .items_center()
        .gap_2()
        .rounded(ui::u(3.))
        .cursor_pointer()
        .hover(move |style| style.bg(rgb(theme.hover)))
        .focus_visible(move |style| style.bg(rgb(theme.hover)))
        .on_click(move |_, window, cx| click(click_intent.clone(), window, cx))
        .on_key_down(move |event, window, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                key(intent.clone(), window, cx);
                cx.stop_propagation();
            }
        })
}

struct PathTooltip(String);

impl Render for PathTooltip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ui::configure(window, cx);
        let theme = theme::theme(cx);
        div()
            .max_w(window.viewport_size().width - px(16.))
            .px_2()
            .py_1()
            .bg(rgb(theme.menu))
            .text_color(rgb(theme.text))
            .font(ui::font(cx))
            .text_size(ui::u(12.))
            .child(self.0.clone())
    }
}
