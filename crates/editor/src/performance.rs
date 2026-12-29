//! Opt-in benchmark instrumentation. Surface CPU time and dispatch-to-paint
//! completion are NOT GPU presentation or input-to-photon measurements.
use super::Editor;
use gpui::{Context, Window};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Default)]
pub(crate) struct Frame {
    pub generation: u64,
    pub measure_passes: usize,
    pub surface_ms: f64,
    pub context_ms: f64,
    pub table_width_ms: f64,
    pub table_layout_ms: f64,
    pub finished: Option<Instant>,
    regions: Vec<Region>,
    geometry: Geometry,
}

#[derive(Clone, Deserialize)]
struct Region {
    kind: String,
    start: usize,
    end: usize,
    columns: Option<usize>,
}

#[derive(Clone, Copy, Default)]
struct Geometry {
    top: usize,
    offset: f32,
    items: usize,
    semantic_errors: usize,
    invalid_mapping: bool,
    invalid_offset: bool,
}

pub(crate) fn record_frame(editor: &mut Editor, surface_time: Duration) {
    let Some(mut frame) = editor.performance.take() else {
        return;
    };
    frame.generation += 1;
    if frame.finished.is_none() && !editor.loading && editor.buffer.rope().len_bytes() > 0 {
        frame.surface_ms = ms(surface_time);
        frame.finished = Some(Instant::now());
        // Capture correctness from the SAME frame as the timings. A later
        // worker-triggered repaint before the next timer must not mask errors.
        let mut geometry = Geometry {
            top: editor.top,
            offset: editor.top_offset,
            items: editor.painted.len(),
            invalid_offset: !editor.top_offset.is_finite() || editor.top_offset < 0.,
            ..Default::default()
        };
        for row in &editor.painted {
            if row.language.is_some() {
                continue;
            }
            let index = frame.regions.partition_point(|r| r.end <= row.row);
            if let Some(region) = frame.regions.get(index).filter(|r| r.start <= row.row) {
                let correct = match region.kind.as_str() {
                    "code" => {
                        row.projection.rich.code
                            && row.table.is_none()
                            && row.row > region.start
                            && row.row + 1 < region.end
                    }
                    "table" => row.table.as_ref().is_some_and(|(table, _)| {
                        region
                            .columns
                            .is_none_or(|columns| table.alignments.len() == columns)
                    }),
                    "list" => row.projection.bullet.is_some() && !row.projection.rich.code,
                    "prose" => !row.projection.rich.code && row.table.is_none(),
                    _ => unreachable!(),
                };
                geometry.semantic_errors += usize::from(!correct);
            }
            geometry.invalid_mapping |= row.source_byte > row.source_end
                || row.source_end > editor.buffer.rope().len_bytes();
        }
        frame.geometry = geometry;
    }
    editor.performance = Some(frame);
}

#[derive(Deserialize)]
struct Probe {
    kind: String,
    row: usize,
}

#[derive(Deserialize)]
struct Fixture {
    schema: u32,
    bytes: usize,
    lines: usize,
    sha256: String,
    regions: Vec<Region>,
    probes: Vec<Probe>,
}

enum Action {
    Seek(usize),
    Wait,
    Scroll(f32, usize),
    Edit(bool),
}

struct Pending {
    name: String,
    started: Instant,
    dispatch_ms: f64,
    generation: u64,
}

#[derive(Serialize)]
struct Sample {
    operation: String,
    dispatch_ms: f64,
    surface_cpu_ms: f64,
    context_ms: f64,
    table_width_ms: f64,
    table_layout_ms: f64,
    dispatch_to_paint_ms: f64,
    measure_passes: usize,
    top: usize,
    offset: f32,
    visible_items: usize,
    semantic_errors: usize,
}

