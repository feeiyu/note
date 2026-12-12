//! Measure the real workspace subtree without changing its layout or forcing cached views dirty.
use gpui::*;
use profiling::tracing::{self, Event, Metadata, Subscriber, span};
use serde::Serialize;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone, Default)]
pub struct Probe(Arc<Mutex<Timings>>);

#[derive(Default)]
struct Timings {
    start: Option<Instant>,
    draws: Vec<Duration>,
    phases: Vec<[Duration; 4]>,
}

// GPUI's FrameTimingCollector now uses the headless scheduler's virtual clock,
// which stands still during a draw. Time the same Window::draw boundary via
// GPUI's profiling span, using the same real clock as the element phases.
impl Subscriber for Probe {
    fn enabled(&self, meta: &Metadata<'_>) -> bool {
        meta.is_span() && meta.target() == "gpui::window" && meta.name() == "draw"
    }

    fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
        // Only one window on the benchmark thread, and draws cannot nest.
        span::Id::from_u64(1)
    }

    fn enter(&self, _: &span::Id) {
        let mut timings = self.0.lock().unwrap();
        assert!(
            timings.start.replace(Instant::now()).is_none(),
            "nested draw"
        );
    }

    fn exit(&self, _: &span::Id) {
        let end = Instant::now();
        let mut timings = self.0.lock().unwrap();
        let start = timings.start.take().expect("draw did not start");
        timings.draws.push(end - start);
    }

    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
    fn event(&self, _: &Event<'_>) {}
}

pub struct BenchRoot(pub Entity<workspace::Workspace>, pub Probe);

impl Render for BenchRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        TimedElement(self.0.clone().into_any_element(), self.1.clone())
    }
}

struct TimedElement(AnyElement, Probe);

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
            .lock()
            .unwrap()
            .phases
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
    pub fn record(&self) -> tracing::subscriber::DefaultGuard {
        self.0.lock().unwrap().phases.clear();
        tracing::subscriber::set_default(self.clone())
    }

    pub fn collect(&self) -> Vec<Frame> {
        let mut timings = self.0.lock().unwrap();
        let Timings { draws, phases, .. } = &mut *timings;
        assert_eq!(draws.len(), phases.len(), "lost a workspace frame");
        draws
            .drain(..)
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
