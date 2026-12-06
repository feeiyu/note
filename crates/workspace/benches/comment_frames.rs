//! Headless CPU frame benchmark for a Markdown workspace with review threads.
#[path = "comment_frames/fixture.rs"]
mod fixture;
#[path = "comment_frames/timing.rs"]
mod timing;

use fixture::Fixture;
use gpui::{
    profiler::{self, FrameTimingCollector},
    *,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use timing::{BenchRoot, Frame, Probe};

#[derive(Serialize)]
struct Sample {
    operation: &'static str,
    dispatch_us: u64,
    panel_builds: u64,
    row_projections: u64,
    input_frames: Vec<Frame>,
    followup_frames: Vec<Frame>,
}

#[derive(Deserialize)]
struct Operation<'a> {
    name: &'a str,
    group: &'a str,
}

fn tick(cx: &HeadlessAppContext) {
    cx.advance_clock(Duration::from_millis(16));
    cx.run_until_parked();
}

fn main() {
    let mut args = std::env::args_os().skip(1).filter(|a| a != "--bench");
    let report = PathBuf::from(
        args.next()
            .expect("comment_frames REPORT.json [open|closed] [threads] [pairs] [outside|inside]"),
    );
    assert!(!report.exists(), "choose a new report path");
    let open = match args.next().as_deref().and_then(|s| s.to_str()) {
        None | Some("open") => true,
        Some("closed") => false,
        _ => panic!("expected open|closed"),
    };
    let mut number = |default| {
        args.next()
            .map_or(default, |s| s.to_str().unwrap().parse::<usize>().unwrap())
    };
    let threads = number(64);
    let pairs = number(80);
    let edit_target = match args.next().as_deref().and_then(|s| s.to_str()) {
        None | Some("outside") => "outside",
        Some("inside") if threads > 0 => "inside",
        _ => panic!("expected outside|inside (inside requires a comment)"),
    };
    assert!(pairs > 0 && args.next().is_none());
    let fixture = Fixture::new(threads, edit_target == "inside");
    let settings_path = fixture.path.with_file_name("settings.json");
    fs::write(
        &settings_path,
        r#"{"cursor_blink":false,"cursor_animation":false,"theme":"dark"}"#,
    )
    .unwrap();
    let mut cx = HeadlessAppContext::with_asset_source(
        gpui_platform::current_platform(true).text_system(),
        Arc::new(ui::UiAssets),
    );
    cx.update(|cx| {
        theme::init(cx);
        settings::init_at(settings_path, cx);
    });
    let probe = Probe::default();
    let window = cx
        .open_window(size(px(1440.), px(920.)), |w, cx| {
            let workspace =
                cx.new(|cx| workspace::Workspace::new(vec![fixture.path.clone()], w, cx));
            cx.new(|_| BenchRoot(workspace, probe.clone()))
        })
        .unwrap();
    let editor = window
        .update(&mut cx, |root, w, cx| {
            w.activate_window();
            let editor = root
                .0
                .update(cx, |workspace, cx| workspace.benchmark_document(open, cx));
            editor.update(cx, |e, cx| {
                e.restore_view(fixture.caret, fixture.caret, false, cx);
                e.restore_scroll(
                    editor::ScrollPosition {
                        row: fixture.top_row,
                        column: 0,
                        offset: 0.,
                    },
                    cx,
                );
                w.focus(&e.focus_handle(), cx);
            });
            editor
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(45);
    while !editor.read_with(&cx, |e, _| e.benchmark_document_ready(threads, open)) {
        assert!(
            Instant::now() < deadline,
            "document, anchors, viewport or open comment list not ready"
        );
        tick(&cx);
        std::thread::sleep(Duration::from_millis(2));
    }
    // Exercise every path before starting the clocks. No synthetic full-window refresh:
    // GPUI decides which subtrees were dirtied by the actual input.
    // This version also describes schema-1 historical reports; keep it
    // immutable if a later benchmark changes its workload.
    let operations: Vec<Operation<'static>> =
        serde_json::from_str(include_str!("comment_frames/workload-v1.json")).unwrap();
    assert!(!operations.is_empty());
    assert_eq!(
        editor.read_with(&cx, |e, _| e.benchmark_panel_builds() > 0),
        open,
        "panel mount"
    );
    let mut samples = Vec::new();
    profiler::set_trace_enabled(true);
    let mut collector = FrameTimingCollector::new();
    probe.clear();
    for pair in 0..=pairs {
        if pair == 1 && std::env::var_os("NOTE_BENCH_WAIT").is_some() {
            eprintln!(
                "Ready for perf on main TID {}. Press Enter to measure.",
                std::process::id()
            );
            assert!(io::stdin().read_line(&mut String::new()).unwrap() != 0);
        }
        for operation in &operations {
            let op = operation.name;
            let (before, previous_builds, previous_projections) = editor.read_with(&cx, |e, _| {
                (
                    e.recovery_scroll(),
                    e.benchmark_panel_builds(),
                    e.benchmark_panel_projections(),
                )
            });
            let key = (!op.starts_with("scroll")).then(|| Keystroke::parse(op).unwrap());
            let dispatch_us = cx
                .update_window(window.into(), |_, w, cx| {
                    let start = Instant::now();
                    if let Some(key) = key {
                        w.dispatch_keystroke(key, cx);
                    } else {
                        let dy = if op == "scroll_down" { -60. } else { 60. };
                        w.dispatch_event(
                            PlatformInput::ScrollWheel(ScrollWheelEvent {
                                position: point(px(700.), px(400.)),
                                delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                                ..Default::default()
                            }),
                            cx,
                        );
                    }
                    start.elapsed().as_micros() as u64
                })
                .unwrap();
            let input_frames = probe.collect(&mut collector);
            assert!(!input_frames.is_empty(), "{op} did not draw");
            tick(&cx);
            let followup_frames = probe.collect(&mut collector);
            let (panel_builds, row_projections) = editor.read_with(&cx, |e, _| {
                let position = fixture.caret + usize::from(matches!(op, "right" | "x"));
                assert_eq!(e.recovery_view(), (position, position, false), "{op}");
                if op.starts_with("scroll") {
                    assert_ne!(e.recovery_scroll(), before, "{op}");
                }
                (
                    e.benchmark_panel_builds() - previous_builds,
                    e.benchmark_panel_projections() - previous_projections,
                )
            });
            if pair != 0 {
                samples.push(Sample {
                    operation: op,
                    dispatch_us,
                    panel_builds,
                    row_projections,
                    input_frames,
                    followup_frames,
                });
            }
        }
    }
    profiler::set_trace_enabled(false);
    editor.read_with(&cx, |e, _| {
        let state = e.recovery_snapshot().unwrap();
        assert_eq!(
            state.contents.unwrap().to_string(),
            fixture.source,
            "round trip changed Markdown"
        );
    });
    let result = serde_json::json!({
        "schema": 2, "mode": "headless-workspace-cpu", "units": "microseconds",
        "bytes": fixture.source.len(), "sha256": format!("{:x}", Sha256::digest(fixture.source.as_bytes())),
        "threads": threads, "panel_open": open, "edit_target": edit_target, "window": [1440,920],
        "workload": operations.iter().map(|op| serde_json::json!({
            "name": op.name, "group": op.group, "count": pairs,
        })).collect::<Vec<_>>(), "samples": samples,
    });
    let mut output = io::BufWriter::new(fs::File::create_new(&report).unwrap());
    serde_json::to_writer(&mut output, &result).unwrap();
    output.flush().unwrap();
    eprintln!(
        "{}: {} verified operations",
        report.display(),
        samples.len()
    );
}
