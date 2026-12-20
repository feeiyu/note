---
name: release-pre
description: Update Note to the next patch version, create a va.b.c-pre tag, and push the version commit and tag to GitHub. Use only when explicitly asked to run /release-pre or publish the next Note prerelease; creating or editing this skill does not authorize a release.
disable-model-invocation: true
---

# Publish the next Note prerelease

## Scope and authorization

- Explicit invocation authorizes the version commit, prerelease tag, and push described here. Creating or editing this skill does not authorize executing it.
- Work only in the thread's attached Note worktree. Do not edit the original checkout or publish unrelated changes.
- This pushes a release tag and triggers `.github/workflows/release.yml`, which builds packages and publishes a GitHub prerelease. State that effect before pushing.
- Do not force-push, replace/delete a published tag, rewrite history, or bypass branch protection.

## Inspect the release base

1. Read project instructions, `README.md`, `docs/releases.md`, `crates/note/Cargo.toml`, and `scripts/package_release.py`. Inspect Git status, pending commits, and unfinished Git operations.
2. Require a clean worktree and index. If there are unrelated edits, unresolved conflicts, or an unfinished Git operation, stop and ask the user; do not stash or include them automatically.
3. Inspect remotes and verify the GitHub destination (currently `origin`, `feeiyu/note`). Never publish through a `local` backlink. Query the verified remote's default branch unless the user specified a target.
4. Fetch the target and tags without force, and query `git ls-remote --tags <remote>` for the current published tags. Stop on fetch errors or tag conflicts.
5. Require the current branch to be the target and HEAD to equal the fetched remote target. Use fully qualified refs such as `refs/remotes/origin/main` to avoid ambiguity with local branch names. If the branch differs, the checkout is behind/diverged, or there are unpushed commits, stop and ask how to handle them; do not silently publish them.
6. Record the original HEAD, remote target SHA, remote URL, target branch, and current Note version.

## Choose the next version

- Use only published remote tags whose names exactly match `vA.B.C` or `vA.B.C-pre`, with nonnegative decimal integers and no leading zeros except `0`. Ignore peeled `^{}` entries and unrelated tag names.
- "Latest" means the largest numeric `(A, B, C)` tuple, not creation time or lexicographic ordering. Stable and prerelease tags with the same tuple share one version.
- Keep `A` and `B` from that latest tuple and set `C` to its value plus one. Do not infer a new major/minor version from the manifest or date.
- Set the Note package version to `A.B.C`, without `v` or `-pre`; set the new tag to `vA.B.C-pre`.
- If no matching remote tag exists, ask for a starting version. If the calculated version is not greater than the current Note version, stop and ask rather than downgrading or guessing another number.
- Check that the new tag does not already exist locally or remotely. Stop on a collision; never move or overwrite it.
- State the latest published version, proposed package version/tag, remote, and target before editing.

Example: latest tag `v0.0.7-pre` or `v0.0.7` produces package version `0.0.8` and tag `v0.0.8-pre`.

## Prepare the release notes

1. For the comparison base, find the highest numeric `vA.B.C-pre` **published as a GitHub prerelease** on the verified repository. Exclude drafts and failed tag builds. This base can differ from the tag used to calculate the version. If there is no previous Preview, use the latest published Stable or the entire history for a first release. Stop if the base cannot be verified.
2. Review `git log --format='%H %s' <base>..HEAD`, `git diff <base>..HEAD` and relevant tests/docs. Summarize the net user-visible changes in English and Simplified Chinese in `docs/releases/<tag>.md`, following `docs/releases.md` and the example `docs/releases/v0.3.3-pre.md`. Start with the collapsed `简体中文` block, then the visible English notes. Use one concrete Markdown bullet per change, in the same category and order in both languages. Mention relevant commands or shortcuts, symptoms fixed, and what improved. Group related commits; omit reverted changes, internal churn and unsupported claims. Use `- None.` / `- 无。` for an empty category. If there are no reportable changes, stop and ask.
3. End every change with a Markdown link to the commit that implements it: `[<first 7 hex digits>](https://github.com/feeiyu/note/commit/<full SHA>)`. Separate multiple links with spaces. Verify each SHA against the comparison range and the actual diff; never substitute the version bump, a PR, or a generic compare link.
4. Copy the same commit links into both versions of each entry. Check the translation against the English and use Note's localized UI names. If the file already exists, review it against the same range and preserve accurate hand-written notes. Show the release notes before pushing; they appear on GitHub and in Note's update tooltip.

## Update and validate

1. Besides the notes, change only `[package].version` in `crates/note/Cargo.toml` and the corresponding `[[package]]` entry named `note` in `Cargo.lock`. Keep all other crate/dependency versions unchanged; do not run a broad dependency update.
2. Run every check below and inspect its exit status, substituting the calculated tag for `<tag>`:

   ```sh
   python3 scripts/package_release.py validate --tag <tag>
   python3 scripts/package_release.py channel --tag <tag>
   python3 scripts/package_release.py notes --tag <tag>
   python3 -m unittest discover -s scripts -p test_package_release.py
   cargo fmt --all -- --check
   cargo test --locked --workspace
   cargo clippy --locked --workspace --all-targets -- -D warnings
   cargo build --locked -p note
   git diff --check
   ```

3. Verify that validation reports the calculated version, the channel is `preview`, and only the two intended version fields and this tag's notes changed. Stop on failures or missing prerequisites; ask before reducing validation.
4. Stage only `crates/note/Cargo.toml`, `Cargo.lock` and `docs/releases/<tag>.md`, inspect the staged diff, and commit using `GIT_EDITOR=true git commit -m "Bump Note to A.B.C for prerelease"` with the calculated version. Record the commit SHA and verify the worktree is clean.

## Tag and push

1. Recheck the remote target SHA and published tags immediately before publishing. If the target or the latest release version changed during validation, stop and report the race; do not automatically rewrite the version commit or reuse stale calculations.
2. Verify the version commit's parent is the recorded remote target and its tree contains the validated versions.
3. Create an annotated tag on that exact commit:

   ```sh
   GIT_EDITOR=true git tag -a <tag> <commit-sha> -m "Note <tag>"
   ```

4. Push the version commit and this one tag atomically:

   ```sh
   git push --atomic <remote> HEAD:refs/heads/<target> refs/tags/<tag>:refs/tags/<tag>
   ```

   Do not use `--tags`, `--follow-tags`, or force flags. If atomic push is unsupported or rejected, stop and report the retained local commit/tag; do not fall back to separate pushes without permission.

5. Verify with `git ls-remote` that the remote branch points to the version commit and that the remote annotated tag peels to the same commit (`refs/tags/<tag>^{}`). If the branch advanced concurrently, fetch and prove the version commit is an ancestor. If a push response was interrupted, inspect remote refs before any retry.
6. A successful push is not proof that release packaging or GitHub prerelease publication succeeded. Inspect the tag's workflow if tools are available; otherwise report CI and release publication as unqueried. Never delete or move the tag to retry CI.

## Report

Summarize in a Markdown table: previous tag/version, new package version, new tag, commit SHA, remote/target, validation results, branch/tag verification, and release workflow status. Distinguish a verified push from a completed GitHub prerelease. On failure, report the stopping point and any retained local commit/tag without claiming publication succeeded.