/// Run the same operations in a test window or an actual GPUI platform window.
/// The fixture oracle comes from the generator, not from the Markdown parser.
pub struct Benchmark {
    fixture: Fixture,
    report: PathBuf,
    mode: &'static str,
    started: Instant,
    first_visible_ms: Option<f64>,
    first_visible_semantic_errors: Option<usize>,
    initial_semantic_ms: Option<f64>,
    actions: VecDeque<(String, Action)>,
    pending: Option<Pending>,
    waiting_since: Option<Instant>,
    waits: Vec<f64>,
    samples: Vec<Sample>,
    failures: BTreeMap<String, usize>,
    edit: Option<(usize, String)>,
}

impl Benchmark {
    pub fn new(fixture: &Path, report: PathBuf, mode: &'static str) -> Self {
        assert!(
            !report.exists(),
            "choose a new report path; refusing to overwrite"
        );
        let manifest = PathBuf::from(format!("{}.json", fixture.display()));
        let fixture: Fixture =
            serde_json::from_slice(&std::fs::read(manifest).expect("fixture manifest")).unwrap();
        assert_eq!(fixture.schema, 1);
        assert!(!fixture.probes.is_empty());
        let mut actions = VecDeque::new();
        for probe in &fixture.probes {
            actions.push_back((format!("{}/seek", probe.kind), Action::Seek(probe.row)));
            actions.push_back((format!("{}/settle", probe.kind), Action::Wait));
            for (name, delta, events) in [
                ("up_cold", -102., 1),
                ("down_warm", 102., 1),
                ("up_coalesced", -34., 3),
                ("down_fast", 512., 1),
            ] {
                for _ in 0..40 {
                    actions.push_back((
                        format!("{}/{name}", probe.kind),
                        Action::Scroll(delta, events),
                    ));
                }
            }
        }
        // Edits run after scroll sampling so reparsing does not hide scrolling
        // failures by making every subsequent seek wait for a new full parse.
        for probe in fixture.probes.iter().rev().take(5) {
            actions.push_back((format!("{}/edit_seek", probe.kind), Action::Seek(probe.row)));
            actions.push_back((format!("{}/edit_settle", probe.kind), Action::Wait));
            for _ in 0..40 {
                actions.push_back((format!("{}/insert", probe.kind), Action::Edit(true)));
                actions.push_back((format!("{}/delete", probe.kind), Action::Edit(false)));
            }
        }
        Self {
            fixture,
            report,
            mode,
            started: Instant::now(),
            first_visible_ms: None,
            first_visible_semantic_errors: None,
            initial_semantic_ms: None,
            actions,
            pending: None,
            waiting_since: None,
            waits: Vec::new(),
            samples: Vec::new(),
            failures: BTreeMap::new(),
            edit: None,
        }
    }

    pub fn attach(&mut self, editor: &mut Editor) {
        if self.mode != "native-gpui" {
            self.started = Instant::now();
        }
        editor.performance = Some(Frame {
            regions: self.fixture.regions.clone(),
            ..Default::default()
        });
    }

    fn failure(&mut self, reason: &str) {
        *self.failures.entry(reason.into()).or_default() += 1;
    }

    fn validate(&mut self, editor: &Editor) -> usize {
        let geometry = editor.performance.as_ref().unwrap().geometry;
        if geometry.invalid_offset {
            self.failure("invalid_scroll_offset");
        }
        if geometry.items == 0 {
            self.failure("empty_viewport");
        }
        if geometry.invalid_mapping {
            self.failure("invalid_source_mapping");
        }
        if geometry.semantic_errors > 0 {
            self.failure("incorrect_block_geometry_frame");
        }
        geometry.semantic_errors
    }

