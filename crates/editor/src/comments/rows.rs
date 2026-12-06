//! Immutable inputs to the comment list's background projection. Row indices
//! belong to exactly one review. Navigation always uses live UUID/byte anchors.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Binding {
    Attached,
    Modified,
    Ambiguous,
    Orphaned,
    Loading,
}

impl Binding {
    pub(super) fn attached(self) -> bool {
        matches!(self, Self::Attached | Self::Modified)
    }
}

pub(super) type Order = Arc<[(usize, Binding)]>;

#[derive(Clone)]
pub(super) struct RowVersion {
    pub file: Arc<Review>,
    revision: u64,
}

impl RowVersion {
    pub(super) fn current(&self, comments: &Comments) -> bool {
        Arc::ptr_eq(&self.file, &comments.file) && self.revision == comments.row_revision
    }
}

pub(super) struct PanelRows {
    pub version: RowVersion,
    pub order: Order,
}

pub(super) struct RowRequest {
    version: RowVersion,
    locations: Arc<Locations>,
    rope: Rope,
}

impl RowRequest {
    pub(super) fn capture(e: &Editor) -> Self {
        Self {
            version: RowVersion {
                file: e.comments.file.clone(),
                revision: e.comments.row_revision,
            },
            locations: e.comments.locations.clone(),
            rope: e.buffer.rope().clone(),
        }
    }

    /// Do not run on the UI thread. Compare to the last installed order here
    /// too, so accepting an unchanged result only needs a pointer comparison.
    pub(super) fn project(self, previous: Option<Order>) -> PanelRows {
        let mut entries: Vec<_> = self
            .version
            .file
            .threads
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let (attached, binding) = match self.locations.get(&t.id) {
                    Some(Location::Attached(r)) => {
                        let modified = self
                            .rope
                            .get_byte_slice(r.clone())
                            .is_some_and(|s| s != t.original_quote.as_str());
                        (
                            Some(r),
                            if modified {
                                Binding::Modified
                            } else {
                                Binding::Attached
                            },
                        )
                    }
                    Some(Location::Ambiguous) => (None, Binding::Ambiguous),
                    Some(Location::Deleted | Location::Orphaned) => (None, Binding::Orphaned),
                    None => (None, Binding::Loading),
                };
                let (start, end) = attached.map_or((t.anchor.start_byte, t.anchor.end_byte), |r| {
                    (r.start, r.end)
                });
                ((attached.is_none(), start, end, i), binding)
            })
            .collect();
        // Original file order breaks ties, even for identical overlapping quotes.
        entries.sort_unstable_by_key(|(key, _)| *key);
        let ordered = entries.iter().map(|(key, binding)| (key.3, *binding));
        let order = match previous {
            Some(old) if old.iter().copied().eq(ordered.clone()) => old,
            _ => ordered.collect(),
        };
        PanelRows {
            version: self.version,
            order,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Comments, Editor, RowRequest};
    use gpui::{AppContext, TestAppContext};

    #[gpui::test]
    fn replacing_the_review_invalidates_an_in_flight_order(cx: &mut TestAppContext) {
        cx.update(theme::init);
        let editor = cx.new(Editor::empty);
        let old = editor.update(cx, |e, _| {
            let old = RowRequest::capture(e);
            // Reopening the document can reset even the revision and disk
            // fingerprint. Never index the replacement review with old rows.
            e.comments = Comments::default();
            old
        });
        let result = old.project(None);
        assert!(!editor.read_with(cx, |e, _| result.version.current(&e.comments)));
    }
}
