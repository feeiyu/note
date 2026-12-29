# Synthetic italics for GPUI

These patches address [Note #2](https://github.com/feeiyu/note/issues/2).
They target the standalone
[GPUI 1d0324f](https://github.com/zed-industries/gpui/tree/1d0324f0ad2f57579df13f097c7cf337ffb16bc5)
repository (Apache-2.0), not the Zed workspace.

Build Note as usual with `cargo build --locked -p note`. The `[patch]` section
in the root `Cargo.toml` replaces two backends. Their shared `build.rs` uses
`DEP_GPUI_ROOT` to locate the GPUI checkout Cargo resolved and applies the
patches only to copies in `OUT_DIR`. No manual preparation, separate clone,
or changes to Cargo's cache are required.

- **Linux:** Following [Zed #67840](https://github.com/zed-industries/zed/pull/67840),
  the backend preserves the requested style through font fallback and uses
  cosmic-text's `FAKE_ITALIC` flag to decide which glyphs Swash should slant
  by 14° before rasterization. The patch also handles standalone GPUI's
  explicit fallback chains and variable font weights.
- **macOS:** `gpui_platform_macos` compiles two text modules from
  `gpui_platform_apple` so windows and headless tests use the same text system.
  It checks the face Core Text actually selected and applies matching transforms
  when measuring with FontKit and drawing with Core Graphics. The upstream
  Metal build remains unchanged.
- **Caching and layout:** `italic` assigns each physical face two consecutive
  GPUI IDs to cache native and synthetic glyphs separately. Unlike the Zed PR,
  which clones font records on demand, the two IDs share the same weight,
  features, and fallback chain. GPUI preserves glyph advances. `editor_layout`
  reserves space for overhang only at the end of a synthetic span or where a
  soft wrap splits one.

## Updating GPUI

Keep the GPUI versions, Git revisions, and dependency features in sync across
the root manifest and both backend manifests. Check upstream for changes to
`FontId` allocation, font table indexing, and the macOS text system entry points.
Set `$GPUI` to the root of a standalone GPUI checkout at the new revision,
then run these commands from the Note repository root:

```sh
git -C "$GPUI" apply --check --directory=crates "$PWD"/patches/gpui/*/*.patch
cargo test --locked -p editor_layout -p ui -p editor
```

Run the tests on both Linux and macOS. The core tests use fonts bundled with
GPUI. On Linux, install Liberation Sans, Noto Sans CJK SC, and Z003 to cover
mixed Chinese and Latin text and the italic-only Z003 family. Cross-compilation
checks the interfaces but cannot verify Core Graphics output.
