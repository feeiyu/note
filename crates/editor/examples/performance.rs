//! Native benchmark: no OS input injection and no changes to user documents.
use editor::{Editor, performance::Benchmark};
use gpui::*;
use std::{path::PathBuf, time::Duration};

fn main() {
    let mut args = std::env::args_os().skip(1);
    let fixture = PathBuf::from(args.next().expect("fixture.md"));
    let report = PathBuf::from(args.next().expect("report.json"));
    assert!(args.next().is_none(), "expected fixture.md report.json");
    gpui_platform::application()
        .with_assets(ui::UiAssets)
        .run(move |cx| {
            theme::init(cx);
            // Deliberately use defaults, not the participant's settings/session.
            let open = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::centered(
                        None,
                        size(px(1200.), px(800.)),
                        cx,
                    )),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Note performance benchmark".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                move |window, cx| {
                    cx.new(|cx| {
                        let mut benchmark = Benchmark::new(&fixture, report, "native-gpui");
                        let mut editor = Editor::new(Some(fixture), cx);
                        benchmark.attach(&mut editor);
                        window.focus(&editor.focus_handle(), cx);
                        cx.spawn_in(window, async move |editor, cx| {
                            loop {
                                cx.background_executor()
                                    .timer(Duration::from_millis(16))
                                    .await;
                                let done = editor
                                    .update_in(cx, |e, window, cx| benchmark.tick(e, window, cx))
                                    .unwrap();
                                if done {
                                    cx.update(|_, cx| cx.quit()).unwrap();
                                    break;
                                }
                            }
                        })
                        .detach();
                        editor
                    })
                },
            );
            cx.spawn(async move |_| open.await.expect("open benchmark window"))
                .detach();
        });
}
