//! Measure the real workspace subtree without changing its layout or forcing cached views dirty.
use gpui::{
    profiler::{FrameEvent, FrameTimingCollector},
    *,
};
use serde::Serialize;
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Clone, Default)]
pub struct Probe(Rc<RefCell<Vec<[Duration; 4]>>>);

pub struct BenchRoot(pub Entity<workspace::Workspace>, pub Probe);

impl Render for BenchRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        TimedElement(self.0.clone().into_any_element(), self.1.clone())
    }
}

struct TimedElement(AnyElement, Probe);

impl IntoElement for TimedElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for TimedElement {
    type RequestLayoutState = (Duration, Instant);
    type PrepaintState = (Duration, Duration);
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let start = Instant::now();
        let id = self.0.request_layout(w, cx);
        let end = Instant::now();
        (id, (end - start, end))
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        w: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let start = Instant::now();
        self.0.prepaint(w, cx);
        (start - layout.1, start.elapsed())
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        pre: &mut Self::PrepaintState,
        w: &mut Window,
        cx: &mut App,
    ) {
        let start = Instant::now();
        self.0.paint(w, cx);
        self.1
            .0
            .borrow_mut()
            .push([layout.0, pre.0, pre.1, start.elapsed()]);
    }
}

#[derive(Serialize)]
pub struct Frame {
    pub total_us: u64,
    build_us: u64,
    layout_us: u64,
    prepaint_us: u64,
    paint_us: u64,
    other_us: u64,
}

impl Probe {
    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    // The outer clock is Window::draw, not dispatch or a single editor canvas.
    pub fn collect(&self, collector: &mut FrameTimingCollector) -> Vec<Frame> {
        let draws: Vec<_> = collector
            .collect_unseen()
            .into_iter()
            .filter_map(|ev| match ev {
                FrameEvent::Draw(timing) => Some(timing.draw_duration()),
                FrameEvent::Present(_) => None,
            })
            .collect();
        let mut phases = self.0.borrow_mut();
        assert_eq!(draws.len(), phases.len(), "lost a workspace frame");
        draws
            .into_iter()
            .zip(phases.drain(..))
            .map(|(total, stages)| {
                let total_us = total.as_micros() as u64;
                let [build_us, layout_us, prepaint_us, paint_us] =
                    stages.map(|d| d.as_micros() as u64);
                let other_us = total_us
                    .checked_sub(build_us + layout_us + prepaint_us + paint_us)
                    .expect("stage intervals must fit inside the same draw");
                Frame {
                    total_us,
                    build_us,
                    layout_us,
                    prepaint_us,
                    paint_us,
                    other_us,
                }
            })
            .collect()
    }
}
