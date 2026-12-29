//! Native scene editing. Markdown projection and workspace ownership stay outside.
mod binding;
mod chrome;
mod color_tools;
mod draw_to_shape;
mod embeddable;
mod eraser;
mod external;
mod flowchart;
mod frame;
mod images;
mod interaction;
pub use interaction::CanvasCommand;
mod lasso;
mod lasso_tool;
mod lasso_visual;
mod lasso_work;
mod links;
pub mod markdown;
mod overview;
mod pointer;
mod preview;
mod properties;
mod property_input;
mod property_panel;
mod recovery;
mod render;
mod rotated_text;
mod rough;
mod sample;
mod selection;
mod sticky_note;
#[cfg(test)]
mod tests;
mod text_input;
mod toolbar;
mod viewport;

use chrome::Popup;
use drawing::{Document, Element, ElementKind, Geometry, Limits, Scene, Style, Text, TextAlign};
use gpui::{prelude::*, *};
use interaction::{Gesture, Tool};
pub use preview::{Preview, PreviewSource};
pub use recovery::{HistorySnapshot, RecoverySnapshot};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use text_input::TextEdit;
pub use viewport::Viewport;

actions!(drawing, [EditElementLink]);

pub fn init_shortcuts(cx: &mut App) {
    ui::content_zoom::init_shortcuts(cx);
    // A complete binding in the focused drawing outranks the workspace's
    // Ctrl+K chord prefixes.
    settings::shortcuts::register(
        cx,
        [settings::shortcuts::Shortcut::new(
            "drawing.link",
            EditElementLink,
            Some("Drawing"),
            &["ctrl-k", "cmd-k"],
        )],
    );
}

pub enum DrawingEvent {
    FileLoaded,
    Close,
    New,
    Cycle(isize),
    Open,
    Saved {
        path: PathBuf,
        bytes: std::sync::Arc<Vec<u8>>,
    },
    ExternalChange,
    ShowProperties,
}
impl EventEmitter<DrawingEvent> for DrawingEditor {}

pub struct DrawingEditor {
    document: Document,
    container: drawing::file_format::Container,
    path: Option<PathBuf>,
    focus: FocusHandle,
    loading: bool,
    load_failed: bool,
    saving: bool,
    path_locked: bool,
    error: Option<String>,
    external: external::External,
    viewport: Viewport,
    bounds: Bounds<Pixels>,
    tool: Tool,
    before_eraser: Tool,
    fading_lasers: std::collections::VecDeque<pointer::Trail>,
    tool_locked: bool,
    space_pan: bool,
    style: Style,
    rectangle_rounded: bool,
    arrowheads: drawing::Arrowheads,
    arrow_type: drawing::ArrowType,
    font_size: f64,
    sticky_markdown: bool,
    align: TextAlign,
    selected: HashSet<String>,
    path_edit: Option<String>,
    crop_edit: Option<(String, [f64; 2])>,
    gesture: Option<Gesture>,
    picker: Option<color_tools::Picker>,
    bucket_notice: Option<(&'static str, Task<()>)>,
    pending_resize: Option<MouseMoveEvent>,
    preview: Option<Scene>,
    text: Option<TextEdit>,
    // UI state keyed by the label ID, independent of the visible Markdown cache.
    sticky_carets: HashMap<String, usize>,
    markdown: markdown::Cache,
    // Keep a preview's renderer alive while its viewer is open, even offscreen.
    markdown_preview_inspector: Option<std::rc::Rc<dyn markdown::MarkdownContent>>,
    paint_cache: render::Cache,
    images: images::Cache,
    property_input: Entity<property_input::PropertyInput>,
    popup: Option<Popup>,
    popup_focus: FocusHandle,
    popup_scroll: ScrollHandle,
    // None means a standalone canvas with its own floating property controls.
    workspace_properties_visible: Option<bool>,
    property_scroll: ScrollHandle,
    head_bounds: [Bounds<Pixels>; 2],
    head_options_expanded: bool,
    opacity: Option<properties::OpacitySession>,
    opacity_bounds: Bounds<Pixels>,
    _input_subscription: Subscription,
    _focus_subscription: Subscription,
    _activation_subscription: Subscription,
    _settings_subscription: Subscription,
}

pub fn is_drawing(path: &Path) -> bool {
    drawing::file_format::is_drawing(path)
}

impl DrawingEditor {
    /// Let the workspace host the property controls and report whether its dock is visible.
    pub fn set_workspace_properties_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.workspace_properties_visible != Some(visible) {
            self.workspace_properties_visible = Some(visible);
            cx.notify();
        }
    }

