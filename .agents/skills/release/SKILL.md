---
name: release
description: Publish Note with /release <tag> [--mac] [--native]. Use only on explicit invocation. vA.B.C publishes Stable and vA.B.C-pre publishes Preview; --mac adds both macOS architectures. Cross-compile by default; --native builds on each target OS.
disable-model-invocation: true
---

# Publish Note: `/release <tag> [--mac] [--native]`

## Scope and authorization

- Only an explicit `/release <tag> [--mac] [--native]` authorizes the version commit, annotated tag and push described here. Creating or editing this skill does not authorize a release.
- Require exactly one literal tag `vA.B.C` (Stable) or `vA.B.C-pre` (Preview), with decimal components and no leading zeroes except `0`. Reject missing tags, unknown arguments and duplicate flags before making changes. Never guess, increment or normalize the requested tag.
- Always build Linux and Windows. Set `<mac>` to `true` only with `--mac` (both Apple Silicon and Intel), otherwise `false` for either channel.
- Set `<mode>` to `cross` by default or `native` with `--native`. Accept either flag order. Linux always builds natively. `--native` changes how Windows and any requested Macs build, never which packages ship.
- Work only in the thread's attached Note worktree. Do not edit the original checkout or publish unrelated changes.
- State the tag, channel, selected platforms and automatic GitHub publication by `.github/workflows/release.yml` before pushing.
- Do not force-push, replace/delete a published tag, rewrite history, or bypass branch protection.

## Inspect the release base

1. Read project instructions, `README.md`, `docs/releases.md`, `crates/note/Cargo.toml`, and `scripts/package_release.py`. Inspect Git status, pending commits, and unfinished Git operations.
2. Require a clean worktree and index. If there are unrelated edits, unresolved conflicts, or an unfinished Git operation, stop and ask the user; do not stash or include them automatically.
3. Inspect remotes and verify the GitHub destination (currently `origin`, `feeiyu/note`). Never publish through a `local` backlink. Query the verified remote's default branch unless the user specified a target.
4. Fetch the target and tags without force, and query `git ls-remote --tags <remote>` for the current remote tags. Stop on fetch errors or tag conflicts.
5. Require the current branch to be the target and HEAD to equal the fetched remote target. Use fully qualified refs such as `refs/remotes/origin/main` to avoid ambiguity with local branch names. If the branch differs, the checkout is behind/diverged, or there are unpushed commits, stop and ask how to handle them; do not silently publish them.
6. For `cross` only, verify the GitHub repository variable `NOTE_XWIN_AUTHORIZED=true` before editing. If missing or unverifiable, stop and ask about Microsoft SDK authorization or an explicit `--native` invocation. Never grant consent, change CI settings or switch modes automatically. Both Macs use the open SDK on GitHub-hosted Ubuntu; no self-hosted runner or Apple SDK provisioning is required (see `docs/releases.md#cross-builds`).
7. Record the original HEAD, remote target SHA, remote URL, target branch, and current Note version.

## Verify the requested version

1. Check for a local `refs/tags/<tag>` collision. Run `python3 scripts/package_release.py check-version --tag <tag> --remote <remote>` before editing. Stop on any collision, downgrade or error. Do not substitute a different tag.
2. Use the printed `A.B.C` for Cargo. The tag must sort above all matching remote tags numerically, with Preview before Stable for the same number. For example, `v0.3.6` may follow `v0.3.6-pre`, never the reverse. Major and minor jumps are allowed.
3. State the previous tag, requested tag, package version, channel, platforms, build mode, remote and target before editing.

## Prepare the release notes

1. Find the highest numeric **published GitHub Release in the requested channel** on the verified repository. Match both tag suffix and prerelease flag. Exclude drafts and failed builds. Stable compares against the previous Stable, never a Preview. For the first Preview use the latest published Stable if available. With no applicable base, review the full history; stop if the release history cannot be verified.
2. Review `git log --format='%H %s' <base>..HEAD`, `git diff <base>..HEAD` and relevant tests/docs. Summarize the net user-visible changes in English and Simplified Chinese in `docs/releases/<tag>.md`, following `docs/releases.md` and the example `docs/releases/v0.3.3-pre.md`. Start with the collapsed `简体中文` block, then the visible English notes. Use one concrete Markdown bullet per change, in the same category and order in both languages. Mention relevant commands or shortcuts, symptoms fixed, and what improved. Group related commits; omit reverted changes, internal churn and unsupported claims. Use `- None.` / `- 无。` for an empty category. If there are no reportable changes, stop and ask.
3. End every change with a Markdown link to the commit that implements it: `[<first 7 hex digits>](https://github.com/feeiyu/note/commit/<full SHA>)`. Separate multiple links with spaces. Verify each SHA against the comparison range and the actual diff; never substitute the version bump, a PR, or a generic compare link.
4. Copy the same commit links into both versions of each entry. Check the translation against the English and use Note's localized UI names. If the file already exists, review it against the same range and preserve accurate hand-written notes. Show the release notes before pushing; they appear on GitHub and in Note's update tooltip.

