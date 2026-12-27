//! Export a Markdown buffer as a paginated PDF using the embedded Typst engine.
mod markdown;
mod world;

use i18n::Message;
use std::{
    io::Write,
    path::{Path, PathBuf},
};
use text::Snapshot;
use typst::diag::SourceDiagnostic;

/// Runs entirely on the caller's background thread. No external process or
/// temporary Markdown file is needed; `document` is only an attachment base.
pub fn render(
    snapshot: &Snapshot,
    document: Option<&Path>,
    typography: &settings::Typography,
) -> Result<Vec<u8>, Message> {
    let body = markdown::body(snapshot, document, typography)?;
    let world = world::PrintWorld::new(body, typography)?;
    let result = typst::compile(&world)
        .output
        .and_then(|pages| typst_pdf::pdf(&pages, &Default::default()));
    // Note is long-lived, unlike a command line invocation. Do not retain
    // previous documents and their decoded images in Typst's memoization cache.
    typst::comemo::evict(0);
    result.map_err(|diagnostics| {
        diagnostics
            .iter()
            .map(|d: &SourceDiagnostic| d.message.as_str())
            .collect::<Vec<_>>()
            .join("\n")
            .into()
    })
}

/// Publish only a complete PDF. The native dialog confirms replacement of the
/// exact name it returns, not of an existing name with an inferred extension.
pub fn write(
    snapshot: &Snapshot,
    document: Option<&Path>,
    chosen: &Path,
    typography: &settings::Typography,
) -> Result<PathBuf, Message> {
    let inferred = chosen.extension().is_none();
    let path = if inferred {
        chosen.with_extension("pdf")
    } else if chosen
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
    {
        chosen.to_owned()
    } else {
        return Err(Message::new("pdf.extension"));
    };
    let bytes = render(snapshot, document, typography)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let io_error =
        |err: std::io::Error| Message::from(format!("{}: {err}", i18n::display_path(&path)));
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(io_error)?;
    file.write_all(&bytes).map_err(io_error)?;
    file.as_file().sync_all().map_err(io_error)?;
    if inferred {
        file.persist_noclobber(&path).map_err(|err| {
            if err.error.kind() == std::io::ErrorKind::AlreadyExists {
                Message::new("pdf.exists").arg("path", i18n::display_path(&path))
            } else {
                io_error(err.error)
            }
        })?;
    } else {
        file.persist(&path).map_err(|err| io_error(err.error))?;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use typst::layout::{Abs, Frame, FrameItem};

    #[test]
    fn mermaid_gallery_is_exported_as_vectors_not_source_code() {
        use typst::foundations::Value;
        let source = include_str!("../../../tests/fixtures/mermaid.md");
        let snapshot = text::Buffer::new(text::Rope::from_str(source)).snapshot();
        let body = markdown::body(&snapshot, None, &Default::default()).unwrap();
        let vectors = body
            .iter()
            .filter(|item| {
                let Value::Dict(dict) = item else {
                    return false;
                };
                matches!(dict.get("format"), Ok(Value::Str(s)) if s.as_str() == "svg")
            })
            .count();
        assert_eq!(vectors, source.matches("```mermaid").count());
    }

    #[test]
    fn pdf_text_and_code_resolve_font_preferences_independently() {
        use typst::World;
        fn fonts(frame: &Frame, out: &mut Vec<String>) {
            for (_, item) in frame.items() {
                match item {
                    FrameItem::Group(group) => fonts(&group.frame, out),
                    FrameItem::Text(run) => out.push(run.font.font().info().family.clone()),
                    _ => {}
                }
            }
        }
        let snapshot = text::Buffer::new(text::Rope::from_str("Body\n\n```\nCode\n```")).snapshot();
        let mut typography = settings::Typography::default();
        let world = world::PrintWorld::new(Default::default(), &typography).unwrap();
        let Some([body, code]) = [
            ["DejaVu Sans", "DejaVu Sans Mono"],
            ["Segoe UI", "Consolas"],
            ["Helvetica Neue", "Menlo"],
        ]
        .into_iter()
        .find(|pair| {
            pair.iter()
                .all(|name| world.book().contains_family(&name.to_lowercase()))
        }) else {
            return;
        };
        typography.code_font_family = Some(code.into());
        typography.pdf_font_family = Some(body.into());
        for expected in [code, body] {
            let content = markdown::body(&snapshot, None, &typography).unwrap();
            let world = world::PrintWorld::new(content, &typography).unwrap();
            let document = typst::compile(&world).output.unwrap();
            typst_pdf::pdf(&document, &Default::default()).unwrap();
            let mut actual = Vec::new();
            fonts(&document.pages()[0].frame, &mut actual);
            assert_eq!(actual.first().unwrap(), body);
            assert_eq!(actual.last().unwrap(), expected);
            typography.code_font_family = Some(body.into());
        }
    }

    #[test]
    fn long_code_stays_within_the_margin_without_altering_its_text() {
        fn collect(frame: &Frame, offset: Abs, right: Abs, text: &mut String) {
            for (pos, item) in frame.items() {
                let x = offset + pos.x;
                match item {
                    FrameItem::Group(group) => collect(&group.frame, x, right, text),
                    FrameItem::Text(run) => {
                        assert!(x + run.width() <= right + Abs::pt(0.1));
                        text.push_str(&run.text);
                    }
                    _ => {}
                }
            }
        }
        let token = "0123456789".repeat(24);
        let source = format!("```text\n{token}\n```");
        let snapshot = text::Buffer::new(text::Rope::from_str(&source)).snapshot();
        let typography = settings::Typography::default();
        let body = markdown::body(&snapshot, None, &typography).unwrap();
        let world = world::PrintWorld::new(body, &typography).unwrap();
        let document = typst::compile(&world).output.unwrap();
        typst_pdf::pdf(&document, &Default::default()).unwrap();
        let frame = &document.pages()[0].frame;
        let mut text = String::new();
        collect(frame, Abs::zero(), frame.width() - Abs::mm(18.), &mut text);
        assert_eq!(text, token);
    }
}
