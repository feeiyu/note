//! Watch shallow directory listings and open-document parents, including atomic saves.
//! Collapsed, never-read subtrees are deliberately not scanned or watched.
use super::*;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::BTreeSet;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, TrySendError, sync_channel},
};
use std::time::Duration;

pub(super) struct FsWatch {
    watcher: RecommendedWatcher,
    events: Receiver<notify::Result<notify::Event>>,
    paths: BTreeSet<PathBuf>,
    overflow: Arc<AtomicBool>,
    reported_watch_errors: Vec<String>,
    reported_event_error: Option<String>,
}

impl FsWatch {
    fn new() -> notify::Result<Self> {
        let (send, events) = sync_channel(1024);
        let overflow = Arc::new(AtomicBool::new(false));
        let callback_overflow = overflow.clone();
        let watcher = notify::recommended_watcher(move |event| {
            if matches!(send.try_send(event), Err(TrySendError::Full(_))) {
                callback_overflow.store(true, Ordering::Relaxed);
            }
        })?;
        Ok(Self {
            watcher,
            events,
            paths: BTreeSet::new(),
            overflow,
            reported_watch_errors: Vec::new(),
            reported_event_error: None,
        })
    }

    fn sync(&mut self, paths: BTreeSet<PathBuf>) -> Vec<String> {
        for path in self.paths.difference(&paths) {
            let _ = self.watcher.unwatch(path);
        }
        self.paths.retain(|path| paths.contains(path));
        let mut errors = Vec::new();
        for path in paths.difference(&self.paths).cloned().collect::<Vec<_>>() {
            match self.watcher.watch(&path, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    self.paths.insert(path);
                }
                Err(error) => errors.push(format!("{}: {error}", i18n::display_path(path))),
            }
        }
        errors
    }
}

