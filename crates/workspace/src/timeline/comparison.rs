//! Optional comparison commands for history owners with a text diff renderer.
use super::*;
use crate::compare::Input;

impl Workspace {
    pub(super) fn compare_history(
        &mut self,
        owner: usize,
        path: PathBuf,
        id: VersionId,
        base: Option<VersionId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self
            .tabs
            .iter()
            .find(|tab| tab.id == owner)
            .and_then(|tab| tab.editor.text())
        else {
            return;
        };
        let Some(snapshot) = editor.read(cx).markdown_snapshot() else {
            self.show_transient_notice(i18n::Message::new("files.busy"), cx);
            return;
        };
        let active = self.active;
        let left = base.unwrap_or(id);
        let right = base.map(|_| id);
        let current = Input {
            review_label: None,
            path: path.clone(),
            version: None,
            unsaved: editor.read(cx).is_dirty(),
            snapshot,
        };
        // Resolve by UUID before queuing I/O. Times are only display labels
        // and two separate snapshots can have the same label and contents.
        if let Some((tab, comparison, _)) =
            self.comparison_tab([(&path, Some(left)), (&path, right)], cx)
        {
            comparison.update(cx, |comparison, cx| {
                comparison.revisit_history(owner, current, cx)
            });
            self.activate(tab, window, cx);
            if base.is_some() {
                self.timeline.base = None;
            }
            return;
        }
        let time = |id| {
            self.timeline
                .entries
                .iter()
                .find(|entry| entry.id == id)
                .map(|entry| stamp(entry.timestamp_ms))
        };
        let (Some(left_label), Some(right_label)) = (time(left), time(id)) else {
            return;
        };
        let target = path.clone();
        let result = self.timeline.enqueue(move |store| {
            let history = |id, label| -> io::Result<Input> {
                Ok(Input {
                    review_label: None,
                    path: target.clone(),
                    version: Some((id, label)),
                    unsaved: false,
                    snapshot: text::Buffer::new(text::Rope::from_str(
                        &store.read_for(&target, id)?,
                    ))
                    .snapshot(),
                })
            };
            let left = history(left, left_label)?;
            let right = if base.is_some() {
                history(id, right_label)?
            } else {
                current
            };
            Ok((left, right))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = result.await;
            this.update_in(cx, |this, window, cx| {
                if this.active != active
                    || this.timeline.selected != Some(id)
                    || !this
                        .timeline_owner(cx)
                        .is_some_and(|(tab, source, _)| tab == owner && path == source)
                {
                    return;
                }
                match result {
                    Ok((left, right)) => {
                        this.open_comparison(Some(owner), left, right, window, cx);
                        if base.is_some() && this.timeline.base == base {
                            this.timeline.base = None;
                        }
                    }
                    Err(err) => this.history_error(err, cx),
                }
            })
            .ok();
        })
        .detach();
    }
}