## Update and validate

1. Besides the notes, change only `[package].version` in `crates/note/Cargo.toml` and the corresponding `[[package]]` entry named `note` in `Cargo.lock`. Leave both untouched if already correct (e.g. Preview to Stable). Keep all other crate/dependency versions unchanged; do not run a broad dependency update.
2. Run every check below and inspect its exit status, substituting the requested tag for `<tag>`:

   ```sh
   python3 scripts/package_release.py validate --tag <tag>
   python3 scripts/package_release.py channel --tag <tag>
   python3 scripts/package_release.py notes --tag <tag>
   python3 -m unittest discover -s scripts -p test_package_release.py
   python3 -m unittest discover -s scripts -p test_install_linux.py
   cargo fmt --all -- --check
   cargo test --locked --workspace
   cargo clippy --locked --workspace --all-targets -- -D warnings
   cargo build --locked -p note
   git diff --check
   ```

3. Verify the requested version, channel (`stable` or `preview`) and scope of changes. Stop on failures or missing prerequisites; ask before reducing validation.
4. Stage only the changed files from step 1 and `docs/releases/<tag>.md`, inspect the staged diff, and commit using `GIT_EDITOR=true git commit -m "Prepare Note <tag> for release"`. Record the commit SHA and verify the worktree is clean.

## Tag and push

1. Recheck the remote target SHA and remote tags, and rerun `check-version` immediately before publishing. If the target or the latest release tag changed during validation, stop and report the race; do not rewrite the version commit or reuse stale notes.
2. Verify the version commit's parent is the recorded remote target and its tree contains the validated versions.
3. Create an annotated tag on that exact commit:

   ```sh
   GIT_EDITOR=true git tag -a <tag> <commit-sha> -m "Note <tag>" -m "Build-macOS: <mac>" -m "Build-Mode: <mode>"
   python3 scripts/package_release.py plan --tag <tag>
   python3 scripts/package_release.py notes --tag <tag>
   ```

   Verify the channel, platforms and mode: two targets and three packages by default, four targets and five packages with `--mac`. Linux must be in `native`. Windows and the requested Macs must be in `cross` unless `--native` puts them all in `native` and leaves `cross` empty. Check that `package` lists each selected target exactly once on its own OS. Stop before pushing on any mismatch.

   Show the final `notes` output before pushing. Only `--mac` releases append bilingual first-launch instructions. Verify that both commands target `/Applications/Note.app` for Stable or `/Applications/Note Preview.app` for Preview. Do not copy generated instructions into `docs/releases/<tag>.md`.

4. Push the version commit and this one tag atomically:

   ```sh
   git push --atomic <remote> HEAD:refs/heads/<target> refs/tags/<tag>:refs/tags/<tag>
   ```

   Do not use `--tags`, `--follow-tags`, or force flags. If atomic push is unsupported or rejected, stop and report the retained local commit/tag; do not fall back to separate pushes without permission.

5. Verify with `git ls-remote` that the remote branch points to the version commit and that the remote annotated tag peels to the same commit (`refs/tags/<tag>^{}`). If the branch advanced concurrently, fetch and prove the version commit is an ancestor. If a push response was interrupted, inspect remote refs before any retry.
6. A successful push is not proof of publication. Inspect the tag's workflow and GitHub Release if available. Verify it is public, the prerelease flag matches the channel, and all planned packages and `SHA256SUMS` are present. Otherwise report pending or unverified status. Never delete or move the tag to retry CI.

## Report

Summarize in a Markdown table: comparison base, package version, tag, channel, platforms, build mode, commit SHA, remote/target, validation results, branch/tag verification, workflow status and Release URL. On failure, report the stopping point and any retained local commit/tag without claiming publication succeeded.
