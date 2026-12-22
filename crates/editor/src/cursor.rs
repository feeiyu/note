//! Visual caret state, separate from the editor's logical selection.
//!
//! Follows Zed's BlinkManager pattern: activity shows the caret and restarts
//! the blink pause, while disabling cancels pending work. Movement interpolation
//! is local to painting; hit testing, navigation and IME use the real position.
use gpui::{
    Bounds, ContentMask, Context, FocusHandle, PathBuilder, Pixels, Point, Size, Task, Window,
    fill, point, px, rgb, size,
};
use std::time::{Duration, Instant};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

const BLINK_INTERVAL: Duration = Duration::from_millis(500);
const CARET_WIDTH: f32 = 2.;
#[cfg(test)]
pub(crate) const CARET_HEIGHT: f32 = super::LINE_HEIGHT - 10.;

fn corners(origin: Point<Pixels>, size: Size<Pixels>) -> [Point<Pixels>; 4] {
    [
        origin,
        origin + point(size.width, px(0.)),
        origin + point(size.width, size.height),
        origin + point(px(0.), size.height),
    ]
}

fn overlaps_target(corners: &[Point<Pixels>; 4], target: Bounds<Pixels>) -> bool {
    let mut min = corners[0];
    let mut max = corners[0];
    for corner in &corners[1..] {
        min.x = min.x.min(corner.x);
        min.y = min.y.min(corner.y);
        max.x = max.x.max(corner.x);
        max.y = max.y.max(corner.y);
    }
    Bounds::from_corners(min, max).intersects(&target)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Owner {
    Document,
    Find,
    Replace,
}

#[derive(Clone, PartialEq)]
pub(crate) struct Activity {
    pub owner: Owner,
    pub revision: u64,
    pub cursor: usize,
    pub anchor: usize,
    pub primary_id: u64,
    pub cursor_set_epoch: u64,
    pub composing: bool,
}

#[derive(Clone, PartialEq)]
pub(crate) struct Viewport {
    pub bounds: Bounds<Pixels>,
    pub clip: Bounds<Pixels>,
    pub scroll: Point<Pixels>,
    pub caret_size: Size<Pixels>,
    pub source_mode: bool,
}

impl Viewport {
    fn same_layout(&self, other: &Self) -> bool {
        self.bounds == other.bounds
            && self.clip == other.clip
            && self.caret_size == other.caret_size
            && self.source_mode == other.source_mode
    }
}

/// Each input publishes layout in window coordinates, without painting a caret.
/// The editor's final overlay selects the focused input, independent of paint
/// order. This is per editor, not global, so tabs and windows cannot share tails.
#[derive(Clone, Default)]
pub(crate) struct Targets(Rc<RefCell<Vec<Target>>>);

#[derive(Clone)]
pub(crate) enum BlockContent {
    Text(Rc<editor_layout::BlockCursorText>),
    Checkbox(crate::markdown_layout::TaskCheckbox, gpui::Rgba),
}

impl BlockContent {
    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<super::Editor>) {
        match self {
            Self::Text(text) => text.paint(bounds, window, cx),
            Self::Checkbox(checkbox, outline) => checkbox.paint(*outline, window),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Target {
    pub focus: FocusHandle,
    pub position: Option<Point<Pixels>>,
    pub block_content: Option<BlockContent>,
    pub additional: Rc<[Caret]>,
    pub activity: Activity,
    pub viewport: Viewport,
}

pub(crate) struct Caret {
    pub id: u64,
    pub head: usize,
    pub bounds: Bounds<Pixels>,
    pub clip: Bounds<Pixels>,
    pub block_content: Option<BlockContent>,
}

impl Targets {
    pub(super) fn input_caret(self, owner: Owner) -> impl Fn(text_input::CaretLayout) {
        move |layout| {
            self.publish(Target {
                focus: layout.focus,
                position: Some(layout.caret.origin),
                block_content: None,
                additional: Default::default(),
                activity: Activity {
                    owner,
                    revision: layout.revision,
                    cursor: layout.cursor,
                    anchor: layout.anchor,
                    primary_id: 0,
                    cursor_set_epoch: 0,
                    composing: layout.composing,
                },
                viewport: Viewport {
                    bounds: layout.bounds,
                    clip: layout.bounds,
                    scroll: layout.scroll,
                    caret_size: layout.caret.size,
                    source_mode: false,
                },
            });
        }
    }

    pub fn publish(&self, target: Target) {
        let mut targets = self.0.borrow_mut();
        if let Some(old) = targets
            .iter_mut()
            .find(|old| old.activity.owner == target.activity.owner)
        {
            *old = target;
        } else {
            targets.push(target);
        }
    }

    pub(super) fn focused(&self, window: &Window) -> Option<Target> {
        self.0
            .borrow()
            .iter()
            .find(|target| target.focus.is_focused(window))
            .cloned()
    }
}

struct Movement {
    corners: [Point<Pixels>; 4],
    velocity: [Point<Pixels>; 4],
    lengths: [f32; 4],
    trail_strength: f32,
    to: Point<Pixels>,
    size: Size<Pixels>,
    cross_surface: bool,
    updated: Instant,
}

impl Movement {
    fn new(origin: Point<Pixels>, size: Size<Pixels>, now: Instant) -> Self {
        Self {
            corners: corners(origin, size),
            velocity: [point(px(0.), px(0.)); 4],
            lengths: [0.125; 4],
            trail_strength: 1.0,
            to: origin,
            size,
            cross_surface: false,
            updated: now,
        }
    }

    fn retarget(&mut self, target: Point<Pixels>, size: Size<Pixels>) {
        // Zed's cursor_animation uses four critically damped springs, ordered
        // by travel direction, rather than translating a rigid caret:
        // https://github.com/zed-industries/zed/blob/main/crates/editor/src/cursor_animation.rs
        // Normalize by caret dimensions so diagonal bar moves keep a leading edge.
        let jump = target - self.to;
        let dx = f32::from(jump.x) / f32::from(size.width).max(1.);
        let dy = f32::from(jump.y) / f32::from(size.height).max(1.);
        let distance = dx.hypot(dy).max(f32::EPSILON);
        let directions = [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)];
        let alignment = directions.map(|(x, y)| (dx * x + dy * y) / (distance * 2_f32.sqrt()));
        let base = if dx.abs() <= 8. && dy.abs() < 0.001 {
            0.05
        } else {
            0.125
        };
        for index in 0..4 {
            // Equally aligned corners share a rank so an axis-aligned move
            // keeps its trailing edge horizontal or vertical, not skewed.
            let rank = alignment.iter().filter(|&&a| a < alignment[index]).count();
            let length = if alignment[index] > 0.5 {
                0.02
            } else {
                base * [1., 0.9, 0.5, 0.3][rank]
            };
            // Reduce deformation without slowing the leading edge. Keep the
            // original values exactly at full strength.
            self.lengths[index] = if self.trail_strength == 1.0 {
                length
            } else {
                0.02 + (length - 0.02) * self.trail_strength
            };
            // Preserve momentum for repeated short moves; long tails restart
            // without carrying a previous jump's excessive velocity.
            if self.lengths[index] > 0.075 {
                self.velocity[index] = point(px(0.), px(0.));
            }
        }
        self.to = target;
        self.size = size;
    }

    fn translate(&mut self, delta: Point<Pixels>) {
        self.to += delta;
        for corner in &mut self.corners {
            *corner += delta;
        }
    }

    fn advance(&mut self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.updated);
        self.updated = now;
        // A suspended window must not replay an old trail on resume.
        if elapsed > Duration::from_millis(250) {
            self.corners = corners(self.to, self.size);
            return false;
        }
        let dt = elapsed.as_secs_f32().min(0.033);
        let targets = corners(self.to, self.size);
        let mut active = false;
        for (i, target) in targets.into_iter().enumerate() {
            // Exact solution of x'' + 2*w*x' + w*w*x = 0.
            let frequency = 4. / self.lengths[i];
            let displacement = self.corners[i] - target;
            let combined = self.velocity[i] + displacement * frequency;
            let decay = (-frequency * dt).exp();
            let remaining = (displacement + combined * dt) * decay;
            self.velocity[i] = (self.velocity[i] - combined * (frequency * dt)) * decay;
            self.corners[i] = target + remaining;
            active |= f32::from(remaining.x).abs() > 0.1
                || f32::from(remaining.y).abs() > 0.1
                || f32::from(self.velocity[i].x).abs() > 1.
                || f32::from(self.velocity[i].y).abs() > 1.;
        }
        active
    }
}

struct SecondaryMotion {
    head: usize,
    bounds: Bounds<Pixels>,
    movement: Option<Movement>,
    seen: bool,
}

#[derive(Default)]
pub(crate) struct CursorManager {
    activity: Option<Activity>,
    viewport: Option<Viewport>,
    target: Option<Point<Pixels>>,
    movement: Option<Movement>,
    secondary: HashMap<u64, SecondaryMotion>,
    visible: bool,
    blink_at: Option<Instant>,
    pub wake: Option<(Instant, Task<()>)>,
    pub frame_pending: bool,
    preferences: CursorPreferences,
}

#[derive(Clone, Copy)]
struct CursorPreferences {
    blink: bool,
    animation: bool,
    trail_strength: f32,
}

impl Default for CursorPreferences {
    fn default() -> Self {
        let defaults = settings::Settings::default();
        Self {
            blink: defaults.cursor_blink,
            animation: defaults.cursor_animation,
            trail_strength: defaults.cursor_trail_strength,
        }
    }
}

pub(crate) struct Frame {
    pub visible: bool,
    pub position: Option<Point<Pixels>>,
    pub corners: Option<[Point<Pixels>; 4]>,
    pub animating: bool,
    pub blink_at: Option<Instant>,
    pub cross_surface: bool,
}

impl Frame {
    fn paint_clip(
        &self,
        caret_clip: Bounds<Pixels>,
        surface_bounds: Bounds<Pixels>,
        overlay_bounds: Bounds<Pixels>,
    ) -> Bounds<Pixels> {
        if self.cross_surface {
            overlay_bounds
        } else if self.animating {
            // A cell clips a settled caret, not the path taken to reach it.
            surface_bounds
        } else {
            caret_clip
        }
    }
}

impl CursorManager {
    fn configure(&mut self, blink: bool, animation: bool, trail_strength: f32) {
        if self.preferences.trail_strength != trail_strength {
            // Do not carry an already deformed shape into the new setting,
            // especially when switching to rigid, zero-strength movement.
            self.movement = None;
            for state in self.secondary.values_mut() {
                state.movement = None;
            }
        }
        self.preferences = CursorPreferences {
            blink,
            animation,
            trail_strength,
        };
        if !blink {
            self.wake = None;
            self.blink_at = None;
            self.visible = true;
        }
        if !animation {
            self.movement = None;
            for state in self.secondary.values_mut() {
                state.movement = None;
            }
        }
    }

    fn suspend(&mut self) -> Frame {
        // Preserve the last position and owner for focus handoffs and offscreen
        // jumps, but never keep scheduling work for an invisible caret.
        self.movement = None;
        self.secondary.clear();
        self.visible = false;
        self.blink_at = None;
        self.wake = None;
        Frame {
            visible: false,
            position: None,
            corners: None,
            animating: false,
            blink_at: None,
            cross_surface: false,
        }
    }

    fn position(&self) -> Option<Point<Pixels>> {
        if let Some(movement) = &self.movement {
            Some(movement.corners[0])
        } else {
            self.target
        }
    }

    #[cfg(test)]
    pub fn update(
        &mut self,
        target: Option<Point<Pixels>>,
        activity: Activity,
        viewport: Viewport,
        now: Instant,
    ) -> Frame {
        self.update_set(target, false, activity, viewport, now)
    }

    fn update_set(
        &mut self,
        target: Option<Point<Pixels>>,
        additional_visible: bool,
        activity: Activity,
        viewport: Viewport,
        now: Instant,
    ) -> Frame {
        let owner_changed = self
            .activity
            .as_ref()
            .is_some_and(|old| old.owner != activity.owner);
        let same_layout = self
            .viewport
            .as_ref()
            .is_some_and(|old| old.same_layout(&viewport));
        // Scroll changes translate the retained origin, even when its row was
        // virtualized out. Do not confuse scrolling with logical movement.
        if !owner_changed
            && same_layout
            && let Some(old) = &self.viewport
        {
            let delta = old.scroll - viewport.scroll;
            if let Some(origin) = &mut self.target {
                *origin += delta;
            }
        }
        if target.is_none() && !additional_visible {
            self.viewport = Some(viewport);
            return self.suspend();
        }
        let changed = self.activity.as_ref() != Some(&activity)
            || self
                .viewport
                .as_ref()
                .is_some_and(|old| old.caret_size != viewport.caret_size);
        let moved = self
            .activity
            .as_ref()
            .is_some_and(|old| old.cursor != activity.cursor || owner_changed);
        let replaced = self
            .activity
            .as_ref()
            .is_some_and(|old| !owner_changed && old.primary_id != activity.primary_id);
        let previous = self.viewport.as_ref().unwrap_or(&viewport);
        let scroll = if !owner_changed && same_layout {
            previous.scroll - viewport.scroll
        } else {
            point(px(0.), px(0.))
        };
        let transition = self
            .target
            .zip(target)
            .filter(|_| {
                self.preferences.animation
                    && !activity.composing
                    && !replaced
                    && (same_layout || moved)
            })
            .map(|(from, to)| CaretTransition {
                from: Bounds::new(from, previous.caret_size),
                to: Bounds::new(to, viewport.caret_size),
                clip: if owner_changed {
                    previous.bounds
                } else {
                    viewport.bounds
                },
                scroll,
                moved,
                cross_surface: owner_changed,
            });
        update_movement(
            &mut self.movement,
            transition,
            self.preferences.trail_strength,
            now,
        );
        self.target = target;
        if !self.preferences.blink {
            self.visible = true;
            self.blink_at = None;
        } else if changed || activity.composing || self.blink_at.is_none() {
            self.visible = true;
            self.blink_at = Some(now + BLINK_INTERVAL);
        } else if self.blink_at.is_some_and(|deadline| now >= deadline) {
            self.visible = !self.visible;
            self.blink_at = Some(now + BLINK_INTERVAL);
        }
        let composing = activity.composing;
        self.activity = Some(activity);
        self.viewport = Some(viewport);
        Frame {
            visible: self.visible,
            position: self.visible.then(|| self.position()).flatten(),
            corners: self
                .visible
                .then(|| self.movement.as_ref().map(|m| m.corners))
                .flatten(),
            animating: self.movement.is_some(),
            blink_at: if composing { None } else { self.blink_at },
            cross_surface: self.movement.as_ref().is_some_and(|m| m.cross_surface),
        }
    }

    fn update_secondary(
        &mut self,
        carets: &[Caret],
        activity: &Activity,
        viewport: &Viewport,
        now: Instant,
    ) -> bool {
        let previous =
            self.viewport
                .as_ref()
                .zip(self.activity.as_ref())
                .filter(|(old, old_activity)| {
                    old_activity.owner == activity.owner
                        && old.bounds == viewport.bounds
                        && old.source_mode == viewport.source_mode
                });
        let mut animating = false;
        for caret in carets {
            let Some(state) = self.secondary.get_mut(&caret.id) else {
                self.secondary.insert(
                    caret.id,
                    SecondaryMotion {
                        head: caret.head,
                        bounds: caret.bounds,
                        movement: None,
                        seen: true,
                    },
                );
                continue;
            };
            state.seen = true;
            let animate = self.preferences.animation && !activity.composing;
            let transition = previous.filter(|_| animate).map(|(old, old_activity)| {
                let scroll = old.scroll - viewport.scroll;
                CaretTransition {
                    from: Bounds::new(state.bounds.origin + scroll, state.bounds.size),
                    to: caret.bounds,
                    clip: viewport.bounds,
                    scroll,
                    moved: state.head != caret.head || old_activity.revision != activity.revision,
                    cross_surface: false,
                }
            });
            update_movement(
                &mut state.movement,
                transition,
                self.preferences.trail_strength,
                now,
            );
            animating |= state.movement.is_some();
            state.head = caret.head;
            state.bounds = caret.bounds;
        }
        self.secondary
            .retain(|_, state| std::mem::take(&mut state.seen));
        animating
    }
}

struct CaretTransition {
    from: Bounds<Pixels>,
    to: Bounds<Pixels>,
    clip: Bounds<Pixels>,
    scroll: Point<Pixels>,
    moved: bool,
    cross_surface: bool,
}

fn update_movement(
    movement: &mut Option<Movement>,
    transition: Option<CaretTransition>,
    strength: f32,
    now: Instant,
) {
    let Some(transition) = transition else {
        *movement = None;
        return;
    };
    if let Some(active) = movement {
        active.translate(transition.scroll);
        if !active.advance(now) {
            *movement = None;
        }
    }
    if transition.from == transition.to && !transition.cross_surface {
        return;
    }
    // A layout-only change must not look like a cursor move.
    if !transition.moved {
        *movement = None;
        return;
    }
    let origin = visible_origin(
        transition.from.origin,
        transition.from.size,
        transition.clip,
    );
    if origin != transition.from.origin {
        *movement = None;
    }
    let movement = movement.get_or_insert_with(|| Movement::new(origin, transition.from.size, now));
    movement.cross_surface |= transition.cross_surface;
    movement.trail_strength = strength;
    movement.retarget(transition.to.origin, transition.to.size);
}

fn visible_origin(
    mut origin: Point<Pixels>,
    size: Size<Pixels>,
    clip: Bounds<Pixels>,
) -> Point<Pixels> {
    if !clip.contains(&origin) {
        origin.x = origin
            .x
            .clamp(clip.left(), (clip.right() - size.width).max(clip.left()));
        origin.y = origin
            .y
            .clamp(clip.top(), (clip.bottom() - size.height).max(clip.top()));
    }
    origin
}

fn paint_caret(
    bounds: Bounds<Pixels>,
    clip: Bounds<Pixels>,
    corners: Option<[Point<Pixels>; 4]>,
    content: Option<&BlockContent>,
    color: gpui::Rgba,
    window: &mut Window,
    cx: &mut Context<super::Editor>,
) {
    window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
        if let Some(corners) = corners {
            let mut path = PathBuilder::fill();
            path.add_polygon(&corners, true);
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
                // The covered content belongs to the destination, not the trail.
                if let Some(content) = content
                    && overlaps_target(&corners, bounds)
                {
                    content.paint(bounds, window, cx);
                }
                return;
            }
        }
        window.paint_quad(fill(bounds, color));
        if let Some(content) = content {
            content.paint(bounds, window, cx);
        }
    });
}

