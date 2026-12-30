//! A finder session takes a snapshot of the window, not the expanded file tree.
use super::search::{BATCH_SIZE, Candidate, Hit, Request};
use crate::{DocumentKind, Workspace, project_panel::ScanOptions};
use async_channel::Sender;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

pub(super) struct Scope {
    folders: Vec<PathBuf>,
    open: Vec<PathBuf>,
    recent: Vec<PathBuf>,
    options: ScanOptions,
}

impl Scope {
    pub fn new(workspace: &Workspace, cx: &gpui::App) -> Self {
        Self {
            folders: workspace.folders.roots.clone(),
            open: workspace
                .documents()
                .filter_map(|tab| tab.requested_path.clone())
                .collect(),
            recent: workspace
                .visited_files()
                .chain(&workspace.recent_files)
                .cloned()
                .collect(),
            options: ScanOptions::from_settings(cx),
        }
    }

    // Only explicitly opened folders are recursive. A loose file contributes
    // its siblings, never descendants or the parents of recently closed files.
    fn roots(&self) -> Vec<(&Path, bool)> {
        let mut roots: Vec<_> = self.folders.iter().map(|p| (p.as_path(), true)).collect();
        for path in &self.open {
            if self.folders.iter().any(|root| path.starts_with(root)) {
                continue;
            }
            if let Some(parent) = path.parent()
                && !roots.iter().any(|(root, _)| *root == parent)
            {
                roots.push((parent, false));
            }
        }
        roots
    }

    fn label(&self, path: &Path) -> String {
        let root = self
            .folders
            .iter()
            .filter(|root| path.starts_with(root))
            .max_by_key(|root| root.components().count());
        let base = match root {
            Some(root) if self.folders.len() == 1 => Some(root.as_path()),
            Some(root) => root.parent(),
            None => None,
        };
        let label = i18n::display_path(
            base.and_then(|base| path.strip_prefix(base).ok())
                .unwrap_or(path),
        );
        if cfg!(windows) {
            label.replace('\\', "/")
        } else {
            label
        }
    }

    /// An explicit path is independent of directory traversal and ignore rules.
    /// Resolve just this file, without adding it or its siblings to the scan.
    pub fn absolute_hit(&self, path: &Path) -> Option<Hit> {
        let path = path.canonicalize().ok()?;
        if !path.is_file() {
            return None;
        }
        let label = self.label(&path);
        let name_start = label.rfind('/').map_or(0, |i| i + 1);
        Some(Hit {
            is_recent: self.open.contains(&path) || self.recent.contains(&path),
            highlights: std::iter::once(name_start..label.len()).collect(),
            path,
            label,
        })
    }

    pub fn scan(&self, tx: &Sender<Request>) -> std::io::Result<()> {
        let mut history = HashSet::new();
        let mut batch = Vec::new();
        for path in self.recent.iter().chain(&self.open) {
            if tx.is_closed() {
                return Ok(());
            }
            if history.insert(path) && (self.open.contains(path) || path.is_file()) {
                batch.push(Candidate {
                    label: self.label(path),
                    path: path.clone(),
                    recent: Some(batch.len()),
                });
            }
        }
        if tx.try_send(Request::Files(batch)).is_err() {
            return Ok(());
        }

        let filters = self.options.filters()?;
        let roots = self.roots();
        let mut batch = Vec::new();
        for &(root, recursive) in &roots {
            let mut ignores = ignore::WalkBuilder::new(root)
                .hidden(false)
                .ignore(false)
                .require_git(false)
                .build_matchers()
                .pop()
                .unwrap();
            let mut dirs = vec![root.to_owned()];
            while let Some(dir) = dirs.pop() {
                if tx.is_closed() {
                    return Ok(());
                }
                let Ok(entries) = std::fs::read_dir(dir) else {
                    continue;
                };
                for entry in entries.flatten() {
                    if tx.is_closed() {
                        return Ok(());
                    }
                    let Ok(kind) = entry.file_type() else {
                        continue;
                    };
                    if !kind.is_file() && !(recursive && kind.is_dir()) {
                        continue;
                    }
                    let path = entry.path();
                    let relative = path.strip_prefix(root).unwrap();
                    let ignored = ignores.matched(relative, kind.is_dir()).is_ignore();
                    if !filters.allows(&path, ignored) {
                        continue;
                    }
                    if kind.is_dir() {
                        // Nested roots get their own walk with their own ignore context.
                        if !roots.iter().any(|(other, _)| *other == path) {
                            dirs.push(path);
                        }
                    } else if !history.contains(&path) && !DocumentKind::is_comment_file(&path) {
                        batch.push(Candidate {
                            label: self.label(&path),
                            path,
                            recent: None,
                        });
                        if batch.len() == BATCH_SIZE
                            && tx
                                .try_send(Request::Files(std::mem::take(&mut batch)))
                                .is_err()
                        {
                            return Ok(());
                        }
                    }
                }
            }
            if !batch.is_empty()
                && tx
                    .try_send(Request::Files(std::mem::take(&mut batch)))
                    .is_err()
            {
                break;
            }
        }
        Ok(())
    }
}
