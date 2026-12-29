# Native drawing editor

`DrawingEditor` is a GPUI entity backed by `drawing::Document`. It emits workspace
requests rather than owning tabs. There is no dependency on the Markdown editor.

## Markdown sticky notes

The workspace installs `MarkdownProvider`, implemented by the existing `Editor`.
This dependency-inversion boundary reuses its WYSIWYG tables, syntax-highlighted
code blocks, local images/clipboard image import and Mermaid renderer without
creating an `editor` → `drawing_ui` → `editor` dependency cycle.

- When the provider is installed, all sticky-note labels use Note's
  `sticky_note_markdown` editor preference (on by default). Drawing files store
  the source as ordinary text, without a Markdown mode flag. Plain text uses
  the original fitting, alignment and editing paths; Markdown hides
  horizontal/vertical alignment.
- Enter resumes the note's last caret position in the open drawing, even after
  it scrolls off the canvas. Double-click instead places the caret at the click.
  Preview and editing both use the complete paper body, not the last measured
  text bounds. Content scrolls only when it exceeds that body;
  notes do not use the document editor's end-of-file overscroll. Ctrl/Cmd+Enter,
  focus loss and Save commit the draft as one scene edit. Escape also commits
  when Vim is off; otherwise it belongs to Vim. F6 toggles Vim for the current
  Markdown edit, and `sticky_note_vim_mode` sets the default for new edits.
  The workspace status bar shows Vim mode, cursor position and editor messages
  without taking space inside the note. Floating Markdown menus and tools fit
  the whole canvas; image and Mermaid expansion uses the workspace media viewer.
  Text undo remains local until then; recovery includes the uncommitted source.
- Local image paths resolve relative to the drawing file, including when the
  drawing is embedded in a Markdown document. Clipboard images require saving
  the drawing first and are written beside it in `assets/`. Undo retains assets.
  Drawing attachments inside sticky notes are rejected to prevent recursive
  scene embedding.
- Read-only canvas and attachment previews share the same Markdown painter.
  The canvas drops offscreen label editors. Markdown block height is measured
  when committing, rather than treating Markdown syntax as ordinary wrapped text.
- Markdown content uses a local palette derived from the sticky note's paper
  color in both previews and editing. Table bodies and quotes are transparent;
  headers, code blocks and inline code use subtle paper tints with restrained
  borders. Mermaid's outer surface follows the paper; images keep their pixels.
  Prose, headings and emphasis use the note's chosen text color. Code syntax colors
  are contrast-adjusted for the paper's luminance, not the app's light/dark mode.
  Explicit prose colors are not overridden by automatic contrast adjustment.
  Color edits invalidate the local palette without
  changing source, undo history or other documents. The sidebar labels the
  note's stroke color as "Text color"; code blocks keep their independent
  paper-aware foreground and syntax colors, including unhighlighted code.
  Sidebar font-size presets set the Markdown body size in both preview and
  editing; the sidebar does not show the live scaled size for sticky notes.
  Code sizes and line heights scale proportionally from document typography.
  Preview, editing and content measurement use the document's block margins
  and separator rules at the note's font size. Canvas zoom scales the display,
  not the saved paper size; font size changes remeasure the note's content.
  New sticky notes default to S (16). In plain-text mode, a sidebar-selected
  size is exact: the note grows instead of shrinking that font. The bound
  label preserves the choice with `noteFixedFontSize`; when the note is empty,
  `noteEmptyFont` on the paper preserves the setting without a blank label.
  Notes without an explicit size retain automatic font fitting.
  Both modes hide the selection outline and handles while editing text.
  Once editing ends, dragging a corner scales the paper and text proportionally;
  side handles retain width/height resizing. Corner scaling respects the minimum
  paper size and participates in scene undo. Rotation is available only in
  plain-text mode for selections that include a sticky note.
  Sticky resize events are coalesced to the latest pointer position per frame;
  release flushes the final position and cancellation discards pending work.
  Corner previews scale the existing plain-text line layout instead of searching
  for a fitting font size on every frame. Release computes exact layout from the
  original scene; preview metrics are never saved. Side drags reflow live at the
  current width and font size, so unused paper can shrink without clipping content.
  Plain-text wrapping reuses word/grapheme advances within each font-size pass,
  preserving the existing break rules without repeatedly invoking the shaper.
  The Markdown surface is screen-aligned. Switching the preference does not
  change existing element angles. Excalidraw displays the source as plain text.

