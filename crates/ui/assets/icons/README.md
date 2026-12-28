# Functional icons

Except for the retained and local designs listed below, functional SVGs are from
**lucide-static 0.468.0** (https://lucide.dev/icons/),
distributed under the accompanying `LICENSES`. Source package:
https://registry.npmjs.org/lucide-static/-/lucide-static-0.468.0.tgz

For Lucide assets, only whitespace, CSS class attributes and package-header comments were removed.
Geometry is unchanged: 24 × 24 viewBox, 2-unit stroke, round caps and joins,
no fill, theme-provided color. `Icon::element` displays these at 16 UI units;
the SVG's intrinsic 24-unit size is not the button's hit target.

`note.svg` is the existing Note brand mark, not a Lucide asset. It and all
`../app/` platform icons are intentionally unchanged.

`file_diff` adds a plus and minus to the file outline for comparisons in tabs and menus.
`compare_files` and `select_for_compare` are local 24-unit file-tree icons.
Two populated columns represent comparison. A dashed second column indicates
that the other file has yet to be selected.

## Compact designs

These assets use 16-unit geometry:

| Assets | Purpose |
| --- | --- |
| case_sensitive, whole_word, regex | Familiar search option symbols |
| replace, replace_next, replace_all | Distinct replacement controls |
| split_columns, split_rows, swap, arrow_up, arrow_down | Comparison layout, swap and navigation controls |
| outline_left, outline_right | Filled half identifies the file shown in the comparison outline |
| copy | Original compact copy control shared by tables and code blocks |
| preview_code, maximize | Original preview source-edit and expand controls |
| arrow_up_right | Local drawing-link icon with the same 1.2-unit stroke as `preview_code` |
| insert_left, insert_right | Column outline with a plus on the insertion side |
| insert_above, insert_below | Row outline with a plus above or below |

`preview_code` is separate from the Lucide `code` used for file types.
Window controls retain their original 16-unit Canvas drawing in
`window_icon.rs`. These are intentional visual exceptions.

## Local names → upstream names

For Lucide assets, names not listed below map by changing underscores to hyphens.

| Local | Lucide |
| --- | --- |
| close | x |
| dash | minus |
| rename | pencil |
| warning | triangle-alert |
| expand_all | unfold-vertical |
| collapse_all | fold-vertical |
| book | book-open |
| sort_ascending | arrow-up-a-z |
| sort_descending | arrow-down-z-a |
| trash | trash-2 |

The outline uses `list_tree`; Markdown files retain `book`.
Apart from the retained window controls, Canvas-painted icons reference the
same registry as element-based controls.

## File type icons

`calendar` and `tag` for YAML properties, `file_text`, `file_javascript`,
`file_cpp` and the workspace `search` icon are
original Note designs under the project's Apache-2.0 license. They use the
same 24-unit viewBox, 2-unit stroke and theme-provided color as the functional icons.

## Drawing-specific designs

`drawing_more`, `drawing_eraser`, `drawing_embed`, `drawing_recognize`, `drawing_laser`,
`drawing_bucket`, `drawing_picker` and `drawing_lasso` are local 24-unit drawing controls.

`object_align_*`, `distribute_horizontal` and `distribute_vertical` use Excalidraw's
element alignment icons, not text alignment symbols. Source:
[Excalidraw icons.tsx at 9fbeaed54aaad8dc06d32ba176a9bc20fb827109](https://github.com/excalidraw/excalidraw/blob/9fbeaed54aaad8dc06d32ba176a9bc20fb827109/packages/excalidraw/components/icons.tsx).
They retain the original path geometry, 20-unit viewBox, 1.25-unit stroke and
round caps/joins. JSX wrappers and redundant viewBox-sized clipping are removed.
Center/middle map to `CenterHorizontallyIcon`/`CenterVerticallyIcon`.
These upstream-authored designs are MIT licensed; see `EXCALIDRAW_LICENSE`.
The separate `align_*` assets remain the text alignment controls.

`history`, `binding_orbit`, `binding_inside`, `arrow_curved` and `arrow_elbow` are local
designs, not Lucide assets. They use the same 24-unit viewBox and 2-unit stroke.
The binding icons place the anchor on the shape boundary or inside the shape;
path-type icons distinguish a curve from a right-angle connector.
