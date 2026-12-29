//! Use the same pinned checkout as GPUI's Metal build. Never patch Cargo's
//! checkout in place: it is shared by other applications and build targets.
use std::{env, fs, path::Path};

fn copy_sources(src: &Path, out: &Path) -> std::io::Result<()> {
    fs::create_dir_all(out)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let dest = out.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_sources(&entry.path(), &dest)?;
        } else {
            fs::copy(entry.path(), dest)?;
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = env::var_os("DEP_GPUI_ROOT").expect("gpui must export its source directory");
    let crates = Path::new(&root).parent().unwrap();
    let out = env::var_os("OUT_DIR").unwrap();
    let out = Path::new(&out);
    let backend = env!("CARGO_PKG_NAME");
    let src = crates.join(backend).join("src");
    println!("cargo:rerun-if-changed={}", src.display());
    copy_sources(&src, out)?;
    let patches: &[&str] = match backend {
        "gpui_renderer_wgpu" => &["cosmic_text_system.rs"],
        "gpui_platform_macos" => {
            // Import just Core Text, leaving Metal and the upstream shader build intact.
            let apple = crates.join("gpui_platform_apple/src");
            for file in ["open_type.rs", "text_system.rs"] {
                let path = apple.join(file);
                println!("cargo:rerun-if-changed={}", path.display());
                fs::copy(path, out.join(file))?;
            }
            &["gpui_platform_macos.rs", "platform.rs", "text_system.rs"]
        }
        _ => unreachable!(),
    };
    for file in patches {
        let path = out.join(file);
        println!("cargo:rerun-if-changed={file}.patch");
        let diff = fs::read_to_string(format!("{file}.patch"))?;
        let patch = diffy::Patch::from_str(&diff)?;
        let patched = diffy::apply(&fs::read_to_string(&path)?, &patch)
            .unwrap_or_else(|err| panic!("rebase {file}.patch against the pinned GPUI: {err}"));
        fs::write(path, patched)?;
    }
    Ok(())
}
