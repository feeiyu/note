//! The explicit tool and Alt-marquee share one gesture. The active tool
//! stays unchanged throughout, including while the final selection is pending.
use super::*;
use std::sync::Arc;

impl Gesture {
    fn lasso(start: [f64; 2], original: Arc<HashSet<String>>, additive: bool) -> Self {
        Self::Lasso {
            points: vec![start],
            original,
            additive,
            work: Box::default(),
        }
    }
}

impl DrawingEditor {
    pub(super) fn begin_lasso(
        &mut self,
        event: &MouseDownEvent,
        point: [f64; 2],
        hit: Option<&Element>,
    ) -> bool {
        let mods = event.modifiers;
        let force = mods.alt && (mods.control || mods.platform);
        let start = match self.tool {
            // Alt on an element belongs to drag-to-copy in the selection tool.
            Tool::Select => mods.alt && (force || hit.is_none()),
            Tool::Lasso => {
                force
                    || (!hit.is_some_and(|e| self.selected.contains(&e.id))
                        && !self.multi_selection_contains(point))
            }
            _ => false,
        };
        // Even a forced reselect must not steal resize or Alt path controls.
        if !start
            || self
                .selection_frame()
                .is_some_and(|frame| frame.hit(point, self.viewport.zoom).is_some())
        {
            return false;
        }
        self.gesture = Some(Gesture::lasso(
            point,
            Arc::new(self.selected.clone()),
            mods.shift,
        ));
        if !mods.shift {
            self.set_selection(HashSet::new());
        }
        true
    }

    pub(super) fn move_lasso(
        &mut self,
        point: [f64; 2],
        mods: Modifiers,
        cx: &mut Context<Self>,
    ) -> bool {
        let entering = match &self.gesture {
            Some(Gesture::Lasso { work, .. }) if work.is_finished() => return true,
            Some(Gesture::Lasso {
                points, original, ..
            }) if self.tool == Tool::Select && !mods.alt => {
                self.gesture = Some(Gesture::Marquee {
                    start: points[0],
                    current: point,
                    original: original.clone(),
                });
                return false; // Update the marquee at the same pointer position.
            }
            Some(Gesture::Lasso { .. }) => false,
            Some(Gesture::Marquee {
                start, original, ..
            }) if mods.alt => {
                self.gesture = Some(Gesture::lasso(*start, original.clone(), mods.shift));
                cx.notify();
                true
            }
            _ => return false,
        };
        if self.sample_lasso(point, mods.shift, entering) {
            // Repaint only when a worker publishes a new trail or selection.
            self.schedule_lasso(cx);
        }
        true
    }

    fn sample_lasso(&mut self, point: [f64; 2], shift: bool, force: bool) -> bool {
        let Some(Gesture::Lasso {
            points,
            additive,
            work,
            ..
        }) = &mut self.gesture
        else {
            return false;
        };
        let changed = *additive != shift;
        *additive = shift;
        let last = *points.last().unwrap();
        // Shift can change selection with a stationary pointer, without
        // changing the trail. Always sample release and marquee transitions.
        if !force && (point[0] - last[0]).hypot(point[1] - last[1]) * self.viewport.zoom < 2. {
            return changed;
        }
        if points.len() >= 4096 {
            *points = points.iter().step_by(2).copied().collect();
        }
        points.push(point);
        work.invalidate();
        true
    }

    pub(super) fn finish_lasso(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) -> bool {
        let Some(Gesture::Lasso { work, .. }) = &self.gesture else {
            return false;
        };
        if event.button != MouseButton::Left || work.is_finished() {
            return true;
        }
        let point = self.viewport.to_scene(event.position, self.bounds);
        self.sample_lasso(point, event.modifiers.shift, true);
        if let Some(Gesture::Lasso { work, .. }) = &mut self.gesture {
            work.finish();
        }
        self.schedule_lasso(cx);
        cx.notify();
        true
    }
}