    /// Call once per frame/timer tick. Returns true after writing the report.
    /// Does not focus the desktop or inject OS keyboard/mouse events.
    pub fn tick(
        &mut self,
        editor: &mut Editor,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> bool {
        if self.started.elapsed() > Duration::from_secs(900) {
            self.failure("overall_timeout");
            self.finish(editor);
            return true;
        }
        editor.poll_analysis(cx);
        if editor.loading
            || editor.waiting_for_first_analysis
            || editor.buffer.rope().len_bytes() == 0
        {
            return false;
        }
        if self.first_visible_ms.is_none() {
            if editor.painted.is_empty() {
                cx.notify();
                return false;
            }
            assert_eq!(editor.buffer.rope().len_bytes(), self.fixture.bytes);
            assert_eq!(editor.buffer.rope().len_lines(), self.fixture.lines);
            self.first_visible_semantic_errors = Some(
                editor
                    .performance
                    .as_ref()
                    .unwrap()
                    .geometry
                    .semantic_errors,
            );
            self.first_visible_ms = Some(ms(editor
                .performance
                .as_ref()
                .unwrap()
                .finished
                .unwrap()
                .duration_since(self.started)));
        }
        if self.initial_semantic_ms.is_none() {
            if editor
                .analysis
                .as_ref()
                .is_some_and(|a| !a.provisional && editor.analysis_covers_viewport(a))
            {
                self.initial_semantic_ms = Some(ms(self.started.elapsed()));
            } else if self.started.elapsed() < Duration::from_secs(180) {
                return false;
            } else {
                self.failure("initial_semantic_timeout");
                self.initial_semantic_ms = Some(ms(self.started.elapsed()));
            }
        }
        if let Some(pending) = &self.pending {
            if editor.performance.as_ref().unwrap().generation == pending.generation {
                if pending.started.elapsed() > Duration::from_secs(10) {
                    eprintln!(
                        "benchmark stalled: operation={} samples={} active={} top={} offset={}",
                        pending.name,
                        self.samples.len(),
                        window.is_window_active(),
                        editor.top,
                        editor.top_offset
                    );
                    self.failure("paint_timeout");
                    self.finish(editor);
                    return true;
                }
                return false;
            }
            let pending = self.pending.take().unwrap();
            let errors = self.validate(editor);
            let frame = editor.performance.as_ref().unwrap();
            self.samples.push(Sample {
                operation: pending.name,
                dispatch_ms: pending.dispatch_ms,
                surface_cpu_ms: frame.surface_ms,
                context_ms: frame.context_ms,
                table_width_ms: frame.table_width_ms,
                table_layout_ms: frame.table_layout_ms,
                dispatch_to_paint_ms: ms(frame.finished.unwrap().duration_since(pending.started)),
                measure_passes: frame.measure_passes,
                top: frame.geometry.top,
                offset: frame.geometry.offset,
                visible_items: frame.geometry.items,
                semantic_errors: errors,
            });
            if self.samples.len().is_multiple_of(160) {
                eprintln!(
                    "benchmark progress: samples={} elapsed_ms={:.0}",
                    self.samples.len(),
                    ms(self.started.elapsed())
                );
            }
        }
        if matches!(self.actions.front(), Some((_, Action::Wait))) {
            let since = *self.waiting_since.get_or_insert_with(Instant::now);
            if editor
                .analysis
                .as_ref()
                .is_some_and(|a| !a.provisional && editor.analysis_covers_viewport(a))
            {
                self.waits.push(ms(since.elapsed()));
                self.waiting_since = None;
                self.actions.pop_front();
                cx.notify();
                return false;
            }
            if since.elapsed() < Duration::from_secs(120) {
                return false;
            }
            self.failure("viewport_semantic_timeout");
            self.actions.pop_front();
            self.waiting_since = None;
        }
        let Some((name, action)) = self.actions.pop_front() else {
            self.finish(editor);
            return true;
        };
        let started = Instant::now();
        let generation = editor.performance.as_ref().unwrap().generation;
        editor.performance.as_mut().unwrap().measure_passes = 0;
        editor.performance.as_mut().unwrap().context_ms = 0.;
        editor.performance.as_mut().unwrap().table_width_ms = 0.;
        editor.performance.as_mut().unwrap().table_layout_ms = 0.;
        editor.performance.as_mut().unwrap().finished = None;
        match action {
            Action::Seek(row) => {
                editor.top = row;
                editor.column = 0;
                editor.top_offset = 0.;
                editor.pending_scroll = None;
                editor.caret_reveal = None;
                editor.request_analysis(false);
            }
            Action::Scroll(delta, events) => {
                editor.caret_reveal = None;
                for _ in 0..events {
                    editor.scroll_vertical(delta);
                }
                editor.request_analysis(false);
            }
            Action::Edit(insert) => {
                if insert {
                    let row = editor
                        .painted
                        .iter()
                        .find(|r| r.language.is_none() && r.source_end > r.source_byte)
                        .expect("editable visible text");
                    let position = editor.buffer.rope().byte_to_char(row.source_end);
                    let line = editor.buffer.rope().char_to_line(position);
                    self.edit = Some((position, editor.buffer.rope().line(line).to_string()));
                    editor.cursor = position;
                    editor.anchor = position;
                    editor.replace(position..position, "x", cx);
                } else {
                    let (position, original) = self.edit.take().unwrap();
                    editor.replace(position..position + 1, "", cx);
                    let line = editor.buffer.rope().char_to_line(position);
                    if editor.buffer.rope().line(line) != original {
                        self.failure("edit_round_trip");
                    }
                }
            }
            Action::Wait => unreachable!(),
        }
        self.pending = Some(Pending {
            name,
            started,
            dispatch_ms: ms(started.elapsed()),
            generation,
        });
        cx.notify();
        false
    }

    fn finish(&self, editor: &Editor) {
        let mut groups: BTreeMap<&str, Vec<&Sample>> = BTreeMap::new();
        for sample in &self.samples {
            groups.entry(&sample.operation).or_default().push(sample);
        }
        let summary: BTreeMap<_, _> = groups.into_iter().map(|(name, samples)| {
            (name, serde_json::json!({
                "samples": samples.len(),
                "dispatch_ms": stats(samples.iter().map(|s| s.dispatch_ms).collect()),
                "surface_cpu_ms": stats(samples.iter().map(|s| s.surface_cpu_ms).collect()),
                "dispatch_to_paint_ms": stats(samples.iter().map(|s| s.dispatch_to_paint_ms).collect()),
                "surface_over_16_7ms": samples.iter().filter(|s| s.surface_cpu_ms > 16.7).count(),
                "semantic_error_frames": samples.iter().filter(|s| s.semantic_errors > 0).count(),
                "max_measure_passes": samples.iter().map(|s| s.measure_passes).max(),
            }))
        }).collect();
        let report = serde_json::json!({
            "schema": 1, "mode": self.mode,
            "completed": self.actions.is_empty() && self.pending.is_none(),
            "expected_samples": self.fixture.probes.len() * 161 + self.fixture.probes.len().min(5) * 81,
            "first_visible_includes_file_io": self.mode == "native-gpui",
            "measurement_boundary": "editor surface CPU and API dispatch to CPU paint completion; not GPU presentation or OS input latency",
            "fixture_bytes": self.fixture.bytes, "fixture_lines": self.fixture.lines,
            "fixture_sha256": self.fixture.sha256,
            "first_visible_ms": self.first_visible_ms,
            "first_visible_semantic_errors": self.first_visible_semantic_errors,
            "initial_semantic_ms": self.initial_semantic_ms,
            "viewport_settle_ms": self.waits, "elapsed_ms": ms(self.started.elapsed()),
            "failures": self.failures, "summary": summary, "samples": self.samples,
            "final_bytes": editor.buffer.rope().len_bytes(),
            "linux_memory": std::fs::read_to_string("/proc/self/status").ok().map(|s|
                s.lines().filter(|l| l.starts_with("VmRSS:") || l.starts_with("VmHWM:")).collect::<Vec<_>>().join("\n")),
        });
        use std::io::Write;
        let mut output = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&self.report)
            .unwrap();
        output
            .write_all(&serde_json::to_vec_pretty(&report).unwrap())
            .unwrap();
        eprintln!(
            "benchmark report={} samples={} failures={:?}",
            self.report.display(),
            self.samples.len(),
            self.failures
        );
    }
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.
}

