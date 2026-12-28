---
name: release-branch
description: Cut a Note version branch from main and advance main to the next minor version. Use only for an explicit /release-branch vA.B.x. Does not publish a release.
disable-model-invocation: true
---

# Cut a Note release branch

Only `/release-branch vA.B.x` authorizes creating that branch and pushing the
corresponding version bump on `main`. Require exactly one literal series with
decimal components, no leading zeroes and a literal lowercase `x`. Never tag,
publish, overwrite an existing branch or include other work.

1. Read `docs/releases.md` and inspect Git status, pending commits and remotes
   in the attached Note worktree. Require clean `main`, no unfinished operations,
   and the verified GitHub remote (`origin`, `feeiyu/note`, never `local`).
   Fetch main and tags without force. Stop on conflicts, divergence or missing
   prerequisites. Record the original main SHA as `<base>`.
2. Run `python3 scripts/package_release.py check-branch --branch <series> --remote <remote>`.
   This checks the current version, local and remote branch absence and exact
   remote main tip. Record its output as `<next>`. If the series already has
   releases (initial migration), review changes since the latest tag with the
   user if they include anything beyond release tooling or intended fixes.
   Do not silently bring new features into a maintenance branch.
3. State the base, new branch, retained release version and next main version.
   On main change only `[package].version` in `crates/note/Cargo.toml` and the
   `note` package version in `Cargo.lock` to `<next>`. Do not update dependencies.
   Run `cargo metadata --locked --format-version 1 > /dev/null`,
   `python3 -m unittest discover -s scripts -p test_package_release.py` and
   `git diff --check`. Stop on failure. Inspect and stage only those two changes.
4. Commit with `GIT_EDITOR=true git commit -m "Start Note <next> development"`.
   Verify a clean tree, HEAD's sole parent is `<base>`, remote main is still
   `<base>` and the requested branch is still absent locally and remotely.
   Stop on any race. Push both refs together, using the **pre-bump** SHA:

   ```sh
   git push --atomic <remote> <base>:refs/heads/<series> HEAD:refs/heads/main
   ```

5. Verify both remote SHAs with `git ls-remote` and report them and the versions.
   On failure, report local state; never force, reset, split the push or retry
   an uncertain push without checking the remote first. Stay on main.