| Module | Responsibility |
| --- | --- |
| `lib` | Entity ownership, async open/save, path operations, toolbar composition |
| `interaction` | Tools, pointer gestures, selection, transforms, clipboard and shortcuts |
| `flowchart` | Typed keyboard directions, branch placement and bound-connector drafts |
| `lasso` | Outline containment, complete-group selection and label ownership |
| `lasso_visual` | Smoothed static dashed outline and nonzero-fill path preparation |
| `lasso_work` | Independent coalesced workers, keyed path cache and final-selection lifecycle |
| `toolbar` | Floating tool icons, badges/tooltips, lock and pointer isolation; scoped light/dark UI colors |
| `chrome` | Canvas-relative full/compact layout, bounded popovers and one transient-popup state/focus lifecycle |
| `properties` | Applicability, selection aggregation (unavailable/common/mixed), explicit property edits and opacity transactions |
| `property_panel` | Contextual floating property card, palette, direct presets, slider, document/action controls |
| `property_input` | Focus-isolated single-line field with explicit Color/Url modes, validation, selection, clipboard and apply/cancel |
| `render` | Scene painting, text measurement/reflow, viewport culling |
| `rotated_text` | Bounded per-editor cache of local-font outlines, drawn with GPUI paths |
| `images` | Visible raster and static SVG preparation off-thread; separate 16-million-pixel budgets for shared sources and zoom-dependent display textures |
| `overview` | Bounded, device-pixel shape sprites shared by matching elements in a zoomed-out view; other elements retain their vector paths |
| `text_input` | Multiline editing, UTF-16 platform boundary, composition, caret and local history |
| `viewport` | Scene/screen conversion and pointer-anchored zoom |
| `preview` | Read-only fitting preview sharing the native shape/text painters |
| `recovery` | Content/viewport snapshots including uncommitted text; no history/GPU state |
| `external` | Background disk reads, clean reload, dirty conflicts and explicit acknowledgement |
| `tests` | GPUI interaction, file save/reopen, failure and IME regressions |

## Ownership and editing contract

- The document scene is authoritative. Pointer previews do not mutate it. A
  completed gesture commits once; cancellation discards the preview.
- Text edits are a separate draft until Escape, Ctrl/Cmd+Enter, a tool change,
  focus loss or save. Escape commits and returns to Select, like Excalidraw;
  composition keystrokes remain IME-owned. Local text undo is separate from scene undo.
- Double-clicking empty canvas creates text; double-clicking a shape edits its
  label. Enter edits the single selected shape/standalone text, not an arbitrary
  member of a multi-selection.
- Hollow shapes accept interior selection when selected or owning a label;
  otherwise only their outline is selectable. Hover uses the same hit rule.
  Multi-selection bounds also accept dragging in the gaps between elements;
  transform handles take priority and Shift retains selection toggling.
  Following Excalidraw's desktop controls, drag any edge of the transform
  frame to resize. Only corners have visible resize handles. A multi-selection
  shows individual outlines and a dashed shared frame.
  GPUI has no four-way `move` cursor, so movable elements use a crosshair and
  a closed hand during dragging; drawing, text and panning have distinct cursors.
- Alt-drag on empty canvas selects with a closed free-form lasso; Ctrl/Cmd+Alt
  can start it over an element. Alt can also switch a running box selection to
  a lasso (releasing Alt switches back). Shift adds to the existing selection.
  Containment uses actual outlines, including labels, and requires complete
  groups. Selection never dirties the document; Escape cancels a lasso.
  The lasso uses a smoothed, closed outline with a static 1-screen-pixel
  7/7 dashed stroke (fixed offset 10), 5% fill, and the upstream light/dark
  selection colors. It does not schedule animation frames. Sub-threshold pointer
  moves skip selection work and repaint; release always samples the final point.
  Fill uses nonzero winding, matching selection and SVG: repeated same-direction
  loops do not alternate between filled and empty.
  Selection and visual path preparation run in independent background jobs.
  Each has at most one in-flight job and coalesces newer input instead of queuing
  every mouse event; expensive selection must not delay the pointer trail.
  Painting submits cached paths, invalidated by input or viewport/bounds changes.
  GPUI bins their curves into tiles at the display scale during painting.
  Release waits for the exact final selection; cancellation/tool changes discard
  pending results. Scene state and gesture identity guard asynchronous selection.
  Release cancels remaining visual work and drops its cache; only selection
  completion remains pending. Each worker continues its own pending input.
  Dash commands stream directly into the painter without per-dash allocations.
  Visual curves flatten by curvature (0.25-screen-pixel tolerance), then remove
  redundant vertices within another 0.25 pixels before building the fill and stroke.
  This bounds visual error rather than subdividing straight spans every two
  pixels; repeated overlapping circles otherwise make debug path construction costly.
  Visual smoothing/simplification does not modify selection samples or erase loops.