fn stats(mut values: Vec<f64>) -> serde_json::Value {
    values.sort_by(f64::total_cmp);
    let percentile = |p: f64| values[(values.len() as f64 * p).ceil() as usize - 1];
    serde_json::json!({"p50": percentile(0.5), "p95": percentile(0.95),
        "p99": percentile(0.99), "max": values.last()})
}

#[cfg(test)]
mod tests {
    use super::{Benchmark, ms};
    use crate::Editor;
    use gpui::{IntoElement, point, px, size};
    use std::{
        path::PathBuf,
        time::{Duration, Instant},
    };

    #[test]
    fn percentiles_use_nearest_rank() {
        let result = super::stats((1..=100).map(f64::from).collect());
        assert_eq!(result["p50"], 50.);
        assert_eq!(result["p95"], 95.);
        assert_eq!(result["p99"], 99.);
        assert_eq!(result["max"], 100.);
    }

    #[gpui::test]
    #[ignore = "wall-clock benchmark: set NOTE_BENCH_FIXTURE and NOTE_BENCH_REPORT"]
    fn mixed_large_document(cx: &mut gpui::TestAppContext) {
        let fixture = PathBuf::from(std::env::var_os("NOTE_BENCH_FIXTURE").expect("fixture path"));
        let report = PathBuf::from(std::env::var_os("NOTE_BENCH_REPORT").expect("report path"));
        let mut benchmark = Benchmark::new(&fixture, report, "headless-gpui");
        cx.update(theme::init);
        // Headless first-visible excludes file I/O: the test executor schedules
        // I/O in virtual time. The native driver measures the actual load path.
        let buffer = text::Buffer::open(&fixture).unwrap();
        let (editor, visual) = cx.add_window_view(|window, cx| {
            let mut editor = Editor::empty(cx);
            editor.buffer = buffer.into();
            editor.reset_language_worker();
            editor.waiting_for_first_analysis = true;
            editor
                .scroll_heights
                .reset(editor.buffer.rope().len_lines());
            editor.request_analysis(true);
            benchmark.attach(&mut editor);
            window.focus(&editor.focus, cx);
            editor
        });
        visual.simulate_resize(size(px(1200.), px(800.)));
        loop {
            visual.draw(point(px(0.), px(0.)), size(px(1200.), px(800.)), |_, _| {
                editor.clone().into_any_element()
            });
            let done = visual
                .update(|window, cx| editor.update(cx, |e, cx| benchmark.tick(e, window, cx)));
            if done {
                break;
            }
            std::thread::sleep(Duration::from_millis(16));
        }
        assert!(benchmark.failures.is_empty(), "{:?}", benchmark.failures);
    }

