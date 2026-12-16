use hayro_syntax::Pdf;
use std::path::Path;
use text::{Buffer, Rope, Snapshot};

fn snapshot(text: &str) -> Snapshot {
    Buffer::new(Rope::from_str(text)).snapshot()
}

#[test]
fn typesets_markdown_fixtures_with_the_embedded_engine() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    for name in ["markdown-basics.md", "mermaid.md", "math.md"] {
        let path = fixtures.join(name);
        let bytes = pdf_export::render(
            &Buffer::open(&path).unwrap().snapshot(),
            Some(&path),
            &Default::default(),
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        let pdf = Pdf::new(bytes).unwrap();
        assert!(!pdf.pages().is_empty());
        let (width, height) = pdf.pages()[0].base_dimensions();
        assert!((width - 595.).abs() < 1. && (height - 842.).abs() < 1.);
    }
}

#[test]
fn paginates_tables_and_treats_typst_markup_as_literal_text() {
    let mut source =
        String::from("# 报告\n\n#panic(\"this is text\")\n\n| Row | Value |\n| --- | --- |\n");
    for i in 0..120 {
        source.push_str(&format!("| {i} | 中文 |\n"));
    }
    let pdf = Pdf::new(pdf_export::render(&snapshot(&source), None, &Default::default()).unwrap())
        .unwrap();
    assert!(pdf.pages().len() >= 3);
}

#[test]
fn destination_extension_and_atomic_publication_protect_existing_files() {
    let dir = tempfile::tempdir().unwrap();
    let doc = dir.path().join("source.md");
    std::fs::write(&doc, "Original Markdown").unwrap();
    let draft = snapshot("Unsaved text");
    let fonts = settings::Typography::default();
    assert!(pdf_export::write(&draft, Some(&doc), &doc, &fonts).is_err());
    let pdf = dir.path().join("report.pdf");
    let stem = dir.path().join("report");
    assert_eq!(
        pdf_export::write(&draft, Some(&doc), &stem, &fonts).unwrap(),
        pdf
    );
    let original = std::fs::read(&pdf).unwrap();
    assert!(original.starts_with(b"%PDF-"));
    assert!(pdf_export::write(&snapshot("Other text"), Some(&doc), &stem, &fonts).is_err());
    assert!(pdf_export::write(&snapshot("![](missing.png)"), Some(&doc), &pdf, &fonts).is_err());
    assert_eq!(std::fs::read(&pdf).unwrap(), original);
    assert_eq!(std::fs::read_to_string(&doc).unwrap(), "Original Markdown");
}
