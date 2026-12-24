// Like Zed, keep the console for debugging but not for Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cli;
mod instance;
mod skills;
#[cfg(unix)]
mod unix_ipc;
mod updates;

use gpui::*;
use workspace::Workspace;

fn main() -> anyhow::Result<()> {
    let paths = cli::parse();
    env_logger::Builder::from_env(
        env_logger::Env::default()
            .default_filter_or("warn,note=info,gpui_renderer_wgpu=info,gpui_platform_linux=info"),
    )
    .init();
    let Some(calls) = instance::start(&paths)? else {
        return Ok(());
    };
    gpui_platform::application()
        .with_assets(ui::UiAssets)
        .run(move |cx: &mut App| {
            cx.set_app_identity(ui::APP_ID, ui::APP_NAME);
            cx.set_global(workspace::BuildInfo {
                version: env!("CARGO_PKG_VERSION"),
                commit: option_env!("NOTE_BUILD_COMMIT"),
            });
            // GPUI hides the pointer before dispatching character keys, including
            // Space and H. Keep it visible so the canvas can switch cursors in place.
            cx.set_cursor_hide_mode(CursorHideMode::Never);
            theme::init(cx);
            settings::init(cx);
            workspace::install_prompt_renderer(cx);
            let bounds = Bounds::centered(None, size(px(1440.), px(920.)), cx);
            let session = workspace::Session::load();
            let restored_bounds = session
                .window_bounds(cx)
                .unwrap_or(WindowBounds::Windowed(bounds));
            let window = cx.open_window(
                WindowOptions {
                    window_bounds: Some(restored_bounds),
                    window_min_size: Some(size(px(480.), px(320.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some(i18n::t!("workspace.window_title", app = ui::APP_NAME).into()),
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    window_decorations: Some(WindowDecorations::Client),
                    window_background: if cfg!(target_os = "linux") {
                        WindowBackgroundAppearance::Transparent
                    } else {
                        WindowBackgroundAppearance::Opaque
                    },
                    ..ui::app_window_options()
                },
                move |window, cx| {
                    theme::observe_system(window);
                    let workspace =
                        cx.new(|cx| Workspace::from_session(paths, session, window, cx));
                    let weak = workspace.downgrade();
                    window.on_window_should_close(cx, move |window, cx| {
                        weak.update(cx, |workspace, cx| {
                            workspace.request_close(window, cx);
                            false
                        })
                        .unwrap_or(true)
                    });
                    workspace
                },
            );
            cx.spawn(async move |cx| {
                let window = window.await.expect("open GPUI window");
                cx.update(|cx| {
                    // Auxiliary windows cannot serve launches after the workspace closes.
                    let workspace_id = AnyWindowHandle::from(window).window_id();
                    cx.on_window_closed(move |cx, id| {
                        if id == workspace_id {
                            cx.quit();
                        }
                    })
                    .detach();
                    updates::start(window, cx);
                    skills::register(window, cx);
                    cx.activate(true);
                });
                while let Ok(call) = calls.recv().await {
                    match call {
                        instance::Call::Open(paths, reply) => {
                            let result = window.update(cx, |workspace, window, cx| {
                                workspace.reopen(paths, window, cx)
                            });
                            let _ = reply.send(result.map_err(|error| error.to_string()));
                        }
                        instance::Call::Locate(target, reply) => {
                            let Ok(owner) = window
                                .update(cx, |workspace, _, cx| workspace.review_owner(&target, cx))
                            else {
                                break;
                            };
                            let _ = reply.try_send(owner);
                        }
                        instance::Call::Review {
                            request,
                            expected,
                            cancelled,
                            reply,
                        } => {
                            if cancelled.load(std::sync::atomic::Ordering::Acquire) {
                                continue;
                            }
                            let Ok(task) = window.update(cx, |workspace, _, cx| {
                                workspace.review_request(*request, expected, cancelled, cx)
                            }) else {
                                break;
                            };
                            let _ = reply.try_send(task.await);
                        }
                    }
                }
            })
            .detach();
        });
    Ok(())
}

/// Background operations must not dismiss another dialog.
async fn prompt_when_available(
    handle: WindowHandle<Workspace>,
    level: PromptLevel,
    message: &str,
    detail: &str,
    buttons: &[&str],
    cx: &mut AsyncApp,
) -> Option<usize> {
    loop {
        if let Some(answer) = handle
            .update(cx, |_, window, cx| {
                (!window.has_active_prompt())
                    .then(|| window.prompt(level, message, Some(detail), buttons, cx))
            })
            .ok()?
        {
            return answer.await.ok();
        }
        cx.background_executor()
            .timer(std::time::Duration::from_secs(1))
            .await;
    }
}