- With one rectangle, ellipse or diamond selected, Ctrl/Cmd+Arrow previews a
  matching empty node and a bound elbow connector. Repeated presses while holding
  the modifier add sibling branches; changing direction replaces the draft.
  Releasing Ctrl/Cmd commits once and selects the first new node; Escape or focus
  loss discards it. Nodes inherit size/style, not labels, groups or metadata.
  Placement uses a 100-scene-unit gap and avoids connected nodes in that band.
  Plain/Shift arrows still nudge; modified arrows never accidentally nudge.
  This implements creation, not the separate upstream Alt+Arrow navigation.
- New text defaults to Helvetica (`fontFamily: 2`), mapped to Helvetica on macOS,
  Arial on Windows and Liberation Sans on Linux. Imported Cascadia (`fontFamily: 3`)
  uses Menlo, Consolas or Liberation Mono respectively. Excalifont (`fontFamily: 5`)
  uses the bundled TrueType face in both GPUI and the rotated-text font database.
  Saving retains the original family ID. Measurement, editing, previews and rotated text use the same mapping
  and family-specific baseline. System fallback applies if unavailable; text
  metrics can differ from the browser. There is no font picker yet.
- A save owns an immutable snapshot. Only its state ID is acknowledged on
  successful completion. Edits made during saving remain dirty. Saves and path
  prompts are serialized; failed Save As does not change the document path.
- Saves compare the acknowledged disk bytes before writing and again before
  replacement. This optimistic check is not an OS-wide atomic compare-and-swap.
  Invalid external scenes never replace the current valid scene. Dirty conflicts
  emit a workspace prompt; keep-local acknowledges only that disk version.
- Recovery snapshots share immutable scene data; active text is incorporated into
  a snapshot without committing the text session. The workspace serializes scenes
  off-thread and persists them transactionally with Markdown records. Incomplete
  pointer gestures recover the preceding committed content.
- Tool selection and the session-local tool lock are not scene edits. Completion
  returns to Select unless locked. Keyboard tool selection uses the same metadata
  as toolbar badges/tooltips; Ctrl/Cmd/Alt/Shift combinations and text input do not
  accidentally activate plain tool shortcuts.
- Canvas input and the floating toolbar are sibling elements. The toolbar card
  owns pointer input, including padding, divider and scrolling; its transparent
  centering wrapper leaves the surrounding canvas interactive. Space temporarily
  enables panning and is cleared on key release, Escape or focus loss.
- File reads, validation/encoding for persistence and writes run off the UI thread.
  Invalid/unsupported input is not exposed as an editable partial scene.
- Background results target the owning entity weakly; closing a loading/saving
  drawing is guarded by the workspace.
- Scene history is bounded to 64 snapshots and approximately 32 MiB of retained
  undo content. This is a basic full-snapshot implementation, not large-scene
  incremental history. Viewport/selection gestures do not clone the scene.
  Rectangle, diamond, ellipse, sticky note, frame and embed creation keep only
  the draft bounds and identity while dragging. Preview and release use the
  same frame ownership and stacking rule. Only release materializes a scene.
  Connected paths and edits to existing objects still use scene previews.
  Visible text is shaped when painted.
  Resource limits are not frame-rate guarantees.

## Editing boundaries

