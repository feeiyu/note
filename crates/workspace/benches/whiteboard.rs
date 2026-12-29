//! Drive the standalone drawing view through GPUI input, including hit testing and redraw.
#[path = "shared/timing.rs"]
mod timing;

use drawing::{Element as Shape, ElementKind, Geometry, Scene};
use drawing_ui::{DrawingEditor, RecoverySnapshot, Viewport};
use gpui::*;
use serde::Serialize;
use std::{fs::File, sync::Arc, time::Instant};
use timing::{BenchRoot, Frame, Probe};

const COUNT: usize = 10_000;
const ROUNDS: usize = 40;
const OVERVIEW: Viewport = Viewport {
    zoom: 0.1,
    offset: [100., 50.],
};

fn fixture() -> Scene {
    let elements = (0..COUNT)
        .map(|i| {
            let mut element = Shape::new(
                i.to_string(),
                Geometry {
                    x: (i % 100) as f64 * 100.,
                    y: (i / 100) as f64 * 80.,
                    width: 64.,
                    height: 44.,
                },
                match i % 3 {
                    0 => ElementKind::Rectangle,
                    1 => ElementKind::Ellipse,
                    _ => ElementKind::Diamond,
                },
            );
            element.style.background_color = "#a5d8ff".into();
            element
        })
        .collect();
    Scene {
        elements,
        ..Default::default()
    }
}

#[derive(Serialize)]
struct Sample {
    operation: &'static str,
    elapsed_us: u64,
    dispatch_us: u64,
    frames: Vec<Frame>,
}

struct Board {
    cx: HeadlessAppContext,
    window: WindowHandle<BenchRoot<DrawingEditor>>,
    probe: Probe,
    samples: Vec<Sample>,
}

impl Board {
    fn new(scene: Arc<Scene>) -> Self {
        let mut cx = HeadlessAppContext::with_asset_source(
            gpui_platform::current_text_system(),
            Arc::new(ui::UiAssets),
        );
        cx.update(theme::init);
        let probe = Probe::default();
        let window = cx
            .open_window(size(px(1200.), px(900.)), |window, cx| {
                let editor = cx.new(|cx| {
                    let mut editor = DrawingEditor::new(None, window, cx);
                    let mut state = editor.recovery_snapshot(window).unwrap();
                    state.contents = Some(scene);
                    editor.restore_recovery(state, cx);
                    window.focus(&editor.focus_handle(), cx);
                    editor
                });
                cx.new(|_| BenchRoot(editor, probe.clone()))
            })
            .unwrap();
        window
            .update(&mut cx, |_, w, _| w.activate_window())
            .unwrap();
        cx.run_until_parked();
        Self {
            cx,
            window,
            probe,
            samples: Vec::new(),
        }
    }

    fn view(&mut self, viewport: Viewport) {
        self.window
            .update(&mut self.cx, |root, _, cx| {
                root.0.update(cx, |editor, cx| {
                    editor.restore_viewport(viewport);
                    cx.notify();
                });
            })
            .unwrap();
    }

    fn state(&mut self) -> RecoverySnapshot {
        self.window
            .update(&mut self.cx, |root, w, cx| {
                root.0.read(cx).recovery_snapshot(w).unwrap()
            })
            .unwrap()
    }

    fn scene(&mut self) -> Arc<Scene> {
        self.state().contents.unwrap()
    }

    fn input(&mut self, operation: &'static str, event: impl InputEvent) {
        let event = event.to_platform_input();
        // Discard setup/verification draws. The update flushes notifications and
        // draws synchronously. A dispatch may itself draw; never sum these times.
        self.probe.collect();
        let start = Instant::now();
        let dispatch_us = self
            .cx
            .update_window(self.window.into(), |_, w, cx| {
                let dispatch = Instant::now();
                w.dispatch_event(event, cx);
                dispatch.elapsed().as_micros() as u64
            })
            .unwrap();
        let elapsed_us = start.elapsed().as_micros() as u64;
        let frames = self.probe.collect();
        assert!(!frames.is_empty(), "{operation} did not draw");
        self.samples.push(Sample {
            operation,
            elapsed_us,
            dispatch_us,
            frames,
        });
    }

    fn key(&mut self, operation: &'static str, key: &'static str) {
        self.input(
            operation,
            KeyDownEvent {
                keystroke: Keystroke::parse(key).unwrap(),
                is_held: false,
                prefer_character_input: false,
            },
        );
    }

