//! Serial benchmark entry point. See docs/benchmarks.md.
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs, io,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

enum Driver {
    Test(
        &'static str,
        &'static str,
        &'static [(&'static str, &'static str)],
    ),
    Comments(&'static str, &'static str, &'static str),
    Board,
    HiddenSelection,
    LargeFile,
    LongLine,
    Stages,
    Headless,
    Native(&'static str),
}
use Driver::*;

// Keep private-state benchmarks in their owning crates. Each entry runs in a
// fresh process, especially important for RSS and GPUI's global state.
fn cases() -> Vec<(&'static str, Driver)> {
    vec![
        ("drawing/whiteboard", Board),
        ("drawing/selection-hidden", HiddenSelection),
        ("drawing/bucket", Test("bucket", "time_sparse_bucket", &[])),
        (
            "drawing/eraser",
            Test("drawing_ui", "tests::pointer::time_sparse_eraser", &[]),
        ),
        (
            "drawing/lasso",
            Test(
                "drawing_ui",
                "lasso_visual::tests::debug_repeated_circle_paths",
                &[],
            ),
        ),
        ("comments/open", Comments("open", "64", "outside")),
        ("comments/closed", Comments("closed", "64", "outside")),
        ("comments/inside", Comments("open", "64", "inside")),
        ("comments/closed-inside", Comments("closed", "64", "inside")),
        ("comments/empty", Comments("open", "0", "outside")),
        ("comments/inside-16", Comments("open", "16", "inside")),
        (
            "vim/matches",
            Test("editor", "performance::tests::multicursor_10k_lines", &[]),
        ),
        (
            "vim/paragraph",
            Test(
                "editor",
                "performance::vim_bench::vim_multicursor_paragraph",
                &[],
            ),
        ),
        (
            "vim/typing",
            Test(
                "editor",
                "performance::vim_bench::vim_multicursor_typing",
                &[],
            ),
        ),
        (
            "vim/typing-append",
            Test(
                "editor",
                "performance::vim_bench::vim_multicursor_typing",
                &[("NOTE_EDGE", "append")],
            ),
        ),
        (
            "vim/edges",
            Test(
                "editor",
                "performance::vim_bench::vim_multicursor_line_edges",
                &[],
            ),
        ),
        (
            "vim/append",
            Test(
                "editor",
                "performance::vim_bench::vim_multicursor_append_edits",
                &[],
            ),
        ),
        (
            "vim/delete",
            Test("editor", "performance::vim_bench::vim_line_deletion", &[]),
        ),
        #[cfg(target_os = "linux")]
        (
            "memory/text",
            Test(
                "editor",
                "performance::vim_bench::vim_multicursor_memory",
                &[],
            ),
        ),
        #[cfg(target_os = "linux")]
        (
            "memory/code",
            Test(
                "editor",
                "performance::vim_bench::vim_multicursor_memory",
                &[("NOTE_MEMORY_CODE", "1")],
            ),
        ),
        #[cfg(target_os = "linux")]
        (
            "memory/close",
            Test(
                "workspace",
                "workspace::file_open_tests::closing_multicursor_document_releases_editor",
                &[("NOTE_CLOSE_MEMORY", "1")],
            ),
        ),
        (
            "language/viewports",
            Test(
                "language",
                "structure::tests::benchmark_cached_viewports",
                &[],
            ),
        ),
        ("language/stages", Stages),
        ("language/file", LargeFile),
        ("language/long-line", LongLine),
        ("editor/headless", Headless),
        ("native/mixed", Native("mixed")),
        ("native/wide", Native("wide")),
        ("native/unique", Native("unique")),
    ]
}

type Binaries = BTreeMap<String, PathBuf>;

fn build(selected: &[(&str, Driver)]) -> io::Result<Binaries> {
    let mut cargo = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cargo
        .args([
            "build",
            "--release",
            "--locked",
            "--message-format=json-render-diagnostics",
        ])
        .env("CARGO_PROFILE_RELEASE_LTO", "off")
        .env("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "16")
        .env("CARGO_PROFILE_RELEASE_STRIP", "none")
        .stderr(Stdio::inherit());
    let mut packages = BTreeSet::new();
    let mut benches = BTreeSet::new();
    for (_, driver) in selected {
        packages.insert(match driver {
            Board | HiddenSelection => {
                benches.insert("whiteboard");
                "workspace"
            }
            Comments(..) => {
                benches.insert("comment_frames");
                "workspace"
            }
            Test("bucket", ..) => "drawing",
            Test(package, ..) => *package,
            LargeFile | LongLine | Stages => "language",
            Native(_) | Headless => "editor",
        });
    }
    if packages.contains("workspace") {
        cargo.args(["--features", "workspace/benchmarks"]);
    } else if packages.contains("editor") {
        cargo.args(["--features", "editor/benchmarks"]);
    }
    for package in packages {
        cargo.args(["-p", package]);
    }
    for bench in benches {
        cargo.args(["--bench", bench]);
    }
    if selected
        .iter()
        .any(|(_, d)| matches!(d, Test(..) | Stages | Headless))
    {
        cargo.arg("--tests");
    }
    if selected
        .iter()
        .any(|(_, d)| matches!(d, LargeFile | LongLine | Native(_)))
    {
        cargo.arg("--examples");
    }
    // Use Cargo's paths: hashes and even the layout of target/ vary by toolchain.
    let output = cargo.output()?;
    if !output.status.success() {
        return Err(io::Error::other("benchmark build failed"));
    }
    let mut binaries = Binaries::new();
    for line in output
        .stdout
        .split(|&b| b == b'\n')
        .filter(|l| !l.is_empty())
    {
        let msg: Value = serde_json::from_slice(line)?;
        if let (Some(name), Some(path)) =
            (msg["target"]["name"].as_str(), msg["executable"].as_str())
        {
            binaries.insert(name.into(), path.into());
        }
    }
    Ok(binaries)
}

fn run(driver: &Driver, binaries: &Binaries, base: &Path) -> io::Result<&'static str> {
    let report = base.with_extension("json");
    let log = base.with_extension("log");
    let file = fs::File::create_new(&log)?;
    let capture = |cmd: &mut Command| -> io::Result<_> {
        cmd.stdout(file.try_clone()?)
            .stderr(file.try_clone()?)
            .status()
    };
    let binary = |name: &str| {
        binaries
            .get(name)
            .map(Command::new)
            .ok_or_else(|| io::Error::other(format!("Cargo did not build {name}")))
    };
    let test = |name: &str, filter: &str| -> io::Result<Command> {
        let mut cmd = binary(name)?;
        cmd.args([
            filter,
            "--exact",
            "--include-ignored",
            "--nocapture",
            "--test-threads=1",
        ]);
        Ok(cmd)
    };
    let fixture = |kind: &str| -> io::Result<PathBuf> {
        let path = base.with_file_name(format!("{kind}.md"));
        if !path.exists() {
            let mut generate = Command::new("python3");
            generate
                .arg("scripts/editor_benchmark_fixture.py")
                .arg(&path)
                .args(["--mib", "100"]);
            if kind != "mixed" {
                generate.args(["--columns", "64"]);
            }
            if kind == "unique" {
                generate.arg("--unique-cells");
            }
            if !capture(&mut generate)?.success() {
                return Err(io::Error::other("could not generate fixture"));
            }
        }
        Ok(path)
    };
    let mut cmd = match driver {
        Test(target, filter, vars) => {
            let mut cmd = test(target, filter)?;
            for key in [
                "NOTE_VIM_CASE",
                "NOTE_APPEND_CASE",
                "NOTE_EDGE",
                "NOTE_MEMORY_CODE",
                "NOTE_MEMORY_ROUNDS",
            ] {
                cmd.env_remove(key);
            }
            cmd.envs(vars.iter().copied());
            cmd
        }
        Stages => {
            let mut cmd = test("language", "structure::tests::benchmark_document_stages")?;
            cmd.env("NOTE_BENCH_FIXTURE", fixture("mixed")?);
            cmd
        }
        Headless => {
            let mut cmd = test("editor", "performance::tests::mixed_large_document")?;
            cmd.env("NOTE_BENCH_FIXTURE", fixture("mixed")?)
                .env("NOTE_BENCH_REPORT", &report);
            cmd
        }
        Native(kind) => {
            let mut cmd = binary("performance")?;
            cmd.arg(fixture(kind)?).arg(&report);
            cmd
        }
        LargeFile | LongLine => {
            let mut cmd = binary("large_file")?;
            cmd.args(["100", "--samples=3"]);
            if matches!(driver, LongLine) {
                cmd.arg("--long-line");
            }
            cmd
        }
        Comments(panel, threads, target) => {
            let mut cmd = binary("comment_frames")?;
            cmd.arg(&report)
                .args([*panel, *threads, "80", *target])
                .env_remove("NOTE_BENCH_WAIT");
            cmd
        }
        Board | HiddenSelection => {
            let mut cmd = binary("whiteboard")?;
            cmd.arg(&report);
            if matches!(driver, HiddenSelection) {
                cmd.arg("selection-hidden");
            }
            cmd
        }
    };
    let success = if matches!(driver, Native(_)) {
        // The driver's 900s timeout runs on the UI thread. A blocked display
        // server can stop that thread from ticking, so also bound the process.
        let mut child = cmd
            .stdout(file.try_clone()?)
            .stderr(file.try_clone()?)
            .spawn()?;
        let started = Instant::now();
        loop {
            if let Some(status) = child.try_wait()? {
                break status.success();
            }
            if started.elapsed() > Duration::from_secs(930) {
                let _ = child.kill();
                child.wait()?;
                writeln!(&file, "native window timeout after 930s")?;
                break false;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    } else {
        cmd.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY");
        capture(&mut cmd)?.success()
    };
    if !success
        || (matches!(driver, Test(..) | Headless | Stages)
            && !fs::read_to_string(log)?.contains("test result: ok. 1 passed;"))
    {
        return Ok("failed");
    }
    let script = match driver {
        Board | HiddenSelection => "scripts/whiteboard_report.py",
        Comments(..) => "scripts/comment_frame_report.py",
        Native(_) | Headless => "scripts/editor_benchmark_report.py",
        _ => return Ok("ok"),
    };
    let mut summarize = Command::new("python3");
    summarize.arg(script).arg(report);
    if !matches!(driver, Comments(..)) {
        summarize.arg("--check");
    }
    Ok(match capture(&mut summarize)?.code() {
        Some(0) => "ok",
        Some(3) => "over_budget",
        _ => "failed",
    })
}

fn main() -> io::Result<ExitCode> {
    // A harness-free bench can also be launched by `cargo test --all-targets`.
    // That must never start large-file workloads or open native windows.
    if !env::args_os().any(|arg| arg == "--bench") {
        return Ok(ExitCode::SUCCESS);
    }
    env::set_current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))?;
    let mut args = env::args().skip(1).filter(|arg| arg != "--bench");
    let mut filters = Vec::new();
    let (mut list, mut check, mut out) = (false, false, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--list" => list = true,
            "--check" => check = true,
            "--out" => {
                out = Some(PathBuf::from(
                    args.next()
                        .filter(|dir| !dir.starts_with('-'))
                        .ok_or_else(|| io::Error::other("--out requires a new directory"))?,
                ))
            }
            "--help" | "-h" => {
                println!(
                    "cargo bench --locked -p benchmarks -- [--list] [--check] [--out DIR] [GROUP | GROUP/CASE]..."
                );
                return Ok(ExitCode::SUCCESS);
            }
            _ => filters.push(arg),
        }
    }
    let mut selected = cases();
    let matches =
        |name: &str, filter: &str| name == filter || name.split('/').next() == Some(filter);
    for filter in &filters {
        if !selected.iter().any(|(name, _)| matches(name, filter)) {
            return Err(io::Error::other(format!(
                "unknown benchmark: {filter}; use --list"
            )));
        }
    }
    selected.retain(|(name, _)| filters.is_empty() || filters.iter().any(|f| matches(name, f)));
    if list {
        for (name, _) in selected {
            println!("{name}");
        }
        return Ok(ExitCode::SUCCESS);
    }
    let dir = out.unwrap_or_else(|| {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        PathBuf::from(format!("target/performance/run-{time}"))
    });
    let dir = env::current_dir()?.join(dir);
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(&dir)?;
    println!("Reports: {}", dir.display());
    let binaries = build(&selected)?;
    let mut results = BTreeMap::new();
    let mut failed = false;
    for (name, driver) in selected {
        let base = dir.join(name.replace('/', "-"));
        println!("Running {name}");
        let status = run(&driver, &binaries, &base).unwrap_or_else(|err| {
            eprintln!("{name}: {err}");
            "failed"
        });
        println!("{status}: {}", base.with_extension("log").display());
        failed |= status == "failed" || (check && status == "over_budget");
        results.insert(name, status);
        fs::write(
            dir.join("summary.json"),
            serde_json::to_vec_pretty(&results)?,
        )?;
    }
    Ok(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}