impl super::Editor {
    pub(crate) fn paint_cursor_overlay(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let preferences = settings::get(cx);
        self.cursor_manager.configure(
            preferences.cursor_blink,
            preferences.cursor_animation && !cx.reduce_motion(),
            preferences.cursor_trail_strength,
        );
        let target = self.cursor_targets.focused(window).filter(|_| {
            window.is_window_active()
                && self.mermaid_inspector.is_none()
                && self.context_menu.is_none()
        });
        let clip = target.as_ref().map_or(bounds, |t| t.viewport.clip);
        let surface_bounds = target.as_ref().map_or(bounds, |t| t.viewport.bounds);
        let caret_size = target
            .as_ref()
            .map_or(size(px(CARET_WIDTH), px(self.line_height())), |t| {
                t.viewport.caret_size
            });
        let secondary_animating = target.as_ref().is_some_and(|target| {
            self.cursor_manager.update_secondary(
                &target.additional,
                &target.activity,
                &target.viewport,
                now,
            )
        });
        let frame = if let Some(target) = &target {
            self.cursor_manager.update_set(
                target.position,
                !target.additional.is_empty(),
                target.activity.clone(),
                target.viewport.clone(),
                now,
            )
        } else {
            self.cursor_manager.suspend()
        };
        if (frame.animating || secondary_animating) && !self.cursor_manager.frame_pending {
            self.cursor_manager.frame_pending = true;
            let editor = cx.weak_entity();
            window.on_next_frame(move |_, cx| {
                let _ = editor.update(cx, |editor, cx| {
                    editor.cursor_manager.frame_pending = false;
                    cx.notify();
                });
            });
        }
        if self.cursor_manager.wake.as_ref().map(|(at, _)| *at) != frame.blink_at {
            self.cursor_manager.wake = frame.blink_at.map(|at| {
                let task = cx.spawn(async move |editor, cx| {
                    cx.background_executor()
                        .timer(at.saturating_duration_since(now))
                        .await;
                    let _ = editor.update(cx, |editor, cx| {
                        editor.cursor_manager.wake = None;
                        cx.notify();
                    });
                });
                (at, task)
            });
        }
        let color = rgb(self.document_theme(cx).caret);
        if frame.visible
            && let Some(target) = &target
        {
            for caret in target.additional.iter() {
                let movement = self
                    .cursor_manager
                    .secondary
                    .get(&caret.id)
                    .and_then(|state| state.movement.as_ref());
                paint_caret(
                    caret.bounds,
                    if movement.is_some() {
                        surface_bounds
                    } else {
                        caret.clip
                    },
                    movement.map(|m| m.corners),
                    caret.block_content.as_ref(),
                    color,
                    window,
                    cx,
                );
            }
        }
        if let Some(position) = frame.position {
            let clip = frame.paint_clip(clip, surface_bounds, bounds);
            let destination = target.as_ref().and_then(|t| t.position).unwrap_or(position);
            paint_caret(
                Bounds::new(destination, caret_size),
                clip,
                frame.corners,
                target.as_ref().and_then(|t| t.block_content.as_ref()),
                color,
                window,
                cx,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    fn activity(cursor: usize) -> Activity {
        Activity {
            owner: Owner::Document,
            revision: 0,
            cursor,
            anchor: cursor,
            primary_id: 1,
            cursor_set_epoch: 0,
            composing: false,
        }
    }

    fn viewport() -> Viewport {
        Viewport {
            bounds: Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.))),
            clip: Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.))),
            scroll: point(px(0.), px(0.)),
            caret_size: size(px(CARET_WIDTH), px(CARET_HEIGHT)),
            source_mode: false,
        }
    }

    #[test]
    fn changing_caret_shape_restarts_blink_without_movement() {
        let mut manager = CursorManager::default();
        let now = Instant::now();
        let origin = Some(point(px(10.), px(20.)));
        manager.update(origin, activity(0), viewport(), now);
        assert!(
            manager
                .update(origin, activity(0), viewport(), now + BLINK_INTERVAL)
                .position
                .is_none()
        );
        let mut block = viewport();
        block.caret_size = size(px(16.), px(CARET_HEIGHT));
        let frame = manager.update(origin, activity(0), block, now + BLINK_INTERVAL);
        assert_eq!(frame.position, origin);
        assert!(!frame.animating);
        assert_eq!(frame.blink_at, Some(now + BLINK_INTERVAL * 2));
    }

    #[test]
    fn caret_set_shares_one_blink_even_when_primary_is_offscreen() {
        let mut manager = CursorManager::default();
        manager.configure(true, false, 0.);
        let now = Instant::now();
        let primary = Some(point(px(10.), px(20.)));
        let initial = manager.update_set(primary, true, activity(0), viewport(), now);
        assert!(initial.visible);
        assert_eq!(initial.position, primary);
        let hidden =
            manager.update_set(primary, true, activity(0), viewport(), now + BLINK_INTERVAL);
        assert!(!hidden.visible);
        assert!(hidden.position.is_none());

        let secondary_only = manager.update_set(
            None,
            true,
            activity(0),
            viewport(),
            now + BLINK_INTERVAL * 2,
        );
        assert!(secondary_only.visible);
        assert!(secondary_only.position.is_none());
        assert_eq!(secondary_only.blink_at, Some(now + BLINK_INTERVAL * 3));
        let hidden = manager.update_set(
            None,
            true,
            activity(0),
            viewport(),
            now + BLINK_INTERVAL * 3,
        );
        assert!(!hidden.visible);

        let mut changed = activity(0);
        changed.cursor_set_epoch += 1;
        let reset =
            manager.update_set(primary, true, changed, viewport(), now + BLINK_INTERVAL * 3);
        assert!(reset.visible);
        assert_eq!(reset.position, primary);
    }

    #[test]
    fn secondary_animations_are_keyed_by_id_and_do_not_require_primary_movement() {
        let now = Instant::now();
        let viewport = viewport();
        let activity = activity(11);
        let mut manager = CursorManager::default();
        let caret = |id, head, x, y| Caret {
            id,
            head,
            bounds: Bounds::new(point(px(x), px(y)), viewport.caret_size),
            clip: viewport.clip,
            block_content: None,
        };
        let start = [caret(2, 2, 10., 20.), caret(3, 7, 40., 40.)];
        assert!(!manager.update_secondary(&start, &activity, &viewport, now));
        manager.update_set(None, true, activity.clone(), viewport.clone(), now);
        let next = [caret(3, 9, 30., 40.), caret(2, 8, 60., 20.)];
        assert!(manager.update_secondary(
            &next,
            &activity,
            &viewport,
            now + Duration::from_millis(16)
        ));
        for (old, new) in start.iter().zip(next.iter().rev()) {
            let motion = manager.secondary[&old.id].movement.as_ref().unwrap();
            assert_eq!(motion.corners[0], old.bounds.origin);
            assert_eq!(motion.to, new.bounds.origin);
        }
        let frame = manager.update_set(
            None,
            true,
            activity.clone(),
            viewport.clone(),
            now + Duration::from_millis(16),
        );
        assert!(frame.visible && !frame.animating);
        manager.configure(true, false, 1.);
        assert!(!manager.update_secondary(
            &next[..1],
            &activity,
            &viewport,
            now + Duration::from_millis(32)
        ));
        assert!(!manager.secondary.contains_key(&2));
        assert!(manager.secondary[&3].movement.is_none());
    }

    #[gpui::test]
    fn secondary_targets_keep_their_identity_when_only_the_secondary_moves(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::IntoElement;
        cx.update(theme::init);
        let (editor, visual) =
            crate::basic_shortcut_tests::focused_editor(cx, "cat long\ncat", |e| {
                e.source_mode = true;
                e.vim.set_mode(Some(crate::vim::Mode::Normal));
                (e.anchor, e.cursor) = (9, 9);
            });
        visual.update(|window, _| window.activate_window());
        let draw = |visual: &mut gpui::VisualTestContext| {
            visual.draw(point(px(0.), px(0.)), size(px(900.), px(500.)), |_, _| {
                editor.clone().into_any_element()
            });
        };
        draw(visual);
        visual.simulate_keystrokes("g a escape");
        draw(visual);
        let (id, origin) = visual.update(|window, cx| {
            let e = editor.read(cx);
            let target = e.cursor_targets.focused(window).unwrap();
            (target.additional[0].id, target.additional[0].bounds.origin)
        });
        visual.simulate_keystrokes("$");
        draw(visual);
        visual.update(|window, cx| {
            let e = editor.read(cx);
            let target = e.cursor_targets.focused(window).unwrap();
            let caret = &target.additional[0];
            assert_eq!(caret.id, id);
            assert_eq!(e.cursor, 11);
            assert_ne!(origin, caret.bounds.origin);
        });
        visual.update(|_, cx| cx.set_reduce_motion(true));
        draw(visual);
        editor.read_with(visual, |e, _| {
            assert!(e.cursor_manager.secondary[&id].movement.is_none());
        });
        visual.simulate_keystrokes("escape");
        draw(visual);
        editor.read_with(visual, |e, _| {
            assert!(e.cursor_manager.secondary.is_empty())
        });
    }

    #[gpui::test]
    fn secondary_targets_use_the_same_vim_shape_in_each_mode(cx: &mut gpui::TestAppContext) {
        use gpui::IntoElement;
        cx.update(theme::init);
        let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, "cat\ncat", |e| {
            e.vim.set_mode(Some(crate::vim::Mode::Normal));
        });
        for (keys, block) in [
            ("g l", true),
            ("escape", true),
            ("i", false),
            ("escape", true),
        ] {
            visual.draw(point(px(0.), px(0.)), size(px(900.), px(500.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.simulate_keystrokes(keys);
            visual.draw(point(px(0.), px(0.)), size(px(900.), px(500.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.update(|window, cx| {
                let target = editor.read(cx).cursor_targets.focused(window).unwrap();
                assert_eq!(target.additional.len(), 1, "{keys}");
                assert_eq!(target.block_content.is_some(), block, "{keys}");
                assert_eq!(
                    target.additional[0].block_content.is_some(),
                    block,
                    "{keys}"
                );
            });
        }
    }

    #[gpui::test]
    fn multicursor_tracks_visible_carets_across_screens(cx: &mut gpui::TestAppContext) {
        use gpui::{ScrollDelta, ScrollEvent};

        cx.update(theme::init);
        // Three matches on separate screens, including one inside a wrapped row.
        let source = format!(
            "cat\n{}cat {}\ncat",
            "word ".repeat(260),
            "tail ".repeat(360)
        );
        let (editor, visual) = crate::basic_shortcut_tests::focused_editor(cx, &source, |_| {});
        visual.update(|window, _| window.activate_window());
        visual.simulate_resize(size(px(640.), px(300.)));
        visual.simulate_keystrokes("ctrl-f2");
        let (wrapped, offset, half_line, pointer) = visual.update(|window, cx| {
            let e = editor.read(cx);
            let target = e.cursor_targets.focused(window).unwrap();
            assert!(target.position.is_some());
            assert!(target.additional.is_empty());
            let [wrapped, _] = e.explicit_cursors() else {
                panic!("expected both offscreen matches to be selected");
            };
            let wrapped = wrapped.endpoints;
            let byte = e.buffer.rope().char_to_byte(wrapped.head);
            let row = e.painted.iter().find(|row| row.contains(byte)).unwrap();
            let y = row.position(byte).y;
            assert!(y > target.viewport.bounds.bottom());
            (
                wrapped.id,
                y - target.viewport.bounds.top(),
                px(row.layout.line_height()) / 2.,
                target.viewport.bounds.center(),
            )
        });
        let scroll = |visual: &mut gpui::VisualTestContext, delta: Pixels| {
            visual.simulate_event(ScrollEvent {
                position: pointer,
                delta: ScrollDelta::Pixels(point(px(0.), -delta)),
                ..Default::default()
            });
        };

        scroll(visual, offset + half_line);
        visual.update(|window, cx| {
            let e = editor.read(cx);
            let target = e.cursor_targets.focused(window).unwrap();
            assert!(target.position.is_none());
            let [caret] = target.additional.as_ref() else {
                panic!("expected the partially visible wrapped caret");
            };
            assert_eq!(caret.id, wrapped);
            assert!(caret.bounds.top() < target.viewport.bounds.top());
            assert!(caret.bounds.bottom() > target.viewport.bounds.top());
            assert!(e.cursor_manager.secondary.contains_key(&wrapped));
        });

        scroll(visual, half_line + px(1.));
        visual.update(|window, cx| {
            let target = editor.read(cx).cursor_targets.focused(window).unwrap();
            assert!(target.position.is_none() && target.additional.is_empty());
        });

        scroll(visual, px(1_000_000.));
        visual.update(|window, cx| {
            let e = editor.read(cx);
            let target = e.cursor_targets.focused(window).unwrap();
            assert!(target.position.is_none());
            assert_eq!(target.additional.len(), 1);
            assert_eq!(
                target.additional[0].id,
                e.explicit_cursors()[1].endpoints.id
            );
            assert_eq!(e.cursor_endpoints().count(), 3);
        });

        scroll(visual, px(-1_000_000.));
        scroll(visual, half_line);
        visual.update(|window, cx| {
            let target = editor.read(cx).cursor_targets.focused(window).unwrap();
            assert!(target.additional.is_empty());
            let origin = target
                .position
                .expect("expected the partially visible primary caret");
            assert!(origin.y < target.viewport.bounds.top());
            assert!(origin.y + target.viewport.caret_size.height > target.viewport.bounds.top());
        });

        visual.simulate_input("dog");
        visual.update(|window, cx| {
            assert_eq!(
                editor.read(cx).buffer.rope().to_string(),
                source.replace("cat", "dog")
            );
            window.remove_window();
        });
    }

    #[test]
    fn disabling_cursor_preferences_snaps_cancels_and_keeps_visible() {
        let mut manager = CursorManager::default();
        let now = Instant::now();
        let start = point(px(10.), px(20.));
        let end = point(px(100.), px(20.));
        manager.update(Some(start), activity(0), viewport(), now);
        let moving = manager.update(
            Some(end),
            activity(1),
            viewport(),
            now + Duration::from_millis(16),
        );
        assert!(moving.animating);
        manager.configure(false, false, 1.0);
        let frame = manager.update(
            Some(end),
            activity(1),
            viewport(),
            now + Duration::from_secs(2),
        );
        assert_eq!(frame.position, Some(end));
        assert!(!frame.animating);
        assert!(frame.corners.is_none() && frame.blink_at.is_none() && manager.wake.is_none());
        let frame = manager.update(
            Some(end),
            activity(1),
            viewport(),
            now + Duration::from_secs(10),
        );
        assert_eq!(frame.position, Some(end));
        assert!(frame.blink_at.is_none());
        manager.configure(true, true, 1.0);
        let resumed = manager.update(
            Some(end),
            activity(1),
            viewport(),
            now + Duration::from_secs(11),
        );
        assert!(resumed.blink_at.is_some());
        assert!(!resumed.animating);
        assert!(
            manager
                .update(
                    Some(start),
                    activity(2),
                    viewport(),
                    now + Duration::from_millis(11016)
                )
                .animating
        );
    }

    #[test]
    fn blink_and_animation_switches_are_independent() {
        let now = Instant::now();
        for (blink, animation) in [(false, true), (true, false), (false, false), (true, true)] {
            let mut manager = CursorManager::default();
            manager.configure(blink, animation, 1.0);
            manager.update(Some(point(px(10.), px(20.))), activity(0), viewport(), now);
            let frame = manager.update(
                Some(point(px(100.), px(20.))),
                activity(1),
                viewport(),
                now + Duration::from_millis(16),
            );
            assert_eq!(frame.animating, animation);
            assert_eq!(frame.blink_at.is_some(), blink);
            let hidden =
                manager.update(None, activity(1), viewport(), now + Duration::from_secs(1));
            assert!(hidden.position.is_none() && hidden.blink_at.is_none() && !hidden.animating);
        }
    }

    #[gpui::test]
    fn live_settings_cancel_editor_and_find_cursor_work(cx: &mut gpui::TestAppContext) {
        use gpui::IntoElement;
        let dir = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            theme::init(cx);
            settings::init_at(dir.path().join("settings.json"), cx);
        });
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let editor = super::super::Editor::empty(cx);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.update(|window, _| window.activate_window());
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.simulate_input("text");
        visual.update(|_, cx| {
            assert!(editor.read(cx).cursor_manager.wake.is_some());
            settings::update(cx, |value| {
                value.cursor_blink = false;
                value.cursor_animation = false;
            });
        });
        visual.run_until_parked();
        visual.simulate_keystrokes("left ctrl-f");
        visual.simulate_input("text");
        visual.update(|_, cx| {
            let manager = &editor.read(cx).cursor_manager;
            assert!(manager.visible);
            assert!(manager.wake.is_none() && manager.movement.is_none());
            assert!(manager.activity.as_ref().unwrap().owner == Owner::Find);
        });
        visual.simulate_keystrokes("escape");
        visual.update(|_, cx| settings::update(cx, |value| value.cursor_blink = true));
        visual.run_until_parked();
        visual.update(|window, cx| {
            assert!(editor.read(cx).cursor_manager.wake.is_some());
            window.remove_window();
        });
    }

    #[test]
    fn animated_block_reveals_text_only_at_destination() {
        let block = size(px(16.), px(34.));
        let target = Bounds::new(point(px(100.), px(100.)), block);
        assert!(!overlaps_target(
            &corners(point(px(0.), px(0.)), block),
            target
        ));
        assert!(overlaps_target(
            &corners(point(px(95.), px(100.)), block),
            target
        ));
        assert!(overlaps_target(&corners(target.origin, block), target));
    }

    #[gpui::test]
    fn block_width_at_soft_wrap_uses_unwrapped_advance(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let (_, visual) = cx.add_window_view(|_, cx| super::super::Editor::empty(cx));
        visual.update(|window, cx| {
            let layout = editor_layout::TextLayout::new(
                &language::RichLine {
                    text: "WWWWWW".into(),
                    ..Default::default()
                },
                0,
                false,
                false,
                px(28.),
                language::Alignment::Left,
                window,
                &theme::theme(cx),
            );
            let byte = (0..5)
                .find(|i| layout.position(i + 1).y > layout.position(*i).y)
                .expect("narrow text must wrap");
            let (width, _) = layout.block_cursor(byte, rgb(0).into(), window);
            assert!((width - layout.unwrapped_width() / 6.).abs() < px(0.01));
            assert!(width < px(28.));
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn empty_block_width_is_one_monospace_cell_in_every_text_style(cx: &mut gpui::TestAppContext) {
        cx.update(theme::init);
        let (_, visual) = cx.add_window_view(|_, cx| super::super::Editor::empty(cx));
        visual.update(|window, cx| {
            let font = window
                .text_system()
                .resolve_font(&gpui::font("DejaVu Sans Mono"));
            let expected = window.text_system().em_advance(font, px(14.)).unwrap();
            for (heading, monospace, code) in [
                (0, false, false),
                (1, false, false),
                (2, false, false),
                (3, false, false),
                (0, true, false),
                (0, false, true),
            ] {
                for source in ["", "W"] {
                    let layout = editor_layout::TextLayout::new(
                        &language::RichLine {
                            text: source.into(),
                            code,
                            ..Default::default()
                        },
                        heading,
                        monospace,
                        false,
                        px(800.),
                        language::Alignment::Left,
                        window,
                        &theme::theme(cx),
                    );
                    let (width, _) = layout.block_cursor(source.len(), rgb(0).into(), window);
                    assert!(
                        (width - expected).abs() < px(0.01),
                        "heading={heading} monospace={monospace} code={code} source={source:?}"
                    );
                    if !source.is_empty() {
                        let (width, _) = layout.block_cursor(0, rgb(0).into(), window);
                        assert_eq!(width, layout.unwrapped_width());
                    }
                }
            }
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn vim_block_tracks_displayed_graphemes_and_leaves_inputs_as_bars(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::super::Editor;
        use gpui::IntoElement;
        cx.update(theme::init);
        for (source, source_mode, position, glyph) in [
            ("iW中e\u{301}👩‍💻", true, 0, "i"),
            ("iW中e\u{301}👩‍💻", true, 1, "W"),
            ("iW中e\u{301}👩‍💻", true, 2, "中"),
            ("iW中e\u{301}👩‍💻", true, 3, "e\u{301}"),
            ("iW中e\u{301}👩‍💻", true, 5, "👩‍💻"),
            ("**bold**", false, 2, "b"),
            ("", true, 0, " "),
            ("", false, 0, " "),
        ] {
            let (editor, visual) = cx.add_window_view(|_, cx| {
                let mut editor = Editor::with_contents(None, source, cx);
                editor.source_mode = source_mode;
                editor.cursor = position;
                editor.anchor = position;
                editor
            });
            visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            for (key, block) in [
                ("f6", true),
                ("v", true),
                ("shift-v", true),
                ("escape i", false),
                ("f6", false),
            ] {
                visual.simulate_keystrokes(key);
                visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                    editor.clone().into_any_element()
                });
                visual.update(|window, cx| {
                    let editor = editor.read(cx);
                    let target = editor.cursor_targets.focused(window).unwrap();
                    assert_eq!(
                        matches!(target.block_content, Some(BlockContent::Text(_))),
                        block,
                        "{source}: {key}"
                    );
                    let byte = editor.buffer.rope().char_to_byte(editor.cursor);
                    let row = editor
                        .painted
                        .iter()
                        .rev()
                        .find(|row| row.contains(byte))
                        .unwrap();
                    let caret_height = row.layout.line_height();
                    if let Some(BlockContent::Text(_)) = target.block_content {
                        let display = row.projection.source_to_display(byte - row.source_byte);
                        if !glyph.trim().is_empty() {
                            assert!(row.projection.rich.text[display..].starts_with(glyph));
                            assert_eq!(
                                target.viewport.caret_size.width,
                                row.layout.position(display + glyph.len()).x
                                    - row.layout.position(display).x
                            );
                        }
                        assert!(target.viewport.caret_size.width > px(2.));
                        assert_eq!(target.viewport.caret_size.height, px(caret_height));
                    } else {
                        assert_eq!(target.viewport.caret_size, size(px(2.), px(caret_height)));
                    }
                    assert_eq!(target.position.unwrap().y, row.position(byte).y);
                    if source.is_empty() && block {
                        let font = window
                            .text_system()
                            .resolve_font(&gpui::font("DejaVu Sans Mono"));
                        let em = window.text_system().em_advance(font, px(14.)).unwrap();
                        assert!((target.viewport.caret_size.width - em).abs() < px(0.01));
                    }
                });
            }
            visual.simulate_keystrokes("f6 ctrl-f");
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.update(|window, cx| {
                let target = editor.read(cx).cursor_targets.focused(window).unwrap();
                assert!(target.activity.owner == Owner::Find);
                assert!(target.block_content.is_none());
                assert_eq!(target.viewport.caret_size.width, px(2.));
            });
            visual.update(|window, _| window.remove_window());
        }
    }

    #[test]
    fn movement_retargets_without_jumping_and_finishes() {
        let mut manager = CursorManager::default();
        let now = Instant::now();
        let origin = point(px(0.), px(0.));
        let target = point(px(100.), px(34.));
        assert_eq!(
            manager
                .update(Some(origin), activity(0), viewport(), now)
                .position,
            Some(origin)
        );
        let start = manager.update(Some(target), activity(1), viewport(), now);
        assert_eq!(start.position, Some(origin));
        assert!(start.animating);
        let midway = now + Duration::from_millis(16);
        let position = manager
            .update(Some(target), activity(1), viewport(), midway)
            .position;
        assert!(position.unwrap().x > origin.x && position.unwrap().x < target.x);
        assert_eq!(
            manager
                .update(Some(origin), activity(2), viewport(), midway)
                .position,
            position
        );
        for frame in 1..40 {
            manager.update(
                Some(origin),
                activity(2),
                viewport(),
                midway + Duration::from_millis(frame * 16),
            );
        }
        let done = manager.update(
            Some(origin),
            activity(2),
            viewport(),
            midway + Duration::from_millis(640),
        );
        // Movement has settled even if the independent blink timer is off.
        assert_eq!(manager.position(), Some(origin));
        assert!(!done.animating);
    }

    #[test]
    fn blink_activity_disable_and_composition() {
        let mut manager = CursorManager::default();
        let now = Instant::now();
        let target = Some(point(px(10.), px(20.)));
        assert_eq!(
            manager
                .update(target, activity(0), viewport(), now)
                .position,
            target
        );
        assert_eq!(
            manager
                .update(target, activity(0), viewport(), now + BLINK_INTERVAL)
                .position,
            None
        );
        assert_eq!(
            manager
                .update(target, activity(1), viewport(), now + BLINK_INTERVAL)
                .position,
            target
        );
        let mut composing = activity(1);
        composing.composing = true;
        let frame = manager.update(target, composing, viewport(), now + BLINK_INTERVAL * 3);
        assert_eq!(frame.position, target);
        assert!(frame.blink_at.is_none());
        assert!(
            manager
                .update(None, activity(1), viewport(), now)
                .blink_at
                .is_none()
        );
        let frame = manager.update(target, activity(1), viewport(), now);
        assert_eq!(frame.position, target);
        assert!(!frame.animating);
    }

    #[test]
    fn trail_strength_controls_deformation_and_zero_stays_rigid() {
        let now = Instant::now();
        let caret_size = viewport().caret_size;
        let origin = point(px(200.), px(200.));
        for delta in [
            point(px(8.), px(0.)),
            point(px(100.), px(0.)),
            point(px(-100.), px(0.)),
            point(px(0.), px(100.)),
            point(px(0.), px(-100.)),
            point(px(100.), px(100.)),
        ] {
            let mut previous_spread = -1.;
            for strength in [0., 0.25, 0.5, 0.75, 1.] {
                let mut movement = Movement::new(origin, caret_size, now);
                movement.trail_strength = strength;
                movement.retarget(origin + delta, caret_size);
                assert!(movement.advance(now + Duration::from_millis(8)));
                let offsets: Vec<_> = movement
                    .corners
                    .iter()
                    .zip(corners(origin, caret_size))
                    .map(|(corner, start)| *corner - start)
                    .collect();
                let spread = offsets
                    .iter()
                    .map(|offset| {
                        let d = *offset - offsets[0];
                        f32::from(d.x).hypot(f32::from(d.y))
                    })
                    .fold(0_f32, f32::max);
                if strength == 0. {
                    assert!(spread < 0.001);
                    assert_ne!(movement.corners, corners(origin + delta, caret_size));
                }
                assert!(spread >= previous_spread);
                previous_spread = spread;
            }
        }
    }

    #[test]
    fn changing_strength_clears_old_deformation_and_animation_remains_independent() {
        let now = Instant::now();
        let mut manager = CursorManager::default();
        manager.update(Some(point(px(20.), px(20.))), activity(0), viewport(), now);
        manager.update(Some(point(px(200.), px(20.))), activity(1), viewport(), now);
        assert!(manager.movement.is_some());
        manager.configure(true, true, 0.);
        assert!(manager.movement.is_none());
        manager.update(Some(point(px(100.), px(20.))), activity(2), viewport(), now);
        assert_eq!(manager.movement.as_ref().unwrap().lengths, [0.02; 4]);
        manager.configure(true, false, 0.5);
        let frame = manager.update(Some(point(px(150.), px(20.))), activity(3), viewport(), now);
        assert!(!frame.animating);
        assert_eq!(frame.position, Some(point(px(150.), px(20.))));
    }

    #[test]
    fn leading_edges_stretch_in_all_directions_and_settle() {
        let now = Instant::now();
        let origin = point(px(200.), px(200.));
        for (dx, dy, leading, trailing) in [
            (100., 0., 1, 0),
            (-100., 0., 0, 1),
            (0., 100., 2, 1),
            (0., -100., 1, 2),
            (100., 100., 2, 0),
        ] {
            let target = origin + point(px(dx), px(dy));
            let mut movement = Movement::new(origin, viewport().caret_size, now);
            movement.retarget(target, viewport().caret_size);
            assert!(movement.advance(now + Duration::from_millis(16)));
            let destinations = corners(target, viewport().caret_size);
            let error = |i: usize| {
                let delta = destinations[i] - movement.corners[i];
                f32::from(delta.x).hypot(f32::from(delta.y))
            };
            assert!(error(leading) < error(trailing), "{dx}, {dy}");
            let mut active = true;
            for frame in 2..40 {
                active = movement.advance(now + Duration::from_millis(frame * 16));
            }
            assert!(!active);
        }
    }

    #[test]
    fn long_axis_moves_keep_edges_parallel() {
        let now = Instant::now();
        let origin = point(px(200.), px(200.));
        for caret_size in [viewport().caret_size, size(px(12.), px(20.))] {
            for (dx, dy) in [(600., 0.), (-600., 0.), (0., 600.), (0., -600.)] {
                let target = origin + point(px(dx), px(dy));
                let mut movement = Movement::new(origin, caret_size, now);
                movement.retarget(target, caret_size);
                for frame in 1..40 {
                    movement.advance(now + Duration::from_millis(frame * 16));
                    let [tl, tr, br, bl] = movement.corners;
                    assert_eq!(tl.y, tr.y, "{dx}, {dy}: top edge");
                    assert_eq!(bl.y, br.y, "{dx}, {dy}: bottom edge");
                    assert_eq!(tl.x, bl.x, "{dx}, {dy}: left edge");
                    assert_eq!(tr.x, br.x, "{dx}, {dy}: right edge");
                    if dx == 0. {
                        assert_eq!(tl.x, origin.x);
                        assert_eq!(tr.x, origin.x + caret_size.width);
                    } else {
                        assert_eq!(tl.y, origin.y);
                        assert_eq!(bl.y, origin.y + caret_size.height);
                    }
                }
            }
        }
    }

    #[test]
    fn short_retargets_keep_velocity_and_long_frame_snaps() {
        let now = Instant::now();
        let mut movement = Movement::new(point(px(0.), px(0.)), viewport().caret_size, now);
        movement.retarget(point(px(8.), px(0.)), viewport().caret_size);
        movement.advance(now + Duration::from_millis(16));
        let positions = movement.corners;
        let velocities = movement.velocity;
        assert_ne!(velocities[0].x, px(0.));
        movement.retarget(point(px(16.), px(0.)), viewport().caret_size);
        assert_eq!(movement.corners, positions);
        assert_eq!(movement.velocity, velocities);
        assert!(!movement.advance(now + Duration::from_secs(2)));
        assert_eq!(movement.corners, corners(movement.to, movement.size));
    }

    #[test]
    fn entering_cells_keeps_origin_and_clips_only_after_settling() {
        let now = Instant::now();
        let overlay = Bounds::new(point(px(0.), px(0.)), size(px(1000.), px(800.)));
        let mut cell = viewport();
        cell.clip = Bounds::new(point(px(300.), px(200.)), size(px(200.), px(60.)));
        let target = point(px(400.), px(210.));
        let origin = point(px(100.), px(100.));

        // Cover prose -> cell as well as one cell -> another cell.
        for previous_clip in [
            viewport().bounds,
            Bounds::new(point(px(80.), px(80.)), size(px(120.), px(60.))),
        ] {
            let mut manager = CursorManager::default();
            let mut previous = viewport();
            previous.clip = previous_clip;
            manager.update(Some(origin), activity(0), previous, now);
            let frame = manager.update(Some(target), activity(1), cell.clone(), now);
            assert!(frame.animating);
            assert_eq!(frame.position, Some(origin));
            assert_eq!(frame.corners, Some(corners(origin, cell.caret_size)));
            assert_eq!(
                frame.paint_clip(cell.clip, cell.bounds, overlay),
                cell.bounds
            );
            for index in 1..40 {
                manager.update(
                    Some(target),
                    activity(1),
                    cell.clone(),
                    now + Duration::from_millis(index * 16),
                );
            }
            let settled = manager.update(
                Some(target),
                activity(1),
                cell.clone(),
                now + Duration::from_millis(640),
            );
            assert!(!settled.animating);
            assert_eq!(manager.position(), Some(target));
            assert_eq!(
                settled.paint_clip(cell.clip, cell.bounds, overlay),
                cell.clip
            );
        }
    }

    #[gpui::test]
    fn selected_code_object_has_no_caret(cx: &mut gpui::TestAppContext) {
        use super::super::Editor;
        use gpui::IntoElement;
        cx.update(theme::init);
        let source = "- parent\n```\nbody\n```\nafter";
        let (editor, visual) = cx.add_window_view(|_, cx| {
            let mut e = Editor::with_contents(None, source, cx);
            e.anchor = e.buffer.rope().line_to_char(1);
            e.cursor = e.buffer.rope().line_to_char(4);
            e
        });
        visual.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
        for indent in [false, true] {
            if indent {
                visual.simulate_keystrokes("tab");
            }
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.update(|window, cx| {
                let target = editor.read(cx).cursor_targets.focused(window).unwrap();
                assert!(target.position.is_none());
            });
        }
        visual.update(|_, cx| editor.update(cx, |e, _| e.cursor += 1));
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|window, cx| {
            let target = editor.read(cx).cursor_targets.focused(window).unwrap();
            assert!(target.position.is_some());
        });
    }

    #[test]
    fn offscreen_jump_enters_from_viewport_edge() {
        let mut manager = CursorManager::default();
        let now = Instant::now();
        let origin = point(px(100.), px(100.));
        manager.update(Some(origin), activity(0), viewport(), now);
        let mut scrolled = viewport();
        scrolled.scroll.y = px(1000.);
        let hidden = manager.update(None, activity(0), scrolled.clone(), now);
        assert!(hidden.position.is_none());
        assert!(hidden.blink_at.is_none());
        assert_eq!(manager.target, Some(point(px(100.), px(-900.))));
        let target = point(px(200.), px(200.));
        let frame = manager.update(Some(target), activity(100), scrolled.clone(), now);
        assert!(frame.animating);
        assert_eq!(frame.position, Some(point(px(100.), scrolled.clip.top())));
        assert!(!frame.cross_surface);
        let next = manager.update(
            Some(target),
            activity(100),
            scrolled,
            now + Duration::from_millis(16),
        );
        assert!(next.corners.unwrap().iter().any(|p| p.y > px(0.)));
    }

    #[test]
    fn blink_hidden_cursor_and_focus_handoff_animate() {
        let mut manager = CursorManager::default();
        let now = Instant::now();
        let origin = point(px(400.), px(300.));
        manager.update(Some(origin), activity(0), viewport(), now);
        assert!(
            manager
                .update(Some(origin), activity(0), viewport(), now + BLINK_INTERVAL)
                .position
                .is_none()
        );
        let mut find = activity(0);
        find.owner = Owner::Find; // Same character offset, different owner.
        let mut field = viewport();
        field.bounds = Bounds::new(point(px(100.), px(10.)), size(px(300.), px(20.)));
        field.clip = field.bounds;
        field.caret_size = size(px(2.), px(18.));
        let target = point(px(120.), px(11.));
        let frame = manager.update(
            Some(target),
            find.clone(),
            field.clone(),
            now + BLINK_INTERVAL,
        );
        assert!(frame.animating && frame.cross_surface);
        assert_eq!(frame.corners, Some(corners(origin, viewport().caret_size)));
        for i in 1..40 {
            manager.update(
                Some(target),
                find.clone(),
                field.clone(),
                now + BLINK_INTERVAL + Duration::from_millis(i * 16),
            );
        }
        assert!(manager.movement.is_none());
        assert_eq!(manager.position(), Some(target));
        // Returning to the document inherits the field's shorter geometry.
        let frame = manager.update(
            Some(origin),
            activity(0),
            viewport(),
            now + Duration::from_secs(2),
        );
        assert!(frame.cross_surface);
        assert_eq!(frame.corners, Some(corners(target, field.caret_size)));
    }

    #[gpui::test]
    fn editor_find_replace_share_overlay_and_keep_input_coordinates(cx: &mut gpui::TestAppContext) {
        use gpui::{EntityInputHandler, IntoElement};
        cx.update(theme::init);
        let (editor, visual) = cx.add_window_view(|_, cx| {
            super::super::Editor::with_contents(None, "first line\nsecond line\nthird line", cx)
        });
        visual.update(|window, cx| {
            window.activate_window();
            window.focus(&editor.read(cx).focus.clone(), cx);
        });
        visual.run_until_parked();
        visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
            editor.clone().into_any_element()
        });
        visual.update(|window, cx| {
            let editor = editor.read(cx);
            assert!(
                editor.cursor_manager.target.is_some(),
                "active={}, focused={}, targets={}, published={:?}",
                window.is_window_active(),
                editor.focus.is_focused(window),
                editor.cursor_targets.0.borrow().len(),
                editor
                    .cursor_targets
                    .focused(window)
                    .and_then(|t| t.position)
            );
        });
        for (key, owner) in [
            ("ctrl-f", Owner::Find),
            ("ctrl-h", Owner::Find),
            ("tab", Owner::Replace),
            ("escape", Owner::Document),
        ] {
            visual.simulate_keystrokes(key);
            visual.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                editor.clone().into_any_element()
            });
            visual.update(|window, cx| {
                editor.update(cx, |editor, cx| {
                    let target = editor.cursor_targets.focused(window).unwrap();
                    assert!(target.activity.owner == owner);
                    assert!(editor.cursor_manager.activity.as_ref().unwrap().owner == owner);
                    assert_eq!(
                        editor.buffer.rope().to_string(),
                        "first line\nsecond line\nthird line"
                    );
                    if owner == Owner::Document {
                        let ime = editor
                            .bounds_for_range(0..0, target.viewport.bounds, window, cx)
                            .unwrap();
                        assert_eq!(ime.origin.x, target.position.unwrap().x);
                    }
                });
            });
        }
    }

    #[test]
    fn scrolling_and_relayout_snap() {
        let mut manager = CursorManager::default();
        let now = Instant::now();
        let origin = Some(point(px(0.), px(0.)));
        let target = Some(point(px(100.), px(34.)));
        manager.update(origin, activity(0), viewport(), now);
        let frame = manager.update(target, activity(0), viewport(), now);
        assert_eq!(frame.position, target);
        assert!(!frame.animating);
        let mut scrolled = viewport();
        scrolled.scroll.y = px(100.);
        let frame = manager.update(origin, activity(0), scrolled, now);
        assert_eq!(frame.position, origin);
        assert!(!frame.animating);
    }
}
