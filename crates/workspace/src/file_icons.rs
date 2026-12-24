//! Shared file icon rules for the directory tree and tab strip.
use crate::document_view::{DocumentKind, DocumentRef};
use std::path::Path;
use ui::Icon;

pub(super) fn for_path(path: &Path) -> Icon {
    // Keep Markdown, image and compound whiteboard suffixes in sync with file opening.
    resolve(DocumentKind::for_path(path), Some(path))
}

pub(super) fn for_document(document: DocumentRef<'_>, path: Option<&Path>) -> Icon {
    if let Some(path) = path {
        return for_path(path);
    }
    // Untitled documents have no extension yet.
    let kind = match document {
        DocumentRef::Text(editor) if editor.is_markdown() => DocumentKind::Markdown,
        DocumentRef::Text(_) => DocumentKind::PlainText,
        DocumentRef::Drawing(_) => DocumentKind::Drawing,
        DocumentRef::Compare(view) if view.single => return Icon::Eye,
        DocumentRef::Compare(_) => return Icon::FileDiff,
        DocumentRef::Image(_) => DocumentKind::Image,
    };
    resolve(kind, None)
}

fn resolve(kind: DocumentKind, path: Option<&Path>) -> Icon {
    match kind {
        DocumentKind::Markdown => Icon::Book,
        DocumentKind::Drawing => Icon::Paintbrush,
        DocumentKind::Image => Icon::Image,
        DocumentKind::PlainText => {
            let extension = path
                .and_then(Path::extension)
                .and_then(|ext| ext.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            // Add suffixes here when they only change the icon, not the view.
            match extension.as_str() {
                "txt" | "text" | "log" => Icon::FileText,
                "js" | "jsx" | "mjs" | "cjs" => Icon::FileJavaScript,
                "cpp" | "c++" | "cc" | "cxx" | "hpp" | "h++" | "hh" | "hxx" => Icon::FileCpp,
                "rs" | "py" | "ts" | "tsx" | "mts" | "cts" | "c" | "h" | "go" | "java" | "sh"
                | "json" | "toml" | "yaml" | "yml" | "html" | "css" => Icon::Code,
                _ => Icon::File,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_file_suffixes_case_insensitively() {
        for (name, icon) in [
            ("笔记.MD", Icon::Book),
            ("note.markdown", Icon::Book),
            ("note.mdx", Icon::Book),
            ("board.excalidraw.backup.md", Icon::Book),
            ("board.excalidraw", Icon::Paintbrush),
            ("board.Excalidraw.MD", Icon::Paintbrush),
            ("photo.PNG", Icon::Image),
            ("picture.img", Icon::Image),
            ("image.svg", Icon::Image),
            ("notes.TXT", Icon::FileText),
            ("notes.text", Icon::FileText),
            ("run.log", Icon::FileText),
            ("main.JS", Icon::FileJavaScript),
            ("app.jsx", Icon::FileJavaScript),
            ("module.mjs", Icon::FileJavaScript),
            ("module.cjs", Icon::FileJavaScript),
            ("main.CPP", Icon::FileCpp),
            ("main.c++", Icon::FileCpp),
            ("main.cc", Icon::FileCpp),
            ("main.cxx", Icon::FileCpp),
            ("header.hpp", Icon::FileCpp),
            ("header.hxx", Icon::FileCpp),
            ("main.rs", Icon::Code),
            ("types.ts", Icon::Code),
            ("config.toml", Icon::Code),
            ("README", Icon::File),
            (".gitignore", Icon::File),
            ("unknown.ext", Icon::File),
            ("board.excalidraw.md.bak", Icon::File),
        ] {
            assert_eq!(for_path(Path::new(name)), icon, "{name}");
        }
    }
}
