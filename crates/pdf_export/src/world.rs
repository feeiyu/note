use i18n::Message;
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
    store
});

/// Only the built-in template is source code. Document text and validated
/// image bytes are passed as values; Typst cannot resolve paths or packages.
pub(super) struct PrintWorld(LazyHash<Library>);

impl PrintWorld {
    pub(super) fn new(body: Array, typography: &settings::Typography) -> Result<Self, Message> {
        let book = FONTS.book();
        let installed = |name: &&str| book.contains_family(&name.to_lowercase());
        let preferred = typography.pdf_family();
        let mut sans: Vec<_> = std::iter::once(preferred)
            .chain(
                mermaid::SANS_FAMILIES
                    .iter()
                    .copied()
                    .filter(|name| *name != preferred),
            )
            .filter(installed)
            .collect();
        if sans.is_empty() {
            let fallback = book
                .select_fallback(None, Default::default(), "A")
                .and_then(|index| book.info(index))
                .or_else(|| book.info(0))
                .ok_or_else(|| Message::new("media.no_system_fonts"))?;
            sans.push(&fallback.family);
        }
        let code = typography.code_family();
        let mono: Array = std::iter::once(code)
            .chain(
                ["DejaVu Sans Mono", "Menlo", "Consolas", "Liberation Mono"]
                    .into_iter()
                    .filter(|name| *name != code),
            )
            .filter(installed)
            .chain(sans.iter().copied().filter(|name| *name != code))
            .map(IntoValue::into_value)
            .collect();
        let inputs = dict!(
            "body" => body,
            "fonts" => sans.into_iter().map(IntoValue::into_value).collect::<Array>(),
            "mono" => mono,
        );
        Ok(Self(LazyHash::new(
            Library::builder().with_inputs(inputs).build(),
        )))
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