    fn drag(&mut self, ops: [&'static str; 3], from: Point<Pixels>, to: Point<Pixels>) {
        let button = MouseButton::Left;
        self.input(
            ops[0],
            MouseDownEvent {
                position: from,
                button,
                click_count: 1,
                ..Default::default()
            },
        );
        for step in 1..=4 {
            self.input(
                ops[1],
                MouseMoveEvent {
                    position: from + (to - from) * (step as f32 / 4.),
                    pressed_button: Some(button),
                    ..Default::default()
                },
            );
        }
        self.input(
            ops[2],
            MouseUpEvent {
                position: to,
                button,
                click_count: 1,
                ..Default::default()
            },
        );
    }

    fn navigate(&mut self, viewport: Viewport, pan: &'static str, zoom: &'static str) {
        self.view(viewport);
        for (operation, control, delta) in [
            (pan, false, 12.),
            (pan, false, -12.),
            (zoom, true, 4.),
            (zoom, true, -4.),
        ] {
            let before = self.state().viewport;
            self.input(
                operation,
                ScrollEvent {
                    position: point(px(600.), px(450.)),
                    delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
                    modifiers: Modifiers {
                        control,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            );
            let after = self.state().viewport;
            if control {
                assert_ne!(before.zoom, after.zoom);
            } else {
                assert_eq!(before.offset[1] + delta as f64, after.offset[1]);
            }
        }
    }

    fn round(&mut self, original: &Scene) {
        self.navigate(OVERVIEW, "overview_pan", "overview_zoom");
        self.navigate(Viewport::default(), "pan", "zoom");
        // Screen coordinates for cell (5,4), with the default 32px inset.
        let center = point(px(564.), px(374.));
        let gap = point(px(512.), px(336.));
        self.input(
            "hover",
            MouseMoveEvent {
                position: center,
                ..Default::default()
            },
        );
        self.drag(
            ["select", "drag", "drop"],
            center,
            center + point(px(20.), px(12.)),
        );
        assert_eq!(self.scene().elements[405].geometry.x, 520.);
        self.key("undo", "ctrl-z");
        assert_eq!(self.scene().as_ref(), original);
        self.key("redo", "ctrl-shift-z");
        assert_eq!(self.scene().elements[405].geometry.x, 520.);
        self.key("undo", "ctrl-z");
        self.key("deselect", "escape");

        self.drag(
            ["marquee_start", "marquee", "marquee_end"],
            gap,
            point(px(817.), px(566.)),
        );
        self.key("delete_selection", "delete");
        assert_eq!(self.scene().elements.len(), COUNT - 9);
        self.key("undo_delete", "ctrl-z");
        self.key("rectangle_tool", "r");
        self.drag(
            ["create_start", "create_preview", "create_commit"],
            gap,
            center,
        );
        assert_eq!(self.scene().elements.len(), COUNT + 1);
        self.key("undo_create", "ctrl-z");

        self.key("eraser_tool", "e");
        self.drag(
            ["erase_start", "erase_preview", "erase_commit"],
            gap,
            center,
        );
        assert_eq!(self.scene().elements.len(), COUNT - 1);
        self.key("undo_erase", "ctrl-z");
        self.key("exit_eraser", "escape");
        self.select_all(original);
    }

    fn select_all(&mut self, original: &Scene) {
        self.key("select_all", "ctrl-a");
        self.key("delete_all", "delete");
        assert!(self.scene().elements.is_empty());
        self.key("undo_all", "ctrl-z");
        assert_eq!(self.scene().as_ref(), original);
        assert!(!self.state().dirty);
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1).filter(|a| a != "--bench");
    let path = args
        .next()
        .expect("whiteboard REPORT.json [selection-hidden]");
    let hidden = match args.next().as_deref() {
        None => false,
        Some(mode) if mode == "selection-hidden" => true,
        _ => panic!("expected selection-hidden"),
    };
    assert!(args.next().is_none() && !std::path::Path::new(&path).exists());
    let scene = Arc::new(fixture());
    drawing::validate(&scene, Default::default()).unwrap();
    let mut board = Board::new(scene.clone());
    if hidden {
        board
            .window
            .update(&mut board.cx, |root, _, cx| {
                root.0.update(cx, |editor, cx| {
                    editor.set_workspace_properties_visible(false, cx)
                });
            })
            .unwrap();
    }
    let round = if hidden {
        Board::select_all
    } else {
        Board::round
    };
    let _recording = board.probe.record();
    round(&mut board, &scene);
    let workload: Vec<_> = board.samples.iter().map(|s| s.operation).collect();
    board.samples.clear();
    for i in 1..=ROUNDS {
        round(&mut board, &scene);
        if i == 1 || i % 5 == 0 {
            eprintln!("whiteboard: {i}/{ROUNDS} verified rounds");
        }
    }
    let report = serde_json::json!({
        "schema": 1, "mode": "headless-whiteboard-cpu", "elements": COUNT,
        "properties_hidden": hidden,
        "window": [1200,900], "rounds": ROUNDS, "workload": workload, "samples": board.samples,
    });
    serde_json::to_writer(File::create_new(path).unwrap(), &report).unwrap();
}
