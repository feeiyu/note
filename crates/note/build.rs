use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=NOTE_GIT_COMMIT");
    let git = |args: &[&str]| {
        let output = Command::new("git").args(args).output().ok()?;
        output.status.success().then_some(())?;
        Some(String::from_utf8(output.stdout).ok()?.trim().to_owned())
    };
    // Track the worktree's HEAD and its branch ref (including packed refs).
    // Git resolves these paths correctly for both clones and linked worktrees.
    let branch = git(&["symbolic-ref", "-q", "HEAD"]);
    for name in ["HEAD", "packed-refs"].into_iter().chain(branch.as_deref()) {
        if let Some(path) = git(&["rev-parse", "--path-format=absolute", "--git-path", name]) {
            let path = std::path::Path::new(&path);
            if path.exists() {
                println!("cargo:rerun-if-changed={}", path.display());
            } else if branch.as_deref() == Some(name)
                && let Some(parent) = path.ancestors().skip(1).find(|parent| parent.is_dir())
            {
                // A packed branch can become loose on the next commit.
                println!("cargo:rerun-if-changed={}", parent.display());
            }
        }
    }
    if let Some(commit) = std::env::var("NOTE_GIT_COMMIT")
        .ok()
        .or_else(|| git(&["rev-parse", "--verify", "HEAD"]))
        .filter(|value| {
            matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
        })
    {
        println!("cargo:rustc-env=NOTE_BUILD_COMMIT={commit}");
    }

    println!("cargo:rerun-if-changed=note.rc");
    println!("cargo:rerun-if-changed=../ui/assets/app/note.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("note.rc", embed_resource::NONE)
            .manifest_required()
            .expect("compile Note Windows icon resource");
    }
}
