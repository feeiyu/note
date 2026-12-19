# media

Media resource ownership without editor or workspace dependencies.
The existing `mermaid` crate remains the GPUI-independent rendering engine;
this crate adapts its results to GPUI images and manages their cache lifetime.

| Module | Responsibility |
| --- | --- |
| `images` | Local path resolution and HTTP(S) preview downloads, bounded decoding/downsampling, viewport-driven cache and load tickets |
| `mermaid` | Content/theme-keyed cache, last-good previews, edit rebasing and render tickets |
| `formula` | RaTeX display and inline math, SVG rasterization, and a viewport-driven cache keyed by source, style, font size and ink color |
| `scheduler` | Shared preview slots, visible-before-prefetch admission and round-robin selection across the three caches |
| `attachment` | Validated, uniquely named temporary attachments; drop cancels, commit retains |
| `retired` | Shared deferred GPUI image retirement for images, diagrams and inspector rasters |
| `preview_controls` | Hover toolbar painting, scaled geometry and action hit testing |
| `inspector` | Shared document and overlay viewer: zoom/pan, toolbar, input isolation and detail-render tickets |

## Host contract

1. Keep one `PreviewScheduler` per editor across frames and cache resets. Call
   `begin_frame` on the caches, then `request` for visible content. After the
   final visible layout, call `mark_visible` with all three caches. Only then
   request images and formulae and call Mermaid `prefetch` for the next screen
   in scroll order.
2. Poll `PreviewScheduler::next_job` with the same caches until it returns `None`.
   It reserves capacity before taking a ticket, tries all visible requests
   before any prefetch, and rotates the starting kind after each admission.
   Within each kind and priority class, earlier requests go first.
3. Run each `PreviewJob` off-thread, never during paint. Keep its `PreviewSlot`
   with the worker and result through the UI callback, even if the host closes.
   Pass the ticket and result to `finish` once on the UI thread. A `true` result
   means the host should invalidate measured row heights and repaint. Dropping
   the slot returns both local and process capacity.
4. Retire replaced inspector images through the same `RetiredImages` queue.
   Collect periodically on the UI thread, after obsolete paint/view references
   have been released.
5. On host release, release views/painted rows, clear the caches into the queue
   and collect. Clearing or evicting a Mermaid entry requests cooperative
   cancellation. This does not release the running slot: while the cache lives,
   the host must still deliver completion even for a cancelled job.

Tickets identify a cache entry rather than only its path/content. Eviction or
clearing followed by readmission cannot accept an old result into the new entry.
Late/duplicate completions cannot clear a newer job's slot. Successful orphan
results also pass through image retirement.

The image cache retains at most 16 decoded previews. A separate per-document
download cache keeps encoded responses and failures (64 MiB, 512 URLs, least
recently used first), so evicting a preview does not itself repeat HTTP I/O.
Mermaid retains 8 entries and 8 location mappings. Image, Mermaid, and formula
jobs share a limit of 4 per editor and 16 per process. Clearing a cache does
not release in-flight capacity. Mermaid requests are eligible immediately.

Formula rendering follows the RaTeX → SVG → GPUI image pipeline from
[Zed #57339](https://github.com/zed-industries/zed/pull/57339). The cache
retains 64 results, with a 4 KiB source limit and a
256 Ki-pixel raster budget per result. While editing, the host may keep the
previous preview while a render is pending. A failed or unadmitted request
keeps the source visible without showing an obsolete preview.

## Editor boundary

The editor still owns Markdown projection, source/preview edit sessions, document
viewport geometry, prefetch range, input and undo/redo. It executes admitted
jobs on its GPUI executor but does not access cache or inspector internals.
Whiteboard reads use a separate budget.

`Inspector` is its own GPUI entity. Image tabs mount it in the document body
with the tab's stable focus handle; on reload they update the same viewer.
Expanded Markdown images and Mermaid diagrams use the overlay placement at the
workspace root. Standalone and embedded editors keep their own overlay bounds.
The editor owns the viewer and handles `InspectorEvent::Close` to restore
document focus.
Dropping a viewer releases its image into the host-local retirement queue.
Cloning `RetiredImages` shares this queue; it does not introduce global state.

The host supplies changed Mermaid previews through `update_preview`, and
serializes `next_detail` / background `DetailJob::run` / `finish_detail` across
close/reopen. This separate inspector path reserves a shared slot with
`PreviewScheduler::try_slot` before taking a detail job and holds it through
completion. Tickets check both the view session and source vector. The host
keeps its modal editing/IME guard until the close event has been processed.
Viewer keyboard and mouse handling never reads or writes a document buffer.
The existing `mermaid-*` UI selectors are retained for both image kinds.

For clipboard imports, the editor captures and checks the document/selection
generation before committing an `Attachment`. The resource layer does not insert
Markdown. Cancellation or a closed editor drops the pending file; undo removes
the reference but retains the committed attachment for redo.

Run `cargo test -p media` for resource/cache tests. Editor tests cover
asynchronous completion, preview relayout, stale pastes, closure and undo/redo.