Six basic types, including shape/arrow-owned labels and fixed-point/legacy bound arrows,
nested groups, front/back ordering and 15-degree rotation steps.
Resize uses edge/corner handles, or path controls for a single line/arrow.
Selections containing independent text or rotated shapes resize uniformly.
Bound labels reflow within the shape; height grows to avoid losing text.
Editing previews use the same layout as commit/recovery, including container
growth and connected arrows. The preview is cached against the input element
and immutable source snapshot, not rebuilt for caret movement or hover.
Visual soft wraps map back to original UTF-8 ranges for pointer selection,
caret and UTF-16 IME coordinates; they never become editable source newlines.
Shift snaps line/arrow creation and endpoint drags to 15-degree directions.
Click-based lines/arrows collect editable vertices until Enter/double-click;
dragging still creates a two-point path. Escape discards the whole path draft.
Confirmed vertices and the constrained pointer tip own the path draft; clicks,
hover previews and completion use that same state, including Shift snapping.
Drag and click creation share path styling and endpoint binding construction.
Straight/curved endpoints use interior binding when clearly inside a target,
and orbit binding within the existing 10-screen-pixel contour band. Alt prefers
interior binding without midpoint snapping; elbows keep orbit binding.
Ctrl/Cmd temporarily suppresses binding. Editing an existing endpoint leaves the
opposite binding intact; imported modes remain document data, not panel controls.
Creation captures the start binding on the initial press and retains it through
drag previews and click-created drafts; subsequent modifier changes affect only
the moving tip.
Midpoint drags insert vertices; Alt-click removes an interior vertex. Elbow
midpoint drags pin a segment; Alt-click unpins it. These controls are native
interactions, not a claim of identical upstream shortcuts.
Selection frames distinguish two-point/elbow paths (no box or transform handles)
from ordinary multipoint paths (box, corner resize and rotation). Path points are
round, phantom midpoints are translucent, and pinned segment points are outlined.
Ordinary multipoint insertion handles appear in Edit points mode, entered from
the action panel or Enter/double-click for a line; Escape keeps the path selected.
The frame supplies both paint and hit controls, so hidden handles cannot intercept
pointer input. Point sizes and hit tolerance remain screen-sized at every zoom.
Selection/content transitions invalidate point-edit mode immediately; painting
only reads that mode and never repairs stale selection state.
Arrow-label handles store a normalized path position. Arrow labels never resize
their connector; shaft clipping leaves other overlapping scene content intact.
Independent text retains explicit line breaks. The native text-edit overlay is
horizontal; committed rotated labels are drawn from local font outlines using
usvg and GPUI paths (8 cached entries). Color glyphs without outlines remain a
verification boundary. No GPU/image data is stored in the scene.

Below 100% zoom the canvas and previews can reuse the same rasterized ink for
unrotated, solid, non-sketch rectangles, ellipses and diamonds up to 32 device
pixels including padding. The key includes style, geometry, device scale and
position within the pixel (eighths); moving by whole device pixels does not
change the key. The cache holds at most 512 sprites (2 MiB of CPU pixels).
Uncached shapes beyond the limit and faded frame/eraser previews use the
vector painter. Hit testing and edits always use the original scene geometry.

Properties read the actual selection, including bound labels. A mixed value never
masquerades as a tool default. With no selection, controls configure the active
creation tool without dirtying the scene or adding history. A committed property
edit updates defaults independently of scene undo. Only font size/alignment
reflows text; changing color must not move or resize any element.

Color palettes include direct swatches and validated #RGB/#RRGGBB input. A color
popup captures its target IDs before finishing text editing, so editing a bound
label's color cannot accidentally recolor its container. Hex typing is routed
through a separate input entity/focus rather than the drawing shortcuts.
Opacity drag uses a preview and commits once, including release outside the
slider; Escape, focus loss and gesture cancellation discard it. Default-only
drags do not enter scene history. The field/panel consumes pointer events.

The card offers icon controls for widths 1/2/4, solid/dashed/dotted strokes,
hachure/cross-hatch/solid fills (visible with a nontransparent background),
Architect/Artist/Cartoonist roughness (0/1/2), sharp/round corners,
independent start/end arrowheads, straight/curved/elbow
paths, font sizes 16/20/28/36, horizontal alignment and vertical
alignment for shape-owned text. Applicability is shared with
editing: ellipse/arrow/text have no corner control, arrow/text have no background,
and text has no stroke controls. Mixed selections expose each applicable property
but edit only its targets. Rounded corners also resync bound arrow endpoints.
Other valid imported values remain visible in the group heading, without falsely
selecting a preset. The property card does not select fonts or zigzag fills;
imported zigzags render through the shared hatch geometry.

Excalidraw's [roughness action][roughness-action] offers the same three levels
and assigns a new seed on each change. Its [shape generator][roughness-renderer]
passes the element seed and size-adjusted roughness to Rough.js, turning off the
second stroke for dashes and dots. Its [paper painter][roughness-paper] offsets
the four sticky-note corners directly and bends one inward in Cartoonist mode.

