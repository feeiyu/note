---
name: land
description: Validate note changes, merge locally into the target branch, and push to GitHub. Use only for explicit /land, Land Changes, or landing requests. Do not create a PR.
metadata:
  delta-action: land
---

# Land Note changes

## Prepare
- Creating or editing this skill, or approving a review, does not authorize landing.
- Read project instructions and README.md; inspect status, diffs, and pending commits, including inherited changes.
- State the scope, remote, and target. Ask about ambiguity or unrelated changes.
- Verify the GitHub remote (currently origin, feeiyu/note); never publish through the local backlink.
- Use the requested target, otherwise query the verified remote's default branch (currently main).
- For `/land --target vA.B.x`, require that exact existing remote version branch. Inspect the entire outgoing range against it before merging: only intended fixes and their tests belong there. Never merge main or bring in unrelated development commits. If a fix is based on main, stop and ask to transplant just the fix onto the release branch instead.
- If already on a version branch and no target was specified, confirm the target before landing. Do not merge a version branch back into main. Report any fix that still needs a separate `git cherry-pick -x` on main or another series; do not push to a second branch without explicit authorization.
- Fetch and record the remote target SHA and source HEAD. Stop for unfinished Git operations or unresolved review concerns.
- Record the current branch and choose the landing path before making commits. Do not create a temporary source/landing branch merely to switch back and merge it.
- Operate only in this thread's attached worktree, not the original checkout without separate authorization.

## Validate and commit
For code changes, run each check and inspect its exit status:
```sh
cargo fmt --all -- --check
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo build --locked -p note
git diff --check
```
- For UI changes, select relevant GUI checks from `docs/testing.md`; disclose missing graphical validation.
- For documentation/skill-only changes, check content, references, frontmatter, and whitespace; report omitted Rust checks.
- Stop on failures or missing prerequisites; obtain explicit approval before reducing required validation.
- Stage only scoped changes, inspect the staged diff, and use clear English commit messages; reuse existing commits when appropriate.
- Prefix editor-opening Git commands with GIT_EDITOR=true. Record the source SHA; preserve uncommitted work.

## Merge and push
- If already on the target branch and its pre-change HEAD equals the fetched remote target, validate and commit in place, then push directly. Do not create a branch, switch branches, or perform a redundant merge. Record the source and landed SHA as the same commit.
- If already on the target but its history differs from the fetched remote target, inspect the difference first. Ask about unexpected local commits or divergence; do not create a temporary branch to bypass this check.
- Only when the source is on a different branch should you switch to the local target, creating it from the fetched remote target if needed, fast-forward it to the remote target, and merge the recorded source SHA. Prefer --ff-only; use --no-edit when a merge commit is necessary.
- Stop on conflicts. Never discard work, rewrite shared history, force-push, or bypass branch protection.
- Inspect outgoing commits/diffs and verify source ancestry. Rerun checks if merging changed the validated tree.
- After any branch switch or merge, verify both the committed tree and actual worktree contents before pushing. If unexpected edits or file/path remapping appears, stop and report it; do not repeatedly stash, restore, or switch branches in an attempt to repair an unexplained synchronization problem.
- Push explicitly: git push <remote> HEAD:refs/heads/<target>.
- On concurrent updates, fetch, inspect, safely integrate, and revalidate before retrying; otherwise stop and report.
- Verify the remote target equals the landed SHA, or fetch and prove it contains that SHA if concurrently advanced.

## Report
- Load report-landed during landing and follow its result-card protocol; do not invent a substitute if unavailable.
- Summarize scope, remote, target, source/landed SHAs, checks, omissions, merge, remote verification, and CI in a Markdown table.
- Distinguish local checks from remote CI; report CI as unqueried unless checked.
- Claim completion only after the applicable in-place commit or local merge and remote verification succeed; otherwise report the stopping point and retained state.
