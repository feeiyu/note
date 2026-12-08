// Like Zed, keep the console for debugging but not for Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod updates;

use gpui::*;
use workspace::Workspace;

fn main() {
    env_logger::Builder::from_env(
        env_logger::Env::default()
            .default_filter_or("warn,note=info,gpui_wgpu=info,gpui_linux=info"),
    )
    .init();
    let paths = std::env::args_os()
        .skip(1)
        .map(std::path::PathBuf::from)
        .collect();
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
            let window = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(restored_bounds),
                        window_min_size: Some(size(px(480.), px(320.))),
                        titlebar: Some(TitlebarOptions {
                            title: Some(
                                i18n::t!("workspace.window_title", app = ui::APP_NAME).into(),
                            ),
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
                    |window, cx| {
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
                )
                .expect("open GPUI window");
            updates::start(window, cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.activate(true);
        });
}