    #[gpui::test]
    #[ignore = "wall-clock multicursor benchmark"]
    fn multicursor_10k_lines(cx: &mut gpui::TestAppContext) {
        use crate::vim::Mode;
        use ::vim::{Command, InsertPosition, Motion, Occurrences};

        cx.update(theme::init);
        for (source_mode, headings) in [(true, false), (false, false), (true, true), (false, true)]
        {
            for count in if headings {
                &[1000][..]
            } else {
                &[10, 100, 1000, 10_000]
            } {
                let count = *count;
                let mut source = String::new();
                for row in 0..10_000 {
                    if headings && row % 10 == 0 {
                        source.push_str("## ");
                    }
                    source.push_str(if row % (10_000 / count) == 0 {
                        "needle "
                    } else {
                        "absent "
                    });
                    source.push_str("some ordinary text for timing a Markdown document\n");
                }
                let (editor, visual) =
                    crate::basic_shortcut_tests::focused_editor(cx, &source, |e| {
                        e.source_mode = source_mode;
                        e.anchor = if headings { 3 } else { 0 };
                        e.cursor = e.anchor;
                        e.vim.set_mode(Some(Mode::Normal));
                    });
                visual.draw(point(px(0.), px(0.)), size(px(900.), px(500.)), |_, _| {
                    editor.clone().into_any_element()
                });
                let deadline = Instant::now() + Duration::from_secs(5);
                loop {
                    if visual.update(|_, cx| {
                        editor.update(cx, |e, cx| {
                            e.poll_analysis(cx);
                            e.outline_revision == Some(e.buffer.snapshot().revision)
                                && e.analysis.is_some()
                        })
                    }) {
                        break;
                    }
                    assert!(
                        Instant::now() < deadline,
                        "document index did not initialize"
                    );
                    std::thread::sleep(Duration::from_millis(5));
                }
                visual.update(|_, cx| editor.update(cx, |e, cx| {
                    let start = Instant::now();
                    e.execute_vim_command(Command::SelectOccurrences { action: Occurrences::All, count: None }, cx);
                    let select = start.elapsed();
                    assert_eq!(e.explicit_cursors().len() + 1, count);
                    e.execute_vim_command(Command::Insert(InsertPosition::Cursor), cx);
                    let typing: Vec<_> = (0..3).map(|_| {
                        let start = Instant::now();
                        e.replace_cursors("x", cx);
                        ms(start.elapsed())
                    }).collect();
                    assert_eq!(e.buffer.rope().len_bytes(), source.len() + 3 * count);
                    let deleting: Vec<_> = (0..3).map(|_| {
                        let start = Instant::now();
                        e.visual_delete(true, cx);
                        ms(start.elapsed())
                    }).collect();
                    assert_eq!(e.buffer.rope(), &text::Rope::from_str(&source));
                    e.execute_vim_command(Command::Escape, cx);
                    e.execute_vim_command(Command::Undo { redo: false, count: 1 }, cx);
                    assert_eq!(e.buffer.rope(), &text::Rope::from_str(&source));
                    for (name, forward, backward) in [
                        ("l", Motion::Right, Motion::Left),
                        ("w", Motion::Word { backward: false, end: false, big: false },
                            Motion::Word { backward: true, end: false, big: false }),
                        ("j", Motion::Down, Motion::Up),
                    ] {
                        let endpoints: Vec<_> = (0..count)
                            .map(|i| {
                                let row = i * (10_000 / count);
                                let column = if headings { 3 } else { 0 };
                                crate::multi_cursor::Endpoints::caret(
                                    e.buffer.rope().line_to_char(row) + column,
                                )
                            })
                            .collect();
                        let times: Vec<_> = (0..3).map(|_| {
                            e.install_cursor_endpoints(endpoints.clone());
                            let before = e.cursor_endpoints().next().unwrap().head;
                            let start = Instant::now();
                            e.execute_vim_command(Command::Move { motion: forward, count: 1 }, cx);
                            let elapsed = ms(start.elapsed());
                            assert!(e.cursor_endpoints().next().unwrap().head > before);
                            if name != "j" {
                                let shift = if name == "l" { 1 } else { "needle ".len() };
                                assert_eq!(e.explicit_cursors().len() + 1, count);
                                assert!(e.cursor_endpoints().zip(&endpoints)
                                    .all(|(after, before)| after.head == before.head + shift));
                            }
                            e.execute_vim_command(Command::Move { motion: backward, count: 1 }, cx);
                            elapsed
                        }).collect();
                        println!("source={source_mode} headings={headings} carets={count} {name}_ms={times:?}");
                    }
                    println!("source={source_mode} headings={headings} carets={count} ga_ms={:.3} type_ms={typing:?} backspace_ms={deleting:?}", ms(select));
                }));
                visual.update(|window, _| window.remove_window());
            }
        }
    }
}

#[cfg(test)]
#[path = "performance_vim.rs"]
mod vim_bench;
