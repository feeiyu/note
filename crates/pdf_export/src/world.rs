use std::sync::LazyLock;
use typst::{
    Library, LibraryExt, World,
    diag::{FileError, FileResult},
    foundations::{Array, Bytes, Datetime, Duration, IntoValue, dict},
    syntax::{FileId, Source},
    text::{Font, FontBook},
    utils::LazyHash,
};
use typst_kit::fonts::{self, FontStore};

static TEMPLATE: LazyLock<Source> = LazyLock::new(|| Source::detached(include_str!("print.typ")));
static FONTS: LazyLock<FontStore> = LazyLock::new(|| {
    let mut store = FontStore::new();
    store.extend(fonts::system());
    for face in mermaid::BUNDLED_FONTS {
        let font = Font::new(Bytes::new(face), 0).expect("bundled IBM Plex Sans");
        // The semibold faces also have a legacy family name "IBM Plex Sans
        // SmBld". Group the four bundled weights/styles under one print family.
        let mut info = font.info().clone();
        info.family = "IBM Plex Sans".into();
        store.push((font, info));
    }
    store
});

/// Only the built-in template is source code. Document text and validated
/// image bytes are passed as values; Typst cannot resolve paths or packages.
pub(super) struct PrintWorld(LazyHash<Library>);

impl PrintWorld {
    pub(super) fn new(body: Array) -> Self {
        let available = |names: &[&str]| -> Array {
            names
                .iter()
                .copied()
                .filter(|n| FONTS.book().contains_family(&n.to_lowercase()))
                .map(IntoValue::into_value)
                .collect()
        };
        let inputs = dict!(
            "body" => body,
            "fonts" => available(&["IBM Plex Sans", "Noto Sans CJK SC", "PingFang SC", "Microsoft YaHei"]),
            "mono" => available(&["DejaVu Sans Mono", "Menlo", "Consolas", "IBM Plex Sans"]),
        );
        Self(LazyHash::new(
            Library::builder().with_inputs(inputs).build(),
        ))
    }
}

impl World for PrintWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.0
    }
    fn main(&self) -> FileId {
        TEMPLATE.id()
    }
    fn source(&self, id: FileId) -> FileResult<Source> {
        (id == self.main())
            .then(|| TEMPLATE.clone())
            .ok_or(FileError::AccessDenied)
    }
    fn file(&self, id: FileId) -> FileResult<Bytes> {
        (id == self.main())
            .then(|| Bytes::from_string(include_str!("print.typ")))
            .ok_or(FileError::AccessDenied)
    }
    fn book(&self) -> &LazyHash<FontBook> {
        FONTS.book()
    }
    fn font(&self, index: usize) -> Option<Font> {
        FONTS.font(index)
    }
    fn today(&self, _: Option<Duration>) -> Option<Datetime> {
        None
    }
}
