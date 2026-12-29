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
| `excalidraw::decode` / `encode`, `file_format`, `persistence` | Restore supported legacy records on import, validate native invariants on edit and save |
| `frames`, `frame_link` | Standard frame membership and layer scopes; Markdown references by stable frame ID |

The same `Element` enum represents selection, sticky note, image, free draw,
frame, magic frame, iframe and embeddable elements as well as the basic editable
types. Free draw supports pressure-aware native outlines and
whole-stroke transforms; `freehand` shares geometry between painting and hits.
Its native smoothing is not pixel-identical to upstream perfect-freehand.
Axis-aligned frames and magic frames share the same native operations. Nested
frames and AI generation are not part of the native editing subset.
Public structures retain common flags/links/custom data, all fill styles,
roughness, fractional opacity, font identities, text layout options, line polygon/
bindings/heads and nullable elbow routing fields. This does not implement tools,
rendering, collaboration reconciliation, resource fetching or script execution.

Model imports retain `boundElements` as `ReverseBindings::Explicit` in
`ElementAttributes`; native imports repair relationships and switch to
`ReverseBindings::Derived`. Both encoders derive reverse references for native
elements and retain explicit imported lists (including null) for model elements.
Explicit stale lists cannot pass native
validation. Model-only references may point outside a subset or to tombstones.
Geometry and relationship helpers remain native editing operations: validate
capabilities before using them on externally supplied model data.

`Scene.files` and unrecognized `appState` entries are retained as JSON container
data, not interpreted by the model. Unknown root and element fields live in
`Scene.extra_fields` and `ElementAttributes.extra_fields`; known typed fields
take priority on export. `ElementExtensions` carries nested metadata across
ID changes and pin reindexing and retains original values for display fallbacks.
Unknown element **types** still fail closed.
Historical arrowhead names normalize to their current names; missing optional
fields can be emitted as defaults/null, and default text line heights use the
font default. Compatibility is semantic, not byte-for-byte JSON reproduction.

Legacy line/arrow `lastCommittedPoint` values are nullable finite coordinate
pairs retained as creation metadata across edits, recovery and exports. They
may be stale and do not contribute vertices or bounds: `points` alone defines
the line's geometry. On other element types it is inert extension data.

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
official importer then assigns indices in array order. Valid, complete, ordered
indices are retained until editing. Mixed, invalid or unordered indices are
cleared on editable import, not silently repaired on save.

## Native editing subset

- Rectangle, ellipse, diamond, independent/shape-bound text, multipoint lines
  and arrows with independent endpoint markers.
- Solid/dashed/dotted strokes, solid/hachure/cross-hatch/zigzag/transparent fill and rotation.
  Rectangles, diamonds and lines retain official roundness algorithms 1/2/3;
  adaptive radius values are preserved. Rounded shape outlines are shared by
  painting, hit testing and center-ray bindings. Two-point line roundness/background
  are retained settings: they introduce neither a bend nor an area to fill.
- Supported shapes, lines, arrows and text retain their original
  roughness in the editable scene, history, recovery and both JSON/Markdown
  exports. The native editor renders sketch contours for shapes, lines, arrow
  shafts and sticky-note paper; changing the appearance does not move the
  editable geometry. Obsidian plugin fields
  and `customData` are preserved as data, not executed. Note uses its native
  frame styles. Existing Markdown `rawText` projections follow edited text.
- Obsidian elements marked exactly `isDeleted: true` are history tombstones,
  not visible content. They are excluded from native editing checks and retained
  unchanged when saving Markdown, even if their types are not editable. Native
  deletions create versioned tombstones so an open Obsidian canvas can merge
  them; undo restores the same ID with a version newer than the tombstone. Their
  IDs must remain unique and they count toward the full element/file budgets.
- Colors: CSS hex, named, RGB(A), HSL(A); opacity 0..=100. Stroke width
  0.1..=32 and font size 1..=512 are native ranges, not import gates.
