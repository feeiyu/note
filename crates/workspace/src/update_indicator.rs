//! The title-bar update control follows Zed's `UpdateButton`: a passive progress
//! row becomes an outlined split button once the verified installer is ready.
use gpui::{prelude::*, *};

fn is_commit_url(url: &str) -> bool {
    url.strip_prefix("https://github.com/feeiyu/note/commit/")
        .is_some_and(|sha| sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()))
}

struct Release {
    version: String,
    english: Vec<editor::MarkdownLabel>,
    chinese: Vec<editor::MarkdownLabel>,
}

impl Release {
    fn new(version: String, body: &str) -> Self {
        // GitHub shows the English body below a collapsed Chinese translation.
        // Older releases have only a plain Markdown body.
        let (chinese, english) = body
            .trim_start()
            .strip_prefix("<details>")
            .and_then(|s| s.trim_start().strip_prefix("<summary>简体中文</summary>"))
            .and_then(|s| s.split_once("</details>"))
            .unwrap_or(("", body));
        let parse = |markdown: &str| {
            markdown
                .lines()
                .filter_map(|line| editor::MarkdownLabel::parse_line(line, is_commit_url))
                .collect()
        };
        Self {
            version,
            english: parse(english),
            chinese: parse(chinese),
        }
    }

    fn notes(&self, cx: &App) -> &[editor::MarkdownLabel] {
        if self.english.is_empty()
            || (settings::locale(cx) == i18n::Locale::SimplifiedChinese && !self.chinese.is_empty())
        {
            &self.chinese
        } else {
            &self.english
        }
    }
}

struct Ready {
    release: Release,
    install: Box<dyn FnOnce(&mut App)>,
    dismissed: bool,
}

struct Transfer {
    release: Release,
    progress: Progress,
}

enum Progress {
    Downloading(Option<u8>),
    Preparing,
}

#[derive(Default)]
pub struct UpdateIndicator {
    transfer: Option<Transfer>,
    ready: Option<Ready>,
}

pub(super) struct VisibilityChanged;
impl EventEmitter<VisibilityChanged> for UpdateIndicator {}

impl UpdateIndicator {
    pub(super) fn visible(&self) -> bool {
        self.transfer.is_some() || self.ready.as_ref().is_some_and(|r| !r.dismissed)
    }

    fn changed(&self, was_visible: bool, cx: &mut Context<Self>) {
        if self.visible() != was_visible {
            cx.emit(VisibilityChanged);
        }
        cx.notify();
    }

    pub fn downloading(&mut self, version: String, notes: &str, cx: &mut Context<Self>) {
        let visible = self.visible();
        self.transfer = Some(Transfer {
            release: Release::new(version, notes),
            progress: Progress::Downloading(None),
        });
        self.changed(visible, cx);
    }

    pub fn set_progress(&mut self, percent: u8, cx: &mut Context<Self>) {
        if let Some(transfer) = &mut self.transfer {
            transfer.progress = Progress::Downloading(Some(percent));
            // Only redraw the control and its live tooltip, not the editor.
            cx.notify();
        }
    }

    pub fn preparing(&mut self, cx: &mut Context<Self>) {
        if let Some(transfer) = &mut self.transfer {
            transfer.progress = Progress::Preparing;
            cx.notify();
        }
    }

    pub fn end_download(&mut self, cx: &mut Context<Self>) {
        let visible = self.visible();
        self.transfer = None;
        self.changed(visible, cx);
    }

    pub fn ready_version(&self) -> Option<&str> {
        self.ready.as_ref().map(|r| r.release.version.as_str())
    }

    pub fn offer(&mut self, install: impl FnOnce(&mut App) + 'static, cx: &mut Context<Self>) {
        let visible = self.visible();
        let Some(transfer) = self.transfer.take() else {
            return;
        };
        self.ready = Some(Ready {
            release: transfer.release,
            install: Box::new(install),
            dismissed: false,
        });
        self.changed(visible, cx);
    }

    pub(super) fn reveal(&mut self, cx: &mut Context<Self>) {
        let visible = self.visible();
        if let Some(ready) = &mut self.ready {
            ready.dismissed = false;
            self.changed(visible, cx);
        }
    }

    fn detail(&self, cx: &App) -> (String, &[editor::MarkdownLabel]) {
        if let Some(transfer) = &self.transfer {
            let version = &transfer.release.version;
            let status = match transfer.progress {
                Progress::Downloading(Some(percent)) => i18n::t!(
                    "update.download_progress",
                    version = version,
                    percent = percent
                ),
                _ => i18n::t!("update.target_version", version = version),
            };
            (status, transfer.release.notes(cx))
        } else if let Some(ready) = &self.ready {
            (
                i18n::t!("update.ready", version = ready.release.version),
                ready.release.notes(cx),
            )
        } else {
            (String::new(), &[])
        }
    }
}

