# drawing

GPUI-independent scene data, content history, geometry and Excalidraw file I/O.
The native editor lives in `drawing_ui`; there is no UI, session store, file
watcher or implicit background worker in this crate.

## Ownership and API

| Module | Responsibility |
| --- | --- |
| `scene` / `element` | One full element model shared with the native editor; array stacking order |
| `document` | Bounded full-snapshot history, independent state IDs and save acknowledgement |
| `geometry` | Shared outlines, hit tests, bounds and transforms in scene units |
| `relations` | Label ownership, arrow endpoints, selection closure, copy/delete, groups and ordering |
| `model_validation` | Structural model checks and resource budgets, independent of editor capabilities |
| `validation` | Native editing capabilities and geometry/relationship invariants |
| `excalidraw` | Container v2, pinned full-model I/O and capability-gated editor I/O |
| `json` | JSON parsing that rejects duplicate keys at every depth |
| `persistence` | Bounded regular-file reads and same-directory atomic replacement |

Public types are re-exported at the crate root. `excalidraw::{decode, encode}`,
`persistence::{read, save}` and `validate` all take the same `Limits`.
There is no second live JSON document alongside `Scene`.

### Model versus editor capabilities

The element schema is pinned to Excalidraw commit
[`d732d4f3d50e6ac092ec6e86a4e04a40546a9395`](https://github.com/excalidraw/excalidraw/blob/d732d4f3d50e6ac092ec6e86a4e04a40546a9395/packages/element/src/types.ts)
(`excalidraw::MODEL_REVISION`), including the referenced font constants.

| API | Contract |
| --- | --- |
| `excalidraw::decode_model` / `encode_model` | Full typed element model, including unsupported native features; no rendering or editing permission |
| `validate_model` | Finite values, identities, known element schema and element/text budgets; not native geometry/layout rules |
| `validate_editable` (`validate` compatibility alias) | Model checks plus the existing native capability and relationship contract |
| `excalidraw::decode` / `encode`, `file_format`, `persistence` | Capability-gated native workflow; unsupported scenes fail as a whole |
| `frames`, `frame_link` | Standard frame membership and layer scopes; Markdown references by stable frame ID |

The same `Element` enum represents selection, sticky note, image, free draw,
frame, magic frame, iframe and embeddable elements as well as the basic editable
types. Free draw supports bounded samples, pressure-aware native outlines and
whole-stroke transforms; `freehand` shares geometry between painting and hits.
Its native smoothing is not pixel-identical to upstream perfect-freehand.
Ordinary axis-aligned frames and their child relationships are editable. Magic
frames and nested frames are not part of the native editing subset.
Public structures retain common flags/links/custom data, all fill styles,
roughness, fractional opacity, font identities, text layout options, line polygon/
bindings/heads and nullable elbow routing fields. This does not implement tools,
rendering, collaboration reconciliation, resource fetching or script execution.

Model imports retain `boundElements` as `ReverseBindings::Explicit` in
`ElementAttributes`; native imports validate both directions and switch to
`ReverseBindings::Derived`. Both encoders derive reverse references for native
elements and retain explicit imported lists (including null) for model elements.
Explicit stale lists cannot pass native
validation. Model-only references may point outside a subset or to tombstones.
Geometry and relationship helpers remain native editing operations: validate
capabilities before using them on externally supplied model data.

`Scene.files` and unrecognized `appState` entries are retained as JSON container
data, not interpreted by the model. Unknown **element** fields still fail closed.
Historical arrowhead names normalize to their current names; missing optional
fields can be emitted as defaults/null, and default text line heights use the
font default. Compatibility is semantic, not byte-for-byte JSON reproduction.

Legacy line/arrow `lastCommittedPoint` values are nullable finite coordinate
pairs retained as creation metadata across edits, recovery and exports. They
may be stale and do not contribute vertices or bounds: `points` alone defines
the line's geometry. Other element types do not accept this legacy field.

```rust
use drawing::{Element, ElementKind, Geometry, Limits, Scene, excalidraw};

let mut scene = Scene::default();
scene.elements.push(Element::new(
    "a-unique-element-id",
    Geometry { x: 20.0, y: 30.0, width: 160.0, height: 100.0 },
    ElementKind::Rectangle,
));
let bytes = excalidraw::encode(&scene, Limits::default())?;
let reopened = excalidraw::decode(&bytes, Limits::default())?;
assert_eq!(scene, reopened);
# Ok::<(), drawing::Error>(())
```

The caller supplies unique IDs and measured text bounds. `Element::new` provides
static initial metadata suitable for a new local element, not an ID generator,
collaboration reconciliation or an edit/version policy. `Document::commit`
updates metadata of changed elements and resets all indices to `None`; the
official importer then assigns indices in array order. Imported indices are
retained until editing and must be valid, strictly ordered and present on every element.
Changing array order without updating indices is an error, not silent repair.

## Native editing subset

- Rectangle, ellipse, diamond, independent/shape-bound text, two-point line and
  two-point arrow with independently enabled open heads at either end.
- Solid/dashed/dotted strokes, solid/hachure/cross-hatch/transparent fill and rotation.
  Rectangles, diamonds and lines retain official roundness algorithms 1/2/3;
  adaptive radius values are preserved. Rounded shape outlines are shared by
  painting, hit testing and center-ray bindings. Two-point line roundness/background
  are retained settings: they introduce neither a bend nor an area to fill.
- Supported shapes, lines, arrows and text retain their original nonnegative
  roughness in the editable scene, history, recovery and both JSON/Markdown
  exports. The native editor renders sketch contours for shapes, lines, arrow
  shafts and sticky-note paper; changing the appearance does not move the
  editable geometry. Zigzag fills remain unsupported. Known Obsidian plugin extensions
  (`hasTextLink: false`, `moveMidPointsWithElement: false`, boolean
  `customData.legacyTextWrap`, and the `customData.frameColor` palette on frames)
  are retained on the same element when saving back to Markdown. Note uses its
  native frame styles. Existing `rawText` projections follow edited text.
  Dynamic behavior and other custom data remain unsupported.
- Obsidian elements marked exactly `isDeleted: true` are history tombstones,
  not visible content. They are excluded from native editing checks and retained
  unchanged when saving Markdown, even if their types are not editable. Native
  deletions create versioned tombstones so an open Obsidian canvas can merge
  them; undo restores the same ID with a version newer than the tombstone. Their
  IDs must remain unique and they count toward the full element/file budgets.
- Colors: `transparent`, `#RGB`, `#RRGGBB`; opacity 0..=100, stroke width 0.1..=32.
- Text: font family 2 (Helvetica, line height 1.25) or 3 (Cascadia, line height 1.2),
  size 1..=512; preserve font identity across editing and serialization,
  left/center/right alignment, top alignment for independent text, middle vertical
  alignment for bound text. LF line breaks, no CR/tabs or whitespace-only text.
  Native `Text.text` is original input; optional `wrapped_text` contains soft breaks.
  Bound text must immediately follow its container and share its angle/group IDs.
- Font family 5 (Excalifont, line height 1.25) is also editable, using the native
  Helvetica/sans-serif mapping as a temporary display fallback. Saving retains
  font family 5, including after text edits and recovery. Imported bounds and
  wrapping are not remeasured on load/save; editing uses fallback font metrics,
  so local glyph shapes and edited wrapping can differ from Obsidian.
- Imported positive `lineHeight` values (including 1.15) are preserved and used
  consistently for measurement, ordinary/rotated painting and caret/IME line
  boxes. Missing native overrides use the font default; a line's pixel height
  must remain within the geometry budget. Saving never resets custom spacing.
- Line points: origin `[0, 0]` and one endpoint; width/height equal the absolute
  endpoint coordinates. Horizontal/vertical/negative-direction lines are valid.
- Official exported background/grid-size/grid-step settings are retained; visible
  grid is not supported. Missing optional indices, null references and empty
  reverse bindings are normalized. Unbound `boundElements: null` becomes `[]`.
- Center-focused arrow bindings (`focus: 0`, `gap: 1..=32`) to basic shapes.
  Reverse `boundElements` are derived from typed relationships when encoding;
  input reverse references must agree exactly, not be silently repaired.
- Nested, contiguous groups (deepest-first IDs, at most 32 levels).
  One-step layer moves treat a group or container/label pair as a unit.
- No resources (`files: {}`), frames, deleted/locked elements,
  links or arbitrary custom fields. Such input produces `Error::Unsupported`.

Required fields are not reconstructed using guessed legacy defaults. This is a
conservative subset importer, not a replacement for official restore/migration.
It can re-read the **tested basic subset** after official editing, not every
document made by the official editor. Missing/inconsistent references and duplicate IDs are
`Error::Invalid`; unsupported binding modes are `Error::Unsupported`. Neither returns a
partial scene. Unknown fields are rejected rather than stripped.

`relations::sync` updates owned labels and center-ray endpoints after an edit.
UI measurement/reflow precedes sync. Copying remaps element IDs and group IDs;
references outside the copied subscene are detached. Removing a node removes its
label and detaches incident arrows without deleting the arrows. All operations
produce a scene for one `Document::commit`; the codec never recomputes geometry.
Reverse-binding lists are built once per encode/decode in scene order, and edit
metadata is matched by an operation-local ID index rather than quadratic scans.
Neither index is a second authoritative scene or a persistent cache.

## Resource and persistence contract

| Budget | Default |
| --- | --- |
| Encoded/input file | 8 MiB |
| Elements | 4,096 |
| One text element | 64 KiB UTF-8 |
| Total text | 1 MiB UTF-8 |
| Element ID / existing fractional index | 128 bytes |
| Scene source | 1,024 bytes |
| Position | -1,000,000..=1,000,000 scene units |
| Dimensions / endpoint magnitudes | At most 75,000 scene units |

All coordinates must be finite. Shapes/text require positive dimensions; lines
can have one zero dimension but cannot be zero-length. Byte/element/text budgets
can be lowered or raised explicitly by trusted callers; geometry and format
constraints are fixed. JSON nesting uses serde_json's default recursion limit.
File byte bounds also limit parsing work, but are not a hard peak-RSS guarantee.

Reads check both file metadata and the actual number of bytes read. Saves validate
and encode **before** creating a temporary file, preserve destination permissions,
sync the temporary file, then replace the destination in the same directory.
Failure before replacement leaves the original file untouched. The temporary
file is cleaned up by `tempfile`.

I/O is blocking: UI callers must schedule it off-thread. A successful save does
not guarantee directory-entry durability across power loss (no parent-directory
fsync). `save_checked` compares a caller-supplied disk baseline before writing and
before replacement; this is not an atomic compare-and-swap with other writers.
The UI owns conflict prompts and baseline acknowledgement. Leaf symlinks, directories and devices are refused; ancestor symlinks
and concurrent adversarial filesystem replacement are not sandboxed.

## Checks

```sh
cargo test --locked -p drawing
cargo fmt -p drawing --check
cargo clippy --locked -p drawing --all-targets -- -D warnings
```

Default-limit and history-budget regressions are part of `cargo test -p drawing`.
User-facing behavior and compatibility boundaries:
[Excalidraw drawing](../../docs/excalidraw.md).