Note defaults to Artist for new shapes, lines, arrows and sticky notes. It keeps
the stored seed when switching levels, pasting or duplicating, and uses `roughr-merman`, the Rust port
of Rough.js already used for Mermaid, to generate the hand-drawn outlines and
shafts and open arrowhead wings. Sub-unit jogs between parallel legs are
hidden in the stroke, not removed from the stored path. Note still draws fills
and other arrowhead markers natively, and its sticky
paper uses a separate contour shared by fill, border and shadow. This is not
pixel-for-pixel Canvas parity. Selection and bindings still use the original
geometry. Text, images and pressure-based freehand strokes don't get a
roughness control.

[roughness-action]: https://github.com/excalidraw/excalidraw/blob/9c2e462ec23e54c4cf0493328840d6a27191c674/packages/excalidraw/actions/actionProperties.tsx#L774-L826
[roughness-renderer]: https://github.com/excalidraw/excalidraw/blob/9c2e462ec23e54c4cf0493328840d6a27191c674/packages/element/src/shape.ts#L176-L253
[roughness-paper]: https://github.com/excalidraw/excalidraw/blob/9c2e462ec23e54c4cf0493328840d6a27191c674/packages/element/src/stickyNote.ts#L227-L369

Actions use icons with tooltips; layer controls include both one-step and extreme
moves. Multi-selection offers six edge/center alignments and horizontal/vertical
equal-gap distribution (three or more units). Groups and owned labels remain
intact as layout units, using scene-axis visual bounds. Each action is one undo
step; related labels and connectors synchronize after layout.
The lower-left zoom percentage opens zoom-in/out, fit, fit-selection and
100% reset; undo/redo icons show disabled state. Save and Save As use
Ctrl/Cmd+S and Ctrl/Cmd+Shift+S. Zoom and history controls never become scene edits.
Canvas background is the file's background, not the interface theme.

## Responsive chrome

- In the workspace, the original property controls live in a scrollable dock,
  separate from the document card. The status bar toggles the dock and its
  context menu moves it left or right. Standalone drawing views use a floating panel, which
  becomes a compact rail below 960 logical units wide or 420 high. The docked,
  floating and compact views share the same property aggregation and controls.
- Chrome is composed in the surface canvas's prepaint callback, after its current
  layout bounds are known. It does not use last frame's geometry or assume the
  window width equals the drawing width (docks also occupy space).
- Popovers are clamped inside the surface. The close header stays visible; the
  body scrolls. Short color popovers put the focused RGB input before the palette.
  Tool and document strips scroll horizontally instead of wrapping across the canvas.
- One `Popup` enum prevents overlapping color/property popovers. Escape and
  in-canvas outside clicks dismiss without clearing selection or drawing through.
  Rail clicks switch/toggle directly. Outside-editor clicks can still reach their
  destination; focus loss/deactivation clears drafts without stealing focus.
- Color Tab/Shift+Tab cycles between input and Apply. Enter confirms or returns to
  the invalid input. Other scene-editing keys do not leak through open popovers.
  Resizing keeps an open RGB draft; returning to full mode closes section popovers
  and cancels any uncommitted opacity preview.
- Colors, borders, checkerboards, text/caret and slider dimensions follow the UI
  palette/scale; none change the scene or its save point. Notices display
  loading/saving/error information without a persistent status line.

The workspace checkpoints unsaved scenes, active text drafts and viewport state
alongside Markdown. Closing a window waits for its latest checkpoint; closing a
dirty tab still requires confirmation. Disk baselines guard observed external
changes, but do not provide a cross-process lock or atomic compare-and-swap.
See [Excalidraw drawing](../../docs/excalidraw.md).

## Checks

```sh
cargo test --locked -p drawing -p drawing_ui -p workspace
cargo clippy --locked -p drawing -p drawing_ui -p workspace --all-targets -- -D warnings
```

For long-lasso performance, run the **debug** GPUI path check, not just
an optimized contour-generation microbenchmark:

```sh
cargo test --locked -p drawing_ui debug_repeated_circle_paths -- --ignored --nocapture
```

It measures contour generation, path construction and binning of fill and dashed-stroke tiles
for repeated circles up to 4,096 samples. Timings are diagnostic, not CI thresholds,
and do not include the rest of the canvas or GPU rendering.