    pub fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        render::register_fonts(cx);
        init_shortcuts(cx);
        let focus = cx.focus_handle();
        let subscription = cx.on_focus_out(&focus, window, |this, _, window, cx| {
            this.clear_popup(cx);
            this.cancel_gesture();
            this.fading_lasers.clear();
            this.space_pan = false;
            cx.notify();
            // The workspace mounts the viewer outside the drawing's focus
            // tree so its modal shortcuts cannot reach other workspace actions.
            if !this
                .markdown_media_overlay(cx)
                .is_some_and(|overlay| overlay.focus.is_focused(window))
            {
                this.finish_text(window, cx);
            }
        });
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.clear_popup(cx);
                this.cancel_gesture();
                this.fading_lasers.clear();
                this.space_pan = false;
                cx.notify();
            }
        });
        let settings_subscription = cx.observe_global::<settings::SettingsStore>(|this, cx| {
            let enabled = markdown::enabled(cx);
            if this.sticky_markdown != enabled {
                this.sticky_markdown = enabled;
                if matches!(this.gesture, Some(Gesture::Rotate { .. })) && !this.rotation_allowed()
                {
                    this.cancel_gesture();
                }
                cx.notify();
            }
        });
        let property_input = cx.new(property_input::PropertyInput::new);
        let input_subscription = cx.subscribe_in(
            &property_input,
            window,
            |this, _, event, window, cx| match event {
                property_input::PropertyInputEvent::Submit(value) => {
                    if let Some(Popup::Link(id)) = &this.popup {
                        let id = id.clone();
                        this.set_link(&id, value, cx);
                        this.dismiss_popup(window, cx);
                        return;
                    }
                    if let Some(Popup::FrameName(id)) = &this.popup {
                        let id = id.clone();
                        this.rename_frame(&id, value, cx);
                        this.dismiss_popup(window, cx);
                        return;
                    }
                    if let Some(property) = this.color_property() {
                        let change = if property == properties::Property::Stroke {
                            properties::Change::Stroke(value.clone())
                        } else {
                            properties::Change::Fill(value.clone())
                        };
                        this.apply_property(change, window, cx);
                    }
                    this.close_color(window, cx);
                }
                property_input::PropertyInputEvent::Cancel => this.dismiss_popup(window, cx),
                property_input::PropertyInputEvent::NextFocus => {
                    window.focus(&this.popup_focus, cx)
                }
            },
        );
        let mut this = Self {
            document: Document::new(Scene::default()),
            container: Default::default(),
            path: path.clone(),
            focus,
            loading: path.is_some(),
            load_failed: false,
            saving: false,
            path_locked: false,
            error: None,
            external: Default::default(),
            viewport: Viewport::default(),
            bounds: Bounds::default(),
            tool: Tool::Select,
            before_eraser: Tool::Select,
            fading_lasers: Default::default(),
            tool_locked: false,
            space_pan: false,
            style: Style {
                roughness: 1.,
                ..Style::default()
            },
            rectangle_rounded: true,
            arrowheads: Default::default(),
            arrow_type: Default::default(),
            font_size: 20.,
            sticky_markdown: markdown::enabled(cx),
            align: TextAlign::Left,
            selected: HashSet::new(),
            path_edit: None,
            crop_edit: None,
            gesture: None,
            picker: None,
            bucket_notice: None,
            pending_resize: None,
            preview: None,
            text: None,
            sticky_carets: HashMap::new(),
            markdown: Default::default(),
            markdown_preview_inspector: None,
            paint_cache: Default::default(),
            images: Default::default(),
            property_input,
            popup: None,
            head_bounds: [Bounds::default(); 2],
            head_options_expanded: false,
            popup_focus: cx.focus_handle(),
            popup_scroll: ScrollHandle::new(),
            workspace_properties_visible: None,
            property_scroll: ScrollHandle::new(),
            opacity: None,
            opacity_bounds: Bounds::default(),
            _input_subscription: input_subscription,
            _focus_subscription: subscription,
            _activation_subscription: activation,
            _settings_subscription: settings_subscription,
        };
        if let Some(path) = path {
            let task = cx.background_executor().spawn(async move {
                let bytes = std::sync::Arc::new(drawing::persistence::read_bytes(
                    &path,
                    Limits::default(),
                )?);
                let loaded =
                    drawing::file_format::decode_shared(&path, bytes.clone(), Limits::default())?;
                Ok::<_, drawing::Error>((loaded, bytes))
            });
            cx.spawn_in(window, async move |entity, cx| {
                let result = task.await;
                entity
                    .update_in(cx, |this, window, cx| {
                        this.loading = false;
                        match result {
                            Ok((loaded, bytes)) => {
                                this.document = Document::new(loaded.scene);
                                this.container = loaded.container;
                                this.external.baseline = Some(bytes);
                                cx.emit(DrawingEvent::FileLoaded);
                            }
                            Err(error) => {
                                this.load_failed = true;
                                drop(window.prompt(
                                    PromptLevel::Warning,
                                    i18n::t!("files.open_failed"),
                                    Some(&format!("{}\n{error}", this.display_name())),
                                    &[i18n::t!("common.ok")],
                                    cx,
                                ));
                            }
                        }
                        this.refresh_pending_disk_read(cx);
                        cx.notify();
                    })
                    .ok();
            })
            .detach();
        } else {
            this.loading = false;
        }
        this
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Markdown may show accepted edits from the open tab, but never an
    /// in-progress gesture or an unsaved, unaddressable whiteboard.
    pub fn draft_for_embed(&self, path: &Path) -> Option<std::sync::Arc<Scene>> {
        (self.path() == Some(path)
            && self.editable()
            && self.external.baseline.is_some()
            && self.document.is_dirty())
        .then(|| self.document.snapshot().scene)
    }

    pub fn display_name(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled.excalidraw".into())
    }
    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }
    pub fn is_dirty(&self) -> bool {
        self.document.is_dirty()
            || self.external.pending.is_some()
            || matches!(
                self.gesture,
                Some(Gesture::CreateBox {
                    geometry: Some(_),
                    ..
                })
            )
            || self
                .text
                .as_ref()
                .is_some_and(|text| text.changed(self.document.scene()))
            || self
                .preview_scene()
                .is_some_and(|scene| scene != self.document.scene())
    }
    pub fn is_busy(&self) -> bool {
        self.loading || self.saving || self.path_locked
    }
    pub fn path_operation_ready(&self) -> bool {
        !self.is_busy()
    }
    pub fn lock_path_operation(&mut self) {
        self.path_locked = true;
        self.external.generation += 1;
    }
    pub fn finish_path_operation(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        if let Some(path) = path {
            self.path = Some(path);
        }
        self.path_locked = false;
        self.refresh_from_disk(cx);
        cx.notify();
    }

    fn editable(&self) -> bool {
        !self.loading && !self.path_locked && !self.load_failed
    }

    fn scene(&self) -> &Scene {
        self.preview_scene()
            .unwrap_or_else(|| self.document.scene())
    }

    fn preview_scene(&self) -> Option<&Scene> {
        self.opacity
            .as_ref()
            .and_then(|session| session.preview.as_ref())
            .or(self.preview.as_ref())
    }

    fn prepare_scene(&self, mut scene: Scene) -> Scene {
        drawing::frames::reconcile(self.document.scene(), &mut scene);
        scene
    }

    fn commit(&mut self, scene: Scene, cx: &mut Context<Self>) -> bool {
        self.commit_prepared(self.prepare_scene(scene), cx)
    }

    /// Gesture previews and materialized text drafts already have their
    /// geometry and membership. Validate and record them without recomputing either.
    fn commit_prepared(&mut self, scene: Scene, cx: &mut Context<Self>) -> bool {
        if scene == *self.document.scene() {
            self.reconcile_path_edit();
            cx.notify();
            return true;
        }
        let removed_elements = scene.elements.len() < self.document.scene().elements.len();
        let accepted = match self.document.commit(scene) {
            Ok(_) => {
                self.error = None;
                if removed_elements && !self.sticky_carets.is_empty() {
                    let ids: HashSet<_> = self
                        .document
                        .scene()
                        .elements
                        .iter()
                        .map(|element| element.id.as_str())
                        .collect();
                    self.sticky_carets.retain(|id, _| ids.contains(id.as_str()));
                }
                true
            }
            Err(error) => {
                self.error = Some(error.to_string());
                false
            }
        };
        self.selected
            .retain(|id| self.document.scene().elements.iter().any(|e| &e.id == id));
        self.reconcile_path_edit();
        cx.notify();
        accepted
    }

    pub fn save(&mut self, save_as: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_text(window, cx);
        self.cancel_gesture();
        if self.is_busy() || !self.editable() || self.text.is_some() {
            return;
        }
        if save_as || self.path.is_none() {
            self.saving = true;
            let parent = self
                .path
                .as_deref()
                .and_then(Path::parent)
                .unwrap_or(Path::new("."));
            let dialog = cx.prompt_for_new_path(parent, Some(&self.display_name()));
            cx.spawn(async move |entity, cx| {
                let result = dialog.await;
                entity
                    .update(cx, |this, cx| {
                        this.saving = false;
                        match result {
                            Ok(Ok(Some(mut path))) => {
                                if path.extension().is_none() {
                                    path.set_extension("excalidraw");
                                }
                                if !is_drawing(&path) {
                                    this.error = Some(i18n::t!("drawing.extension").into());
                                } else {
                                    this.save_to(path, cx);
                                }
                            }
                            Ok(Ok(None)) => {}
                            error => this.error = Some(format!("{error:?}")),
                        }
                        cx.notify();
                    })
                    .ok();
            })
            .detach();
        } else {
            self.save_to(self.path.clone().unwrap(), cx);
        }
        cx.notify();
    }

    fn save_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        self.saving = true;
        self.external.generation += 1;
        let snapshot = self.document.snapshot();
        let copy = snapshot.clone();
        let destination = path.clone();
        let source = self.path.clone();
        let pending = self.external.pending.is_some();
        let baseline = self.external.baseline.clone();
        let container = self.container.clone();
        let task = cx.background_executor().spawn(async move {
            let same_path = file_paths::same_save_target(source.as_deref(), &destination).map_err(
                |source| drawing::Error::Io {
                    path: destination.clone(),
                    source,
                },
            )?;
            if same_path && pending {
                return Ok(None);
            }
            // Save As is an explicit destination choice; capture its current
            // bytes too, so a later change during the write is still detected.
            let baseline = if same_path {
                baseline
            } else {
                drawing::persistence::disk_bytes(&destination, Limits::default())?
                    .map(std::sync::Arc::new)
            };
            drawing::persistence::save_with_container(
                &copy.scene,
                &container,
                &destination,
                Limits::default(),
                baseline.as_deref().map(Vec::as_slice),
            )
            .map(Some)
        });
        cx.spawn(async move |entity, cx| {
            let result = task.await;
            entity
                .update(cx, |this, cx| {
                    this.saving = false;
                    match result {
                        Ok(None) => cx.emit(DrawingEvent::ExternalChange),
                        Ok(Some(bytes)) => {
                            let bytes = std::sync::Arc::new(bytes);
                            this.path = Some(path.clone());
                            this.document.mark_saved(&snapshot);
                            this.container =
                                drawing::file_format::Container::from_source(&path, bytes.clone());
                            this.external.baseline = Some(bytes.clone());
                            this.external.pending = None;
                            this.error = None;
                            cx.emit(DrawingEvent::Saved { path, bytes });
                        }
                        Err(error) => {
                            this.error = Some(error.to_string());
                        }
                    }
                    this.refresh_from_disk(cx);
                    cx.notify();
                })
                .ok();
        })
        .detach();
        cx.notify();
    }

    fn change_tool(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        self.clear_popup(cx);
        self.finish_text(window, cx);
        if self.text.is_some() {
            return;
        }
        self.finish_draw_to_shape(cx);
        self.cancel_gesture();
        self.space_pan = false;
        self.path_edit = None;
        self.crop_edit = None;
        if tool == Tool::Eraser && self.tool != Tool::Eraser {
            self.before_eraser = self.tool;
        }
        self.tool = tool;
        if !matches!(tool, Tool::Select | Tool::Hand) {
            self.set_selection(HashSet::new());
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn toggle_tool_lock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        self.finish_text(window, cx);
        if self.text.is_some() {
            return;
        }
        self.cancel_gesture();
        self.tool_locked = !self.tool_locked;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Lock affects subsequent creation, not document history or file contents.
    fn finish_creation(&mut self) {
        if !self.tool_locked {
            self.tool = Tool::Select;
        }
    }
}

fn new_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("note-{time:x}-{:x}", NEXT.fetch_add(1, Ordering::Relaxed))
}

