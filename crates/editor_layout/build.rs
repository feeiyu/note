fn main() {
    // Reuse the pinned GPUI test fonts without copying binaries into Note.
    println!("cargo:rerun-if-changed=build.rs");
    println!(
        "cargo:rustc-env=GPUI_ROOT={}",
        std::env::var("DEP_GPUI_ROOT").unwrap()
    );
}
