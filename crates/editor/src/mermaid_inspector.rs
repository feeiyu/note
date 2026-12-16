//! Host integration for the independent media inspector: focus, cache refresh,
//! and one detail-render slot across modal close/reopen.
use super::*;
use ::media::{
    DiagramImage, DiagramView, Inspector, InspectorEvent, InspectorPlacement, LoadedImage,
};
use ::mermaid::Diagram;

pub(crate) struct Inspection {
    view: Entity<Inspector>,
    svg_source: Option<::media::ImageSource>,
    _subscription: Subscription,
}

impl Editor {
    pub(crate) fn open_mermaid_inspector(
        &mut self,
        diagram: Diagram,
        image: DiagramImage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let retired = self.retired_images.clone();
        let view = cx.new(|cx| Inspector::for_diagram(diagram, image, retired, cx));
        self.open_inspector(view, None, window, cx);
    }

    pub(crate) fn open_image_inspector(
        &mut self,
        image: LoadedImage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let svg_source = self.images.svg_source(&image);
        let retired = self.retired_images.clone();
        let view = cx.new(|cx| {
            Inspector::for_image(
                image,
                InspectorPlacement::Overlay,
                cx.focus_handle(),
                retired,
                cx,
            )
        });
        self.open_inspector(view, svg_source, window, cx);
    }

    fn open_inspector(
        &mut self,
        view: Entity<Inspector>,
        svg_source: Option<::media::ImageSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.table_hover = None;
        self.selection_drag = None;
        self.scrollbar_drag = None;
        self.dragging = false;
        // An idle sticky note has no mounted editor to take focus on close.
        let return_focus = if self.embedded_read_only() {
            window.focused(cx).unwrap_or_else(|| self.focus.clone())
        } else {
            self.focus.clone()
        };
        window.focus(&view.read(cx).focus_handle(cx), cx);
        let subscription =
            cx.subscribe_in(&view, window, move |editor, view, event, window, cx| {
                if matches!(event, InspectorEvent::Close)
                    && editor
                        .mermaid_inspector
                        .as_ref()
                        .is_some_and(|active| active.view == *view)
                {
                    editor.discard_mermaid_inspector();
                    window.focus(&return_focus, cx);
                    cx.notify();
                }
            });
        self.mermaid_inspector = Some(Inspection {
            view,
            svg_source,
            _subscription: subscription,
        });
        cx.notify();
    }

