//! Reproducible headless benchmark, not a substitute for input-to-paint latency.
//! cargo run --release -p language --example large_file -- 100
use language::{LanguageWorker, Viewport, collect_outline, line_window, markdown_parser, parse};
use std::{
    hint::black_box,
    io::Write,
    time::{Duration, Instant},
};
use text::Buffer;

fn percentile(values: &mut [f64], fraction: f64) -> f64 {
    values.sort_by(f64::total_cmp);
    values[((values.len() - 1) as f64 * fraction).ceil() as usize]
}

fn main() {
    let mib: usize = std::env::args()
        .nth(1)
        .unwrap_or("100".into())
        .parse()
        .unwrap();
    let target = mib * 1024 * 1024;
    let long_line = std::env::args().any(|arg| arg == "--long-line");
    let samples: usize = std::env::args()
        .find_map(|arg| arg.strip_prefix("--samples=").and_then(|n| n.parse().ok()))
        .unwrap_or(12);
    assert!(samples > 0);
    let mut block = String::from("# Section 中文\n\n");
    for _ in 0..24 {
        block.push_str(
            "A paragraph with **bold**, `inline code`, and a [link](https://example.com).\n",
        );
    }
    block.push_str("\n```rust\nfn main() { let answer = 42; }\n```\n\n");
    if long_line {
        block = "x".repeat(4096);
    }
    let mut file = tempfile::NamedTempFile::new().unwrap();
    let mut written = 0;
    while written < target {
        file.write_all(block.as_bytes()).unwrap();
        written += block.len();
    }
    file.flush().unwrap();
    let started = Instant::now();
    let mut buffer = Buffer::open(file.path()).unwrap();
    println!(
        "fixture_bytes={} lines={} open_ms={:.3}",
        buffer.rope().len_bytes(),
        buffer.rope().len_lines(),
        started.elapsed().as_secs_f64() * 1000.
    );
    let worker = LanguageWorker::new();
    let mut previews = Vec::new();
    for n in 0..12 {
        let row = buffer.rope().len_lines() * (n % 3) / 4;
        let viewport = Viewport {
            lines: row..(row + 40).min(buffer.rope().len_lines()),
            column: 0,
        };
        let started = Instant::now();
        worker.request(buffer.snapshot(), viewport.clone(), None, false);
        loop {
            if let Some(result) = worker.take_preview()
                && result.viewport == viewport
            {
                previews.push(started.elapsed().as_secs_f64() * 1000.);
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "preview exceeded 10s"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    drop(worker);
    println!(
        "background_preview_ms p50={:.3} p95={:.3}",
        percentile(&mut previews, 0.5),
        percentile(&mut previews, 0.95)
    );
    let mut parser = markdown_parser();
    let started = Instant::now();
    let mut tree = parse(&mut parser, &buffer.snapshot(), None);
    println!(
        "initial_parse_ms={:.3}",
        started.elapsed().as_secs_f64() * 1000.
    );
    let mut edits = Vec::new();
    let mut parses = Vec::new();
    let mut outlines = Vec::new();
    let mut views = Vec::new();
    for n in 0..samples {
        let position = buffer.rope().len_chars() * (n % 3 + 1) / 4;
        let started = Instant::now();
        let edit = buffer.replace(position..position, "a");
        edits.push(started.elapsed().as_secs_f64() * 1000.);
        tree.edit(&edit);
        let started = Instant::now();
        tree = parse(&mut parser, &buffer.snapshot(), Some(&tree));
        parses.push(started.elapsed().as_secs_f64() * 1000.);
        let started = Instant::now();
        black_box(collect_outline(&tree, &buffer.snapshot()));
        outlines.push(started.elapsed().as_secs_f64() * 1000.);
        let started = Instant::now();
        let row = buffer.rope().char_to_line(position);
        for row in row..(row + 40).min(buffer.rope().len_lines()) {
            black_box(line_window(&buffer.snapshot(), row, 0));
        }
        views.push(started.elapsed().as_secs_f64() * 1000.);
        println!(
            "sample={} rope_edit_ms={:.3} incremental_parse_ms={:.3} outline_ms={:.3}",
            n + 1,
            edits[n],
            parses[n],
            outlines[n]
        );
    }
    for (name, mut samples) in [
        ("rope_edit", edits),
        ("incremental_parse", parses),
        ("outline", outlines),
        ("viewport_text_40_rows", views),
    ] {
        let p50 = percentile(&mut samples, 0.5);
        let p95 = percentile(&mut samples, 0.95);
        println!("{name}_ms p50={p50:.3} p95={p95:.3}");
    }
    let saved = tempfile::NamedTempFile::new().unwrap();
    let started = Instant::now();
    text::save(&buffer.snapshot(), saved.path()).unwrap();
    println!("save_ms={:.3}", started.elapsed().as_secs_f64() * 1000.);
    assert_eq!(Buffer::open(saved.path()).unwrap().rope(), buffer.rope());
}