impl Render for DrawingEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ui::configure(window, cx);
        if self
            .markdown_preview_inspector
            .as_ref()
            .is_some_and(|content| content.media_overlay(cx).is_none())
        {
            self.markdown_preview_inspector = None;
        }
        if let Some(edit) = &mut self.text
            && edit.markdown_focus_pending
        {
            edit.markdown_focus_pending = false;
            if let Some(markdown) = &edit.markdown {
                window.focus(&markdown.focus(cx), cx);
            }
        }
        let theme = theme::theme(cx);
        let entity = cx.entity();
        let controls_entity = entity.clone();
        let chrome_entity = entity.clone();
        let status = if self.loading {
            Some(i18n::t!("drawing.loading").to_owned())
        } else if self.saving {
            Some(i18n::t!("drawing.saving").to_owned())
        } else {
            self.error
                .clone()
                .or_else(|| self.bucket_notice.as_ref().map(|(s, _)| (*s).into()))
        };
        div()
            .id("drawing-editor")
            .debug_selector(|| "drawing-editor".into())
            .size_full()
            .flex()
            .track_focus(&self.focus)
            .key_context(self.canvas_key_context(window, cx))
            .on_action(cx.listener(|this, zoom: &ui::content_zoom::Zoom, _, cx| {
                this.zoom_canvas(*zoom);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &EditElementLink, window, cx| {
                if this.popup.is_none() && this.text.is_none() {
                    this.edit_link(window, cx);
                }
            }))
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(Self::key_up))
            .on_modifiers_changed(cx.listener(Self::binding_modifiers_changed))
            .child(
                div()
                    .id("drawing-surface")
                    .debug_selector(|| "drawing-surface".into())
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("drawing-input")
                            .size_full()
                            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
                            .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
                            .on_mouse_move(cx.listener(Self::mouse_move))
                            .on_hover(cx.listener(|_, _, _, cx| cx.notify()))
                            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
                            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
                            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
                            .on_mouse_up(MouseButton::Middle, cx.listener(Self::mouse_up))
                            .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::mouse_up))
                            .on_scroll(cx.listener(Self::scroll))
                            .child(
                                canvas(
                                    move |bounds, window, cx| {
                                        let editor = controls_entity.read(cx);
                                        // One snapshot for the hitboxes, painted borders and
                                        // cursor. No geometry survives beyond this frame.
                                        let selection = editor.visible_selection_frame();
                                        (
                                            window.insert_hitbox(bounds, HitboxBehavior::Normal),
                                            editor.selection_hitboxes(
                                                selection.as_ref(),
                                                bounds,
                                                window,
                                            ),
                                            selection,
                                        )
                                    },
                                    move |bounds, (hitbox, controls, selection), window, cx| {
                                        let canvas_hovered = hitbox.is_hovered(window);
                                        entity.update(cx, |this, cx| {
                                            if this
                                                .text
                                                .as_ref()
                                                .is_some_and(|edit| edit.markdown.is_none())
                                            {
                                                window.handle_input(
                                                    &this.focus,
                                                    ElementInputHandler::new(
                                                        bounds,
                                                        entity.clone(),
                                                    ),
                                                    cx,
                                                );
                                            }
                                            this.paint(
                                                canvas_hovered,
                                                selection.as_ref(),
                                                window,
                                                cx,
                                            );
                                            let pointer = window.mouse_position();
                                            let cursor = if canvas_hovered
                                                && this.picker.is_none()
                                                && this
                                                    .markdown_preview_control_at(
                                                        pointer,
                                                        window.modifiers(),
                                                        cx,
                                                    )
                                                    .is_some()
                                            {
                                                CursorStyle::PointingHand
                                            } else {
                                                this.cursor_for_frame(pointer, selection.as_ref())
                                            };
                                            window.set_cursor_style(cursor, &hitbox);
                                        });
                                        for (hitbox, cursor) in controls {
                                            window.set_cursor_style(cursor, &hitbox);
                                        }
                                    },
                                )
                                .size_full(),
                            ),
                    )
                    // Build chrome after layout gives us the *current* drawing
                    // surface, not last frame's size or the whole window size.
                    .child(
                        canvas(
                            move |bounds, window, cx| {
                                let mut chrome = chrome_entity.update(cx, |this, cx| {
                                    if this.bounds != bounds {
                                        this.bounds = bounds;
                                        if this.color_property().is_some() {
                                            this.popup_scroll.set_offset(point(px(0.), px(0.)));
                                        }
                                    }
                                    this.sync_chrome(window, cx);
                                    let properties = (this.workspace_properties_visible.is_none()
                                        || this.popup.is_some())
                                    .then(|| this.properties());
                                    div()
                                        .relative()
                                        .size_full()
                                        // The text editor sits on the canvas, below floating controls.
                                        .children(this.markdown_overlay(window, cx))
                                        .children(this.selection_properties_button(cx))
                                        .children(properties.as_ref().and_then(|properties| {
                                            this.property_panel(properties, cx)
                                        }))
                                        .child(this.tool_bar(cx))
                                        .children(properties.as_ref().and_then(|properties| {
                                            this.section_popup(properties, cx)
                                        }))
                                        .children(this.color_popup(cx))
                                        .when(this.workspace_properties_visible.is_none(), |div| {
                                            div.children(this.markdown_media_overlay(cx).map(
                                                |overlay| deferred(overlay.view).with_priority(5),
                                            ))
                                        })
                                        .into_any_element()
                                });
                                chrome.layout_as_root(
                                    size(
                                        AvailableSpace::Definite(bounds.size.width),
                                        AvailableSpace::Definite(bounds.size.height),
                                    ),
                                    window,
                                    cx,
                                );
                                chrome.prepaint_at(bounds.origin, window, cx);
                                chrome
                            },
                            |_, mut chrome, window, cx| chrome.paint(window, cx),
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    )
                    // No persistent status strip. Actual I/O errors remain
                    // visible without shrinking the canvas or hiding controls.
                    .children(status.map(|message| {
                        div()
                            .id("drawing-notice")
                            .debug_selector(|| "drawing-notice".into())
                            .occlude()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .absolute()
                            .right(ui::u(12.))
                            .bottom(ui::u(12.))
                            .max_w(ui::u(420.))
                            .p_2()
                            .rounded_md()
                            .bg(rgb(theme.panel))
                            .text_size(ui::u(12.))
                            .text_color(rgb(theme.text))
                            .child(message)
                    })),
            )
    }
}