impl Workspace {
    pub(super) fn start_fs_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match FsWatch::new() {
            Ok(watch) => self.folders.watch = Some(watch),
            Err(error) => {
                self.folders.error =
                    Some(i18n::Message::new("files.watch_failed").arg("error", error.to_string()))
            }
        }
        cx.spawn_in(window, async move |workspace, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                if workspace
                    .update_in(cx, |workspace, _, cx| workspace.poll_fs(cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_fs(&mut self, cx: &mut Context<Self>) {
        let mut paths: BTreeSet<_> = self.folders.directories.keys().cloned().collect();
        paths.extend(
            self.folders
                .roots
                .iter()
                .filter_map(|p| p.parent().map(ToOwned::to_owned)),
        );
        for tab in &self.tabs {
            if let Some(editor) = tab.editor.text()
                && editor.read(cx).is_markdown()
            {
                paths.extend(
                    editor
                        .read(cx)
                        .drawing_dependencies()
                        .into_iter()
                        .filter_map(|path| path.parent().map(ToOwned::to_owned)),
                );
            }
            if let Some(parent) = tab
                .editor
                .read(cx)
                .path()
                .or(tab.requested_path.as_deref())
                .and_then(|p| p.parent())
            {
                paths.insert(parent.to_owned());
            }
        }
        let Some(watch) = &mut self.folders.watch else {
            return;
        };
        let previous_paths = watch.paths.clone();
        let errors = watch.sync(paths);
        let mut changed = BTreeSet::new();
        // Catch changes made between the initial read and registration.
        let mut rescan = watch.paths.difference(&previous_paths).next().is_some()
            || watch.overflow.swap(false, Ordering::Relaxed);
        // Bound UI-thread work even when a producer keeps filling the queue.
        for event in watch.events.try_iter().take(1024) {
            match event {
                Ok(event) if !matches!(event.kind, notify::EventKind::Access(_)) => {
                    rescan |= event.need_rescan();
                    if matches!(
                        event.kind,
                        notify::EventKind::Remove(_)
                            | notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
                    ) {
                        let invalid: Vec<_> = watch
                            .paths
                            .iter()
                            .filter(|dir| event.paths.iter().any(|path| dir.starts_with(path)))
                            .cloned()
                            .collect();
                        for path in invalid {
                            let _ = watch.watcher.unwatch(&path);
                            watch.paths.remove(&path);
                        }
                    }
                    changed.extend(event.paths);
                }
                Err(error) => {
                    let message = error.to_string();
                    if watch.reported_event_error.as_ref() != Some(&message) {
                        self.folders.error = Some(
                            i18n::Message::new("files.watch_error").arg("error", message.clone()),
                        );
                        watch.reported_event_error = Some(message);
                    }
                    rescan = true;
                }
                _ => {}
            }
        }
        if !errors.is_empty() && errors != watch.reported_watch_errors {
            self.folders.error =
                Some(i18n::Message::new("files.partial_watch").arg("error", errors.join("; ")));
            cx.notify();
        }
        watch.reported_watch_errors = errors;
        let options = super::project_panel::ScanOptions::from_settings(cx);
        let settings_changed = self.folders.scan_options != options;
        if settings_changed {
            self.folders.scan_options = options;
        }
        if changed.is_empty() && !rescan && !settings_changed {
            return;
        }
        let directories: Vec<_> = self
            .folders
            .directories
            .keys()
            .filter(|dir| {
                settings_changed
                    || rescan
                    || changed.iter().any(|path| {
                        path.parent() == Some(dir.as_path())
                            || dir.starts_with(path)
                            || path.file_name().is_some_and(|name| name == ".gitignore")
                    })
            })
            .cloned()
            .collect();
        for dir in directories {
            self.load_directory(dir, cx);
        }
        let path_changed = |path: &std::path::Path| {
            rescan || changed.iter().any(|change| path.starts_with(change))
        };
        let drawing_changed = rescan || changed.iter().any(|path| drawing_ui::is_drawing(path));
        let mut seen = BTreeSet::new();
        for tab in &self.tabs {
            let first = seen.insert(tab.document);
            let refresh = tab.editor.read(cx).path().is_some_and(path_changed);
            match &tab.editor {
                DocumentView::Drawing(editor) if refresh => {
                    editor.update(cx, |editor, cx| editor.refresh_from_disk(cx));
                }
                DocumentView::Image(view) if refresh => {
                    view.update(cx, |view, cx| view.refresh_from_disk(cx));
                }
                DocumentView::Text(editor) => {
                    let text = editor.read(cx);
                    let comments_changed = text.comment_path().as_deref().is_some_and(path_changed);
                    if text.is_markdown()
                        && (drawing_changed
                            || text
                                .drawing_dependencies()
                                .iter()
                                .any(|path| path_changed(path)))
                    {
                        editor.update(cx, |editor, cx| editor.invalidate_drawing(None, cx));
                    }
                    if first && refresh {
                        editor.update(cx, |editor, cx| editor.refresh_from_disk(cx));
                    }
                    if first && comments_changed {
                        editor.update(cx, |editor, cx| editor.refresh_comments(cx));
                    }
                }
                _ => {}
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{FsWatch, Workspace};
    use gpui::{EntityInputHandler, TestAppContext};
    use std::time::{Duration, Instant};

    #[test]
    fn native_watcher_observes_create_and_atomic_replace() {
        let root = tempfile::tempdir().unwrap();
        let mut watch = FsWatch::new().unwrap();
        assert!(watch.sync([root.path().to_owned()].into()).is_empty());
        let path = root.path().join("note.md");
        std::fs::write(&path, "first").unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let event = watch
                .events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap()
                .unwrap();
            if event.paths.contains(&path) {
                break;
            }
        }
        while watch.events.try_recv().is_ok() {}
        let temporary = root.path().join("temp.md");
        std::fs::write(&temporary, "replacement").unwrap();
        std::fs::rename(&temporary, &path).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let event = watch
                .events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap()
                .unwrap();
            if event.paths.contains(&path) {
                break;
            }
        }
        assert!(watch.sync(Default::default()).is_empty());
        assert!(watch.paths.is_empty());
    }

    #[gpui::test]
    fn event_pump_refreshes_tree_and_document_without_reopening(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("note.md");
        std::fs::write(&file, "original").unwrap();
        let (workspace, visual) = cx.add_window_view(|window, cx| {
            Workspace::new(vec![root.path().into(), file.clone()], window, cx)
        });
        visual.run_until_parked();
        let (send, receive) = std::sync::mpsc::channel();
        workspace.update(visual, |workspace, _| {
            workspace.folders.watch.as_mut().unwrap().events = receive;
        });
        let new_file = root.path().join("new.md");
        std::fs::write(&new_file, "new").unwrap();
        std::fs::write(&file, "external").unwrap();
        send.send(Ok(notify::Event::new(notify::EventKind::Create(
            notify::event::CreateKind::File,
        ))
        .add_path(new_file)))
            .unwrap();
        send.send(Ok(notify::Event::new(notify::EventKind::Modify(
            notify::event::ModifyKind::Any,
        ))
        .add_path(file.clone())))
            .unwrap();
        visual.executor().advance_clock(Duration::from_millis(200));
        visual.run_until_parked();
        visual.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                assert!(matches!(workspace.folders.directories.get(root.path()),
                Some(crate::project_panel::Directory::Loaded(entries)) if entries.len() == 2));
                workspace
                    .tabs
                    .last()
                    .unwrap()
                    .editor
                    .text()
                    .unwrap()
                    .update(cx, |editor, cx| {
                        assert_eq!(
                            editor.text_for_range(0..usize::MAX, &mut None, window, cx),
                            Some("external".into())
                        );
                        assert!(!editor.is_dirty());
                    });
            })
        });
        visual.update(|window, _| window.remove_window());
    }

    #[gpui::test]
    fn event_pump_reloads_an_open_image_without_creating_another_tab(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("picture.svg");
        let svg = |width| {
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="16"><rect width="{width}" height="16"/></svg>"#
            )
        };
        std::fs::write(&file, svg(24)).unwrap();
        let (workspace, visual) =
            cx.add_window_view(|window, cx| Workspace::new(vec![file.clone()], window, cx));
        visual.run_until_parked();
        let (send, receive) = std::sync::mpsc::channel();
        let view = workspace.update(visual, |workspace, cx| {
            workspace.folders.watch.as_mut().unwrap().events = receive;
            let view = &workspace.tabs[0].editor;
            assert_eq!(view.read(cx).status_summary(cx).unwrap(), "24 × 16 px");
            view.clone()
        });

        std::fs::write(&file, svg(48)).unwrap();
        send.send(Ok(notify::Event::new(notify::EventKind::Modify(
            notify::event::ModifyKind::Any,
        ))
        .add_path(file)))
            .unwrap();
        visual.executor().advance_clock(Duration::from_millis(200));
        visual.run_until_parked();
        workspace.read_with(visual, |workspace, cx| {
            assert_eq!(workspace.tabs.len(), 1);
            assert_eq!(workspace.tabs[0].editor, view);
            assert_eq!(view.read(cx).status_summary(cx).unwrap(), "48 × 16 px");
            assert!(!workspace.is_dirty(cx));
        });
        visual.update(|window, _| window.remove_window());
    }
}