struct Detail(Entity<UpdateIndicator>);
impl Render for Detail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (status, notes) = self.0.read(cx).detail(cx);
        let body = (!notes.is_empty()).then(|| {
            div()
                .id("release-notes")
                .debug_selector(|| "release-notes".into())
                .mt(ui::u(8.))
                .border_t_1()
                .border_color(rgb(theme::theme(cx).border))
                .max_h(ui::scaled(410., cx).min(window.viewport_size().height * 0.64))
                .overflow_y_scroll()
                .children(
                    notes
                        .iter()
                        .enumerate()
                        .map(|(i, line)| line.element(("release-note", i), cx)),
                )
        });
        ui::tooltip_label(status, window, cx).when_some(body, |tooltip, body| {
            tooltip
                .occlude()
                .w(ui::u(420.))
                .px(ui::u(12.))
                .py(ui::u(10.))
                .child(body)
        })
    }
}

impl Render for UpdateIndicator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.visible() {
            return Empty.into_any_element();
        }
        let theme = theme::theme(cx);
        let busy = self.transfer.is_some();
        let (label, action_id, percent) = match self.transfer.as_ref().map(|t| &t.progress) {
            Some(Progress::Downloading(percent)) => {
                (i18n::t!("update.downloading"), "download-update", *percent)
            }
            Some(Progress::Preparing) => (i18n::t!("update.preparing"), "prepare-update", None),
            None => (i18n::t!("update.restart"), "install-update", None),
        };
        let icon = match percent {
            Some(percent) => progress_ring(percent, rgb(theme.text).into()).into_any_element(),
            None => ui::Icon::Download
                .element(rgb(theme.text).into())
                .size(ui::u(12.))
                .into_any_element(),
        };
        let source = cx.entity();
        let border = if busy {
            rgb(theme.border)
        } else {
            rgb(theme.text).opacity(0.15)
        };

        div()
            .id("title-bar-update")
            .occlude()
            .flex_none()
            .flex()
            .items_center()
            .mr(ui::u(8.))
            .rounded(ui::u(3.))
            .border_1()
            .border_color(border)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id(action_id)
                    .debug_selector(move || action_id.into())
                    .aria_label(format!("{label}: {}", self.detail(cx).0))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .hoverable_tooltip(move |_, cx| {
                        cx.new(|cx| {
                            cx.observe(&source, |_, _, cx| cx.notify()).detach();
                            Detail(source.clone())
                        })
                        .into()
                    })
                    .h(ui::u(22.))
                    .px(ui::u(4.))
                    .flex()
                    .gap(ui::u(4.))
                    .items_center()
                    .text_size(ui::u(12.))
                    .text_color(rgb(theme.text))
                    .child(icon)
                    .child(label)
                    .when(!busy, |button| {
                        button
                            .tab_index(2)
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(theme.hover)))
                            .focus_visible(move |s| s.bg(rgb(theme.hover)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(ready) = this.ready.take() {
                                    this.changed(true, cx);
                                    (ready.install)(cx);
                                }
                            }))
                    }),
            )
            .when(!busy, |row| {
                row.child(
                    div()
                        .id("dismiss-update")
                        .debug_selector(|| "dismiss-update".into())
                        .tab_index(3)
                        .cursor_pointer()
                        .h(ui::u(22.))
                        .w(ui::u(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .border_l_1()
                        .border_color(border)
                        .aria_label(i18n::t!("update.dismiss"))
                        // Dismissing removes this tab stop. Do not leave keyboard
                        // input stranded on a control that no longer exists.
                        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                        .tooltip(|_, cx| ui::text_tooltip(i18n::t!("update.dismiss"), cx))
                        .hover(move |s| s.bg(rgb(theme.hover)))
                        .focus_visible(move |s| s.bg(rgb(theme.hover)))
                        .child(
                            ui::Icon::Close
                                .element(rgb(theme.text).into())
                                .size(ui::u(10.)),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(ready) = &mut this.ready {
                                ready.dismissed = true;
                            }
                            this.changed(true, cx);
                        })),
                )
            })
            .into_any_element()
    }
}

fn progress_ring(percent: u8, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let center = bounds.center();
            let radius = bounds.size.width * (5. / 16.);
            let radii = point(radius, radius);
            let top = center - point(px(0.), radius);
            let bottom = center + point(px(0.), radius);
            let stroke = bounds.size.width * (1.2 / 16.);
            let mut track = PathBuilder::stroke(stroke);
            track.move_to(top);
            track.arc_to(radii, px(0.), false, true, bottom);
            track.arc_to(radii, px(0.), false, true, top);
            track.close();
            if let Ok(path) = track.build() {
                window.paint_path(
                    path,
                    if percent >= 100 {
                        color
                    } else {
                        color.opacity(0.2)
                    },
                );
            }
            if (1..100).contains(&percent) {
                let angle = std::f32::consts::TAU * f32::from(percent) / 100.;
                let end = center + point(radius * angle.sin(), -radius * angle.cos());
                let mut arc = PathBuilder::stroke(stroke);
                arc.move_to(top);
                arc.arc_to(radii, px(0.), percent > 50, true, end);
                if let Ok(path) = arc.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .size(ui::u(12.))
    .flex_none()
}
