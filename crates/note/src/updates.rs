use crate::prompt_when_available;
use auto_update::Check;
use gpui::{App, AsyncApp, PromptLevel, Task, WindowHandle};
use release_channel::{CHANNEL, Channel};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};
use workspace::{BuildInfo, CheckForUpdates, Workspace};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    Automatic,
    Manual,
    Installing,
    Installed,
}

struct Updater {
    window: WindowHandle<Workspace>,
    version: &'static str,
    phase: Cell<Phase>,
    check_task: RefCell<Option<Task<()>>>,
}

pub fn start(window: WindowHandle<Workspace>, cx: &mut App) {
    let updater = Rc::new(Updater {
        window,
        version: cx.global::<BuildInfo>().version,
        phase: Cell::new(Phase::Idle),
        check_task: Default::default(),
    });
    let manual = updater.clone();
    cx.subscribe(
        &window.entity(cx).expect("workspace window"),
        move |_, _: &CheckForUpdates, cx| {
            manual.request(Phase::Manual, cx);
        },
    )
    .detach();
    if CHANNEL != Channel::Dev {
        let mut polling = settings::get(cx).auto_update.then(|| updater.poll(cx));
        cx.observe_global::<settings::SettingsStore>(move |cx| {
            if settings::get(cx).auto_update {
                polling.get_or_insert_with(|| updater.poll(cx));
            } else {
                polling.take();
                if updater.phase.get() == Phase::Automatic {
                    updater.check_task.take();
                    updater.phase.set(Phase::Idle);
                    if let Ok(workspace) = window.read(cx) {
                        workspace
                            .update_indicator()
                            .update(cx, |indicator, cx| indicator.end_download(cx));
                    }
                }
            }
        })
        .detach();
    }
}

impl Updater {
    fn poll(self: &Rc<Self>, cx: &App) -> Task<()> {
        let updater = self.clone();
        cx.spawn(async move |cx| {
            loop {
                if !cx.update(|cx| {
                    if updater.window.read(cx).is_err() || updater.phase.get() == Phase::Installed {
                        return false;
                    }
                    updater.request(Phase::Automatic, cx);
                    true
                }) {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_secs(60 * 60))
                    .await;
            }
        })
    }

    fn request(self: &Rc<Self>, trigger: Phase, cx: &App) {
        match self.phase.get() {
            Phase::Automatic | Phase::Manual => {
                // Join an in-flight poll: a manual request should receive its result.
                if trigger == Phase::Manual {
                    self.phase.set(trigger);
                }
                return;
            }
            Phase::Installed => {
                if trigger == Phase::Manual {
                    let window = self.window;
                    cx.spawn(async move |cx| {
                        message(window, i18n::t!("update.restart_manually"), cx).await;
                    })
                    .detach();
                }
                return;
            }
            Phase::Installing => return,
            Phase::Idle => {}
        }
        self.phase.set(trigger);
        let updater = self.clone();
        self.check_task.replace(Some(cx.spawn(async move |cx| {
            updater.run(cx).await;
            updater.phase.set(Phase::Idle);
        })));
    }

    async fn run(self: &Rc<Self>, cx: &mut AsyncApp) {
        let Some(indicator) =
            cx.update(|cx| self.window.read(cx).ok().map(Workspace::update_indicator))
        else {
            return;
        };
        let ready = indicator.read_with(cx, |indicator, _| {
            indicator.ready_version().map(str::to_owned)
        });
        let current = ready.clone().unwrap_or_else(|| self.version.to_owned());
        let (source, proxy) = cx.update(|cx| {
            let settings = settings::get(cx);
            (settings.update_source, settings.proxy.clone())
        });
        let check = cx
            .background_executor()
            .spawn(async move { auto_update::check(&current, proxy.url(), source) })
            .await;
        let manual = self.phase.get() == Phase::Manual;
        let asset = match check {
            Ok(Check::Available(asset)) => asset,
            Ok(Check::Unsupported) => {
                if manual {
                    let detail = if CHANNEL == Channel::Dev {
                        i18n::t!("update.dev")
                    } else {
                        i18n::t!("update.unsupported")
                    };
                    message(self.window, detail, cx).await;
                }
                return;
            }
            Ok(Check::UpToDate) => {
                if manual && ready.is_none() {
                    message(
                        self.window,
                        &i18n::t!("update.current", version = self.version),
                        cx,
                    )
                    .await;
                }
                return;
            }
            Err(error) => {
                self.check_error(format!("{error:#}"), cx).await;
                return;
            }
        };
        indicator.update(cx, |view, cx| {
            view.downloading(asset.version().to_string(), asset.release_notes(), cx)
        });
        // Only whole percentages are reported. Dropping the receiver stops
        // the next progress write, including the reset before a retry.
        let (tx, rx) = async_channel::unbounded();
        let download = cx
            .background_executor()
            .spawn(async move { asset.download(move |p| Ok(tx.try_send(p)?)) });
        while let Ok(mut percent) = rx.recv().await {
            while let Ok(latest) = rx.try_recv() {
                percent = latest;
            }
            indicator.update(cx, |view, cx| view.set_progress(percent, cx));
        }
        let download = match download.await {
            Ok(download) => download,
            Err(error) => {
                indicator.update(cx, |view, cx| view.end_download(cx));
                self.check_error(format!("{error:#}"), cx).await;
                return;
            }
        };
        #[cfg(target_os = "macos")]
        let download = {
            indicator.update(cx, |view, cx| view.preparing(cx));
            let prepared = cx
                .background_executor()
                .spawn(async move { download.prepare() })
                .await;
            match prepared {
                Ok(prepared) => prepared,
                Err(error) => {
                    indicator.update(cx, |view, cx| view.end_download(cx));
                    self.check_error(format!("{error:#}"), cx).await;
                    return;
                }
            }
        };
        let updater = self.clone();
        indicator.update(cx, |view, cx| {
            view.offer(move |cx| updater.install(download, cx), cx);
        });
    }

    fn install(self: Rc<Self>, download: auto_update::Prepared, cx: &App) {
        // A check for a newer package must not publish a second button while
        // the user is installing the already staged update.
        self.check_task.take();
        self.phase.set(Phase::Installing);
        cx.spawn(async move |cx| {
            match cx
                .background_executor()
                .spawn(async move { download.install() })
                .await
            {
                Ok(path) => {
                    self.phase.set(Phase::Installed);
                    self.window
                        .update(cx, |workspace, window, cx| {
                            workspace.restart_after_update(path, window, cx)
                        })
                        .ok();
                }
                Err(error) => {
                    self.phase.set(Phase::Idle);
                    prompt_when_available(
                        self.window,
                        PromptLevel::Warning,
                        i18n::t!("update.failed"),
                        &format!("{error:#}"),
                        &[i18n::t!("common.ok")],
                        cx,
                    )
                    .await;
                }
            }
        })
        .detach();
    }

    async fn check_error(&self, detail: String, cx: &mut AsyncApp) {
        log::warn!("Update check failed: {detail}");
        if self.phase.get() == Phase::Manual {
            prompt_when_available(
                self.window,
                PromptLevel::Warning,
                i18n::t!("update.check_failed"),
                &detail,
                &[i18n::t!("common.ok")],
                cx,
            )
            .await;
        }
    }
}

async fn message(window: WindowHandle<Workspace>, detail: &str, cx: &mut AsyncApp) {
    prompt_when_available(
        window,
        PromptLevel::Info,
        i18n::t!("update.check"),
        detail,
        &[i18n::t!("common.ok")],
        cx,
    )
    .await;
}
