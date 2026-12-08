fn main() {
    println!(
        "cargo:rustc-env=NOTE_TARGET={}",
        std::env::var("TARGET").unwrap()
    );
}