- Text: all numeric font identities, Excalifont (5) bundled by `drawing_ui`,
  Cascadia (3) mapped to a monospace face,
  size 1..=512; preserve font identity across editing and serialization,
  left/center/right alignment, top alignment for independent text, middle vertical
  alignment for bound text. LF line breaks, no CR/tabs; retain whitespace-only text.
  Native `Text.text` is original input; optional `wrapped_text` contains soft breaks.
  Bound text must immediately follow its container and share its angle/group IDs.
- All other families use the Helvetica/sans-serif mapping as a display fallback.
  Saving retains the original ID after edits and recovery. Imported bounds and
  wrapping are not remeasured on load/save; editing uses fallback font metrics,
  so local glyph shapes and edited wrapping can differ from Obsidian.
- Imported positive `lineHeight` values (including 1.15) are preserved and used
  consistently for measurement, ordinary/rotated painting and caret/IME line
  boxes. Missing native overrides use the font default; a line's pixel height
  must remain within the geometry budget. Saving never resets custom spacing.
- Line points: origin `[0, 0]` and at least one endpoint. Restore local origin,
  rotation and point bounds at import. Legacy line bindings are detached.
- Official exported background/grid-size/grid-step settings are retained; visible
  grid is not supported. Missing optional indices, null references and empty
  reverse bindings are normalized. Unbound `boundElements: null` becomes `[]`.
- Legacy focus/gap and modern fixed-point bindings. An elbow's `fixedPoint`
  represents its exit including the gap and can be outside `[0, 1]`. Elbow
  label fractions use logical leg lengths, not the painted corner curves.
  Reverse `boundElements` are derived from typed relationships when encoding;
  file and clipboard import rebuild arrow and text references, detach absent
  targets and restore label adjacency without changing valid routes or positions.
- Nested, contiguous groups (deepest-first IDs).
  One-step layer moves treat a group or container/label pair as a unit.
- Locked elements are visible but protected from direct edits. Links and embeds
  are inert; opening still requires a permitted URL. Missing and unsupported
  image resources use placeholders, not external fetches.

Imports default absent container metadata, style and layout fields, migrate
legacy `draw` and `font` records, and filter transient selections. Broken
target types, duplicate IDs and unsupported geometry can still prevent opening.

`relations::sync_after` updates affected connectors and labels after geometry
or text changes. Translation moves labels with their owners and only reroutes
stationary connectors attached to moving nodes. Copying remaps identities and
detaches external references without recalculating paths, label positions or
ink seeds. Removing a node removes its
label and detaches incident arrows without deleting the arrows. All operations
produce a scene for one `Document::commit`; saving does not recompute geometry.
Reverse-binding lists are built once per encode/decode in scene order, and edit
metadata is matched by an operation-local ID index rather than quadratic scans.
Neither index is a second authoritative scene or a persistent cache.

## Resource and persistence contract

| Budget | Default |
| --- | --- |
| Encoded/input JSON, element count and text lengths | Opt-in `Limits` only |
| Compressed Markdown JSON | 128 MiB expanded |
| Raster decode only | 8 MiB encoded, 8192 per side, 16 million pixels, 64 MiB decoder allocation limit |
| SVG rendering only | 2 MiB XML, no image references, scripts or DTD |
| Position | -1,000,000..=1,000,000 scene units |
| Dimensions / endpoint magnitudes | At most 75,000 scene units |

All coordinates must be finite. Shapes/text require positive dimensions; lines
can have one zero dimension but cannot be zero-length. Byte/element/text budgets
can be supplied explicitly by callers; geometry and format
constraints are fixed. JSON nesting uses serde_json's default recursion limit.
Large files, complete undo snapshots and long strokes can still consume significant memory.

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

Import, opt-in limit and history-budget regressions are part of `cargo test -p drawing`.
User-facing behavior and compatibility boundaries:
[Excalidraw drawing](../../docs/excalidraw.md).
