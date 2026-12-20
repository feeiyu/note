//! Full-window entry pages. Workspace owns navigation and persistence; these
//! pages only present settings and emit user intent, never create editor tabs.
mod first_run;
mod welcome;

use gpui::{prelude::*, *};
use std::path::PathBuf;
use std::rc::Rc;

pub const RECENT_FOLDER_LIMIT: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    FirstRun,
    Welcome,
}

impl Page {
    pub fn for_workspace(completed: bool, has_documents: bool, has_folders: bool) -> Option<Self> {
        if !completed {
            Some(Self::FirstRun)
        } else if !has_documents && !has_folders {
            Some(Self::Welcome)
        } else {
            None
        }
    }
}

#[derive(Clone)]
pub enum Intent {
    Finish,
    ReturnToOnboarding,
    NewFile,
    OpenFile,
    OpenFolder,
    OpenRecent(PathBuf),
    OpenSettings,
    Language(settings::Language),
    ThemeFamily(&'static str),
    Appearance(settings::Appearance),
    CardLayout(bool),
    VimMode(bool),
    CursorAnimation(bool),
}

type Handler = Rc<dyn Fn(Intent, &mut Window, &mut App)>;

/// Layout feedback lets the workspace animate the actual icon, including
/// scrolling and UI scaling, rather than estimating its position.
#[derive(Clone, Default)]
pub struct Presentation {
    pub icon_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    pub exiting: bool,
}

pub fn render(
    page: Page,
    recent_folders: &[PathBuf],
    presentation: Presentation,
    cx: &App,
    on_intent: impl Fn(Intent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let handler: Handler = Rc::new(on_intent);
    match page {
        Page::FirstRun => first_run::render(cx, &handler, presentation).into_any_element(),
        Page::Welcome => welcome::render(recent_folders, cx, &handler).into_any_element(),
    }
}

fn heading(
    title: &'static str,
    subtitle: &'static str,
    theme: theme::Theme,
    presentation: Presentation,
) -> Div {
    div()
        .debug_selector(|| "onboarding-heading".into())
        .flex()
        .items_center()
        .gap_4()
        .child(
            div()
                .relative()
                .size(ui::u(44.))
                .flex_none()
                .child(
                    canvas(
                        move |bounds, _, _| presentation.icon_bounds.set(Some(bounds)),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                .child(
                    svg()
                        .path(ui::Icon::Note.path())
                        .size_full()
                        .opacity(if presentation.exiting { 0. } else { 1. })
                        .text_color(rgb(theme.text)),
                ),
        )
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_size(ui::u(18.)).child(title))
                .child(
                    div()
                        .text_size(ui::u(12.))
                        .italic()
                        .text_color(rgb(theme.muted))
                        .child(subtitle),
                ),
        )
}

/// Shared sizing and input handling; callers supply interaction colors once.
fn button(
    id: &'static str,
    label: &'static str,
    intent: Intent,
    handler: &Handler,
) -> Stateful<Div> {
    let click = handler.clone();
    let key = handler.clone();
    let click_intent = intent.clone();
    div()
        .id(id)
        .debug_selector(move || id.into())
        .tab_index(0)
        .h(ui::u(26.))
        .flex_none()
        .line_height(ui::u(20.))
        .text_size(ui::u(12.))
        .px_3()
        .rounded(ui::u(3.))
        .border_1()
        .border_color(transparent_black())
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .cursor_pointer()
        .on_click(move |_, window, cx| click(click_intent.clone(), window, cx))
        .on_key_down(move |event, window, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                key(intent.clone(), window, cx);
                cx.stop_propagation();
            }
        })
        .child(label)
}

fn page(id: &'static str, theme: theme::Theme) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .bg(rgb(theme.background))
        .on_key_down(|event, window, cx| {
            if event.keystroke.key == "tab" {
                if event.keystroke.modifiers.shift {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
                cx.stop_propagation();
            }
        })
}

#[cfg(test)]
mod tests {
    use super::Page;

    #[test]
    fn first_run_precedes_content_and_welcome_requires_an_empty_workspace() {
        for documents in [false, true] {
            for folders in [false, true] {
                assert_eq!(
                    Page::for_workspace(false, documents, folders),
                    Some(Page::FirstRun)
                );
                assert_eq!(
                    Page::for_workspace(true, documents, folders),
                    if documents || folders {
                        None
                    } else {
                        Some(Page::Welcome)
                    }
                );
            }
        }
    }
}