    pub(crate) fn inspector_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(inspector) = &self.mermaid_inspector else {
            return false;
        };
        inspector.view.update(cx, |view, cx| view.key(key, cx));
        true
    }

    fn workspace_hosts_inspector(&self) -> bool {
        self.panes.workspace_managed && self.embedded.is_none()
    }

    pub(super) fn inspector_view(&self) -> Option<Entity<Inspector>> {
        Some(self.mermaid_inspector.as_ref()?.view.clone())
    }

    /// The workspace places the active Markdown media viewer above its chrome.
    pub fn workspace_media_overlay(&self) -> Option<Entity<Inspector>> {
        self.workspace_hosts_inspector()
            .then(|| self.inspector_view())
            .flatten()
    }

    pub(crate) fn local_inspector_view(&self) -> Option<Entity<Inspector>> {
        if self.workspace_hosts_inspector() || self.embedded_canvas_bounds().is_some() {
            None
        } else {
            self.inspector_view()
        }
    }

    pub(crate) fn refresh_inspector_preview(
        &mut self,
        theme: &theme::Theme,
        cx: &mut Context<Self>,
    ) {
        let Some(inspector) = &self.mermaid_inspector else {
            return;
        };
        let view = &inspector.view;
        if let Some(source) = &inspector.svg_source {
            if let Some(image) = self.images.cached_image(source) {
                view.update(cx, |view, cx| view.update_image(image, cx));
            }
            return;
        }
        let Some(diagram) = view.read(cx).diagram() else {
            return;
        };
        let theme = self.diagram_theme(theme);
        if let DiagramView::Image(image) =
            self.mermaid
                .request(diagram, &theme, &mut self.retired_images)
        {
            view.update(cx, |view, cx| view.update_preview(image, cx));
        }
    }

    pub(crate) fn discard_mermaid_inspector(&mut self) {
        // The view releases its image into our shared queue on entity release.
        self.mermaid_inspector = None;
    }

    pub(crate) fn poll_mermaid_detail(&mut self, cx: &mut Context<Self>) {
        if self.mermaid_detail_running {
            return;
        }
        let Some(inspector) = &self.mermaid_inspector else {
            return;
        };
        let Some(slot) = self.media_tasks.try_slot() else {
            return;
        };
        let Some(job) = inspector.view.update(cx, |view, _| view.next_detail()) else {
            return;
        };
        self.mermaid_detail_running = true;
        let background = job.clone();
        let task = cx.background_spawn(async move { (slot, background.run()) });
        cx.spawn(async move |editor, cx| {
            let (_slot, result) = task.await;
            editor
                .update(cx, |editor, cx| {
                    editor.mermaid_detail_running = false;
                    if let Some(inspector) = &editor.mermaid_inspector {
                        // The component rejects another session's or vector's result.
                        inspector
                            .view
                            .update(cx, |view, cx| view.finish_detail(job, result, cx));
                    } else if let Ok(image) = result {
                        editor.retired_images.retire(image.image);
                    }
                })
                .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Editor, LoadedImage};
    use gpui::{EntityInputHandler, IntoElement, RenderImage, point, px, size};
    use std::sync::Arc;

    #[gpui::test]
    fn modal_input_close_and_reopen_preserve_document_and_focus(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::with_contents(None, "unchanged", cx);
            editor.open_image_inspector(
                LoadedImage {
                    image: Arc::new(RenderImage::new(vec![image::Frame::new(
                        image::RgbaImage::new(800, 400),
                    )])),
                    natural: (800, 400),
                    is_svg: false,
                },
                window,
                cx,
            );
            editor
        });
        for _ in 0..2 {
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
        }
        let stage = visual.debug_bounds("mermaid-inspector-stage").unwrap();
        assert!(
            stage.size.width > px(800.) && stage.size.height > px(450.),
            "{stage:?}"
        );
        visual.simulate_keystrokes("a ctrl-a backspace ctrl-z 1 + 0 ctrl-+");
        visual.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.replace_text_in_range(None, "bad", window, cx);
                editor.replace_and_mark_text_in_range(None, "bad", None, window, cx);
                assert!(editor.marked.is_none());
                assert_eq!(editor.buffer.rope().to_string(), "unchanged");
                assert_eq!(editor.document_zoom_percent, 100);
                assert!(editor.mermaid_inspector.is_some());
            });
        });
        visual.simulate_keystrokes("escape");
        visual.update(|window, cx| {
            let editor = editor.read(cx);
            assert!(editor.mermaid_inspector.is_none());
            assert!(editor.focus.is_focused(window));
            assert_eq!(editor.buffer.rope().to_string(), "unchanged");
        });
        visual.simulate_keystrokes("ctrl-=");
        editor.read_with(visual, |editor, _| {
            assert_eq!(editor.document_zoom_percent, 110);
        });
        visual.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.open_image_inspector(
                    LoadedImage {
                        image: Arc::new(RenderImage::new(vec![image::Frame::new(
                            image::RgbaImage::new(100, 100),
                        )])),
                        natural: (100, 100),
                        is_svg: false,
                    },
                    window,
                    cx,
                );
                editor.dismiss_popups(cx); // Same path as switching tabs.
            });
        });
        visual.update(|_, cx| {
            assert!(editor.read(cx).mermaid_inspector.is_none());
            assert_eq!(editor.read(cx).buffer.rope().to_string(), "unchanged");
        });
        visual.update(|window, _| window.remove_window());
    }
}
