//! The workspace hosts a read-only tab; media owns bounded image decoding.
use gpui::{prelude::*, *};
use media::{Inspector, InspectorPlacement, LoadedImage, RetiredImages};
use std::path::{Path, PathBuf};

type ImageResult = Result<LoadedImage, i18n::Message>;
type Preview = Result<Entity<Inspector>, i18n::Message>;

enum DiskActivity {
    Idle,
    Loading,
    ReloadRequested,
    PathOperation,
}

pub(super) struct ImageView {
    path: PathBuf,
    focus: FocusHandle,
    preview: Option<Preview>,
    svg_font: Option<String>,
    activity: DiskActivity,
}

pub(super) struct ImageLoaded;
impl EventEmitter<ImageLoaded> for ImageView {}

impl ImageView {
    pub fn new(path: PathBuf, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            path,
            focus: cx.focus_handle(),
            preview: None,
            svg_font: None,
            activity: DiskActivity::Idle,
        };
        view.refresh_from_disk(cx);
        view
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn display_name(&self) -> String {
        i18n::display_path(self.path.file_name().unwrap_or(self.path.as_os_str()))
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub fn status_summary(&self, cx: &App) -> Option<String> {
        let (width, height) = self
            .preview
            .as_ref()?
            .as_ref()
            .ok()?
            .read(cx)
            .natural_image_size();
        Some(format!("{width} × {height} px"))
    }

    pub fn path_operation_ready(&self) -> bool {
        matches!(self.activity, DiskActivity::Idle)
    }

    pub fn recovery_pending(&self) -> bool {
        matches!(self.activity, DiskActivity::PathOperation)
    }

    pub fn lock_path_operation(&mut self) {
        debug_assert!(self.path_operation_ready());
        self.activity = DiskActivity::PathOperation;
    }

    pub fn finish_path_operation(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        debug_assert!(self.recovery_pending());
        if let Some(path) = path {
            self.path = path;
        }
        self.activity = DiskActivity::Idle;
        self.refresh_from_disk(cx);
        cx.notify();
    }

    pub(super) fn retry_open(&mut self, cx: &mut Context<Self>) {
        if matches!(self.preview, Some(Err(_))) {
            self.refresh_from_disk(cx);
        }
    }

    pub fn refresh_from_disk(&mut self, cx: &mut Context<Self>) {
        match self.activity {
            DiskActivity::Idle => self.activity = DiskActivity::Loading,
            DiskActivity::Loading => {
                self.activity = DiskActivity::ReloadRequested;
                return;
            }
            DiskActivity::ReloadRequested | DiskActivity::PathOperation => return,
        }
        let path = self.path.clone();
        let family = settings::get(cx).typography.svg_family().to_owned();
        let task = cx
            .background_executor()
            .spawn(async move { (media::load_image_with_font(&path, Some(&family)), family) });
        cx.spawn(async move |view, cx| {
            let (result, family) = task.await;
            view.update(cx, |view, cx| {
                match std::mem::replace(&mut view.activity, DiskActivity::Idle) {
                    // A newer disk event superseded the in-flight result.
                    DiskActivity::ReloadRequested => view.refresh_from_disk(cx),
                    DiskActivity::Loading => {
                        view.svg_font = result
                            .as_ref()
                            .is_ok_and(|image| image.is_svg)
                            .then_some(family);
                        if view.svg_font_changed(cx) {
                            view.refresh_from_disk(cx);
                            return;
                        }
                        view.install_preview(result, cx);
                        cx.notify();
                    }
                    _ => unreachable!("a path operation cannot run during an image load"),
                }
            })
            .ok();
        })
        .detach();
    }

    fn svg_font_changed(&self, cx: &App) -> bool {
        self.svg_font
            .as_deref()
            .is_some_and(|family| family != settings::get(cx).typography.svg_family())
    }

    fn install_preview(&mut self, result: ImageResult, cx: &mut Context<Self>) {
        match (result, &self.preview) {
            (Ok(loaded), Some(Ok(viewer))) => {
                viewer.update(cx, |viewer, cx| viewer.update_image(loaded, cx));
            }
            (Ok(loaded), _) => {
                let viewer = cx.new(|cx| {
                    Inspector::for_image(
                        loaded,
                        InspectorPlacement::Document,
                        self.focus.clone(),
                        RetiredImages::default(),
                        cx,
                    )
                });
                self.preview = Some(Ok(viewer));
                cx.emit(ImageLoaded);
            }
            (Err(error), _) => self.preview = Some(Err(error)),
        }
    }
}

impl Render for ImageView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.path_operation_ready() && self.svg_font_changed(cx) {
            self.refresh_from_disk(cx);
        }
        let theme = theme::theme(cx);
        let frame = div()
            .debug_selector(|| "image-view".into())
            .size_full()
            .overflow_hidden();
        if let Some(Ok(viewer)) = &self.preview {
            return frame.child(
                div()
                    .debug_selector(|| "image-preview".into())
                    .size_full()
                    .child(viewer.clone()),
            );
        }
        let (id, message) = match &self.preview {
            Some(Err(error)) => ("image-open-error", error.to_string()),
            _ => ("image-loading", i18n::t!("media.loading").into()),
        };
        frame
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, window, cx| window.focus(&view.focus, cx)),
            )
            .p_4()
            .flex()
            .items_center()
            .justify_center()
            .text_color(rgb(theme.muted))
            .child(div().debug_selector(move || id.into()).child(message))
    }
}

#[cfg(test)]
mod tests {
    use super::ImageView;
    use gpui::{AppContext, TestAppContext};
    use std::path::Path;

    #[gpui::test]
    fn image_refresh_coalesces_updates_during_a_load_after_rename(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("image.svg");
        let moved = dir.path().join("moved.svg");
        let write_image = |path: &Path, width| {
            std::fs::write(
                path,
                format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="16"/>"#),
            )
            .unwrap();
        };

        write_image(&path, 24);
        let view = cx.new(|cx| ImageView::new(path.clone(), cx));
        cx.run_until_parked();
        view.update(cx, |view, cx| {
            assert_eq!(view.status_summary(cx).as_deref(), Some("24 × 16 px"));
            view.lock_path_operation();
            view.refresh_from_disk(cx); // Ignore notifications until the rename finishes.
            assert!(view.recovery_pending());
        });
        std::fs::rename(path, &moved).unwrap();
        write_image(&moved, 32);
        view.update(cx, |view, cx| {
            view.finish_path_operation(Some(moved.clone()), cx);
            assert!(!view.path_operation_ready());
        });
        // Finish decoding the first replacement, but leave its result pending
        // on the UI thread while another change arrives.
        while cx.dispatcher.tick(true) {}
        write_image(&moved, 48);
        view.update(cx, |view, cx| {
            view.refresh_from_disk(cx);
            view.refresh_from_disk(cx);
            assert_eq!(view.status_summary(cx).as_deref(), Some("24 × 16 px"));
        });
        while cx.dispatcher.tick(false) {
            view.read_with(cx, |view, cx| {
                assert_ne!(view.status_summary(cx).as_deref(), Some("32 × 16 px"));
            });
        }
        view.read_with(cx, |view, cx| {
            assert_eq!(view.path(), moved);
            assert_eq!(view.status_summary(cx).as_deref(), Some("48 × 16 px"));
            assert!(view.path_operation_ready());
        });
    }
}
