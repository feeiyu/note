# ui

Shared GPUI presentation primitives, depending on GPUI, `theme` and `settings`.
Editor, workspace, document, input and media state do not belong in this crate.

| API | Purpose |
| --- | --- |
| `UiAssets` | Embedded SVG asset source installed once by the application |
| `Icon` | Single registry of icon names, paths and bytes; `element` renders a 16px SVG, `path` supports canvas painting |
| `icon_button` | 20px themed icon button with selection/disabled styling and a tooltip |
| `icon_menu`, `icon_menu_item` | File-tree and whiteboard menus share a themed surface, icon column, baseline-adjusted label and shortcut; hosts handle positioning and actions |
| `configure`, `font` | Apply the configured UI rem size and font to a window/view |
| `u` | Baseline logical pixels → rem-based UI dimensions |
| `scale`, `scaled` | Matching pixel geometry for canvas paint, IME and hit testing |

Hosts attach actions to the button and must omit or guard them when disabled.
Search-specific geometry remains in `editor`; media previews retain their
own hit testing and controls, using the same UI scale for their toolbar geometry.
Window frame, vector controls and platform gestures are shared here as well.
No global focus, cursor or document state is introduced. OS DPI and document
typography are never modified by the UI scale; the default rem size stays 16px.

The `drawing_*`, `lock`, `unlock`, `stroke_*`, `corners_*`, `arrow_left`,
`arrow_up_right`, `undo`, `redo`, `layer_*`, `group`, `ungroup`, `unlink`,
`rotate_*`, `save`, `save_as`, `zoom_*`, `menu`, `file_text`, `file_javascript`
and `file_cpp` SVGs are original Note line icons under the project's Apache-2.0
license. Formatting icons such as `highlighter` are from Lucide (see
`assets/icons/LUCIDE_LICENSE`). Other SVG paths are vendored unchanged from Zed.
Search icons, `code`, `maximize`,
`plus`, and `dash` come from commit `322cd509dcccaee1f6bc44725d270598ae8171ad`;
file-tree icons (`folder`, `folder_open`, `file`, `book`, `image`) come from
`assets/icons/file_icons` at commit `aed37547d8543000494fb69101c05daec5891068`.
The upstream license notice is retained in [assets/icons/LICENSES](assets/icons/LICENSES).

Validation: `cargo test -p ui`. Integration coverage lives in editor search
and media tests; `cargo test -p editor input_tests` exercises keyboard routing
through GPUI. See [testing](../../docs/testing.md) for native validation boundaries.
