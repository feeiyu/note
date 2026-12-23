//! Immutable inputs to the comment list's background projection. Row indices
//! belong to exactly one review. Navigation always uses live UUID/byte anchors.
use crate::{Location, Locations, Review, Session};
use std::sync::Arc;
use text::Rope;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binding {
    Attached,
    Modified,
    Ambiguous,
    Orphaned,
    Deleted,
    Loading,
}

impl Binding {
    pub fn attached(self) -> bool {
        matches!(self, Self::Attached | Self::Modified)
    }
}

type Order = Arc<[(usize, Binding)]>;

#[derive(Clone)]
pub struct Rows {
    file: Arc<Review>,
    revision: u64,
    order: Order,
}

impl Rows {
    pub fn current(&self, session: &Session) -> bool {
        self.matches_review(session) && self.revision == session.row_revision
    }

    /// During a text edit the previous order can still index this same review.
    pub fn matches_review(&self, session: &Session) -> bool {
        Arc::ptr_eq(&self.file, session.review())
    }

    pub fn same_contents(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.file, &other.file) && Arc::ptr_eq(&self.order, &other.order)
    }

    pub fn order(&self) -> &[(usize, Binding)] {
        &self.order
    }
}

pub struct RowRequest {
    file: Arc<Review>,
    revision: u64,
    locations: Arc<Locations>,
    rope: Rope,
    previous: Option<Order>,
}

impl Session {
    pub fn row_request(&self, rope: &Rope, previous: Option<&Rows>) -> RowRequest {
        RowRequest {
            file: self.review().clone(),
            revision: self.row_revision,
            locations: self.locations().clone(),
            rope: rope.clone(),
            previous: previous.map(|rows| rows.order.clone()),
        }
    }
}

impl RowRequest {
    /// Do not run on the UI thread. Compare to the last installed order here
    /// too, so accepting an unchanged result only needs a pointer comparison.
    pub fn project(self) -> Rows {
        let mut entries: Vec<_> = self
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
                    Some(Location::Deleted) => (None, Binding::Deleted),
                    Some(Location::Orphaned) => (None, Binding::Orphaned),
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
        let order = match self.previous {
            Some(old) if old.iter().copied().eq(ordered.clone()) => old,
            _ => ordered.collect(),
        };
        Rows {
            file: self.file,
            revision: self.revision,
            order,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Change, Comment};
    use text::EditSpan;

    #[test]
    fn replacing_the_review_invalidates_an_in_flight_order() {
        let old = Session::default().row_request(&Rope::new(), None);
        // Reopening a document may reset even its revision and fingerprint.
        assert!(!old.project().current(&Session::default()));
    }

    #[test]
    fn live_order_breaks_ties_by_file_index_and_reuses_unchanged_projections() {
        let mut session = Session::default();
        let rope = Rope::from_str("abcdef");
        for range in [4..6, 1..4, 1..4, 1..2, 0..1] {
            let write = session.begin_write(Change::Add(range, Comment::local("why?".into())));
            session.finish_write(write.run(None, &rope)).unwrap();
        }
        let initial = session.row_request(&rope, None).project();
        let edit = |start_byte, old_end_byte, new_end_byte| {
            std::iter::once(EditSpan {
                start_byte,
                old_end_byte,
                new_end_byte,
            })
        };
        session.rebase(0, edit(0, 0, 1), None, Some(0));
        assert!(initial.current(&session), "all ranges merely shifted");
        session.rebase(1, edit(1, 2, 1), None, Some(1));
        assert!(!initial.current(&session));
        let stale = session.row_request(&Rope::from_str("_bcdef"), Some(&initial));
        session.rebase(2, edit(2, 3, 3), None, Some(2));
        assert!(!stale.project().current(&session));
        let rows = session
            .row_request(&Rope::from_str("_bXdef"), Some(&initial))
            .project();
        assert_eq!(
            rows.order(),
            &[
                (3, Binding::Attached),
                (1, Binding::Modified),
                (2, Binding::Modified),
                (0, Binding::Attached),
                (4, Binding::Deleted),
            ]
        );
        session.rebase(3, edit(2, 3, 3), None, Some(3));
        let latest = session
            .row_request(&Rope::from_str("_bYdef"), Some(&rows))
            .project();
        assert!(latest.current(&session));
        assert!(!rows.current(&session));
        assert!(rows.same_contents(&latest));
    }
}
