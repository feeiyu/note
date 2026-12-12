//! Native two-process window recovery diagnostic. Use isolated XDG directories.
//! See docs/session-recovery.md for an isolated two-process invocation.
use gpui::*;
use std::time::Duration;

fn main() {
    for variable in ["XDG_CONFIG_HOME", "XDG_DATA_HOME"] {
        let directory = std::env::var_os(variable)
            .expect("Set isolated XDG_CONFIG_HOME and XDG_DATA_HOME for this diagnostic");
        assert!(std::path::Path::new(&directory).is_absolute());
    }
    assert_eq!(
        std::env::var("NOTE_WINDOW_RESTORE_PROBE").as_deref(),
        Ok("1"),
        "Opt in with NOTE_WINDOW_RESTORE_PROBE=1; this diagnostic writes its selected session"
    );
    let arguments: Vec<f32> = std::env::args()
        .skip(1)
        .map(|v| v.parse().unwrap())
        .collect();
    assert!(arguments.is_empty() || arguments.len() == 2);
    gpui_platform::application()
        .with_assets(ui::UiAssets)
        .run(move |cx| {
            cx.set_app_identity(ui::APP_ID, ui::APP_NAME);
            theme::init(cx);
            settings::init(cx);
            let session = workspace::Session::load();
            let restored = session.window_bounds(cx);
            eprintln!(
                "restore requested: {restored:?}; displays: {:?}",
                cx.displays()
            );
            if arguments.is_empty() {
                assert!(
                    restored.is_some(),
                    "saved geometry was discarded during startup"
                );
            }
            let restored_size = restored.map(|bounds| bounds.get_bounds().size);
            let open = cx.open_window(
                WindowOptions {
                    window_bounds: restored.or_else(|| {
                        Some(WindowBounds::centered(None, size(px(1440.), px(920.)), cx))
                    }),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Note recovery diagnostic".into()),
                        ..Default::default()
                    }),
                    window_decorations: Some(WindowDecorations::Client),
                    focus: false,
                    ..ui::app_window_options()
                },
                move |window, cx| {
                    let workspace = cx.new(|cx| {
                        workspace::Workspace::from_session(Vec::new(), session, window, cx)
                    });
                    workspace.update(cx, |_, cx| {
                        cx.spawn_in(window, async move |workspace, cx| {
                            cx.background_executor().timer(Duration::from_secs(2)).await;
                            workspace
                                .update_in(cx, |_, window, _| {
                                    eprintln!(
                                        "mapped: outer={:?} inner={:?}",
                                        window.window_bounds(),
                                        window.inner_window_bounds()
                                    );
                                    if let Some(expected) = restored_size {
                                        assert_eq!(
                                            window.window_bounds().get_bounds().size,
                                            expected,
                                            "mapped size differs from saved size"
                                        );
                                    }
                                    if arguments.len() == 2 {
                                        window.resize(size(px(arguments[0]), px(arguments[1])));
                                    }
                                })
                                .unwrap();
                            cx.background_executor().timer(Duration::from_secs(2)).await;
                            workspace
                                .update_in(cx, |workspace, window, cx| {
                                    eprintln!(
                                        "closing: outer={:?} inner={:?}",
                                        window.window_bounds(),
                                        window.inner_window_bounds()
                                    );
                                    workspace.request_close(window, cx);
                                })
                                .unwrap();
                        })
                        .detach();
                    });
                    workspace
                },
            );
            cx.spawn(async move |_| open.await.expect("open recovery window"))
                .detach();
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
        });
}
