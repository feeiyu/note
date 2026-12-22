//! Sidebar visibility is independent of folds in the Markdown body.
use language::Heading;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Weak},
};

// Titles survive line shifts; the ordinal distinguishes same-named siblings.
type HeadingPath = Vec<(Arc<str>, usize)>;

fn expanded_by_default(path: &HeadingPath) -> bool {
    path.len() == 1
}

/// Only branches toggled away from the two-level default need to be saved.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OutlineFolds(Arc<BTreeSet<HeadingPath>>);

#[derive(Clone)]
pub(super) struct Row {
    pub index: usize,
    pub depth: usize,
    pub branch: Option<(HeadingPath, bool)>,
}

#[derive(Default)]
pub struct OutlineTree {
    pub folds: OutlineFolds,
    source: Weak<Vec<Heading>>,
    pub(super) rows: Vec<Row>,
}

impl OutlineTree {
    pub fn restore(&mut self, folds: OutlineFolds) {
        self.folds = folds;
        self.source = Weak::new();
    }

    pub fn set_expanded(&mut self, path: &HeadingPath, expanded: bool) {
        let overrides = Arc::make_mut(&mut self.folds.0);
        if expanded == expanded_by_default(path) {
            overrides.remove(path);
        } else {
            overrides.insert(path.clone());
        }
        self.source = Weak::new();
    }

    pub fn refresh(&mut self, headings: &Arc<Vec<Heading>>) {
        let source = Arc::downgrade(headings);
        if !self.source.ptr_eq(&source) {
            self.source = source;
            self.rows.clear();
            let mut next = 0;
            self.append_children(headings, 0, &mut next, &mut Vec::new());
        }
    }

    fn append_children(
        &mut self,
        headings: &[Heading],
        parent_level: usize,
        next: &mut usize,
        path: &mut HeadingPath,
    ) {
        let mut ordinals = HashMap::new();
        while let Some(heading) = headings.get(*next).filter(|h| h.level > parent_level) {
            let index = *next;
            *next += 1;
            let depth = path.len();
            let key = heading.outline_key();
            let count = ordinals.entry(key).or_insert(0);
            let ordinal = *count;
            *count += 1;
            if headings.get(*next).is_none_or(|h| h.level <= heading.level) {
                self.rows.push(Row {
                    index,
                    depth,
                    branch: None,
                });
                continue;
            }
            path.push((Arc::from(key), ordinal));
            let expanded = expanded_by_default(path) != self.folds.0.contains(path);
            self.rows.push(Row {
                index,
                depth,
                branch: Some((path.clone(), expanded)),
            });
            if expanded {
                self.append_children(headings, heading.level, next, path);
            } else {
                while headings.get(*next).is_some_and(|h| h.level > heading.level) {
                    *next += 1;
                }
            }
            path.pop();
        }
    }

    // A hidden heading is represented by its nearest visible ancestor.
    pub fn visible_position(&self, index: usize) -> Option<usize> {
        self.rows
            .partition_point(|row| row.index <= index)
            .checked_sub(1)
    }
}
