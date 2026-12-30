# Settings

On macOS, choose **Note → Settings…** in the system menu bar or press **Cmd+,**.
On Linux and Windows, choose **File → Settings** from the title bar menu or press **Ctrl+,**.
Settings opens in a separate 900×750 window; opening it again activates the
existing window. The document window remains visible and editable.
New windows are centered over the document window and kept within its display's
visible bounds. X11 placement is corrected once after mapping because the WM
can override the initial origin; reactivating an existing settings window does
not move it. Native Wayland uses a non-modal floating window to provide the
parent relationship; the compositor has final control of its position.
Press **Esc**, **Ctrl+W** (**Cmd+W** on macOS), or use the window close button
to close settings without closing or changing your documents.

The sidebar (226 logical pixels at default UI sizing, capped in narrow windows)
lists General, Appearance, Editor, Images, Theme typography, and Keyboard Shortcuts.
Settings opens on **General**, with automatic updates, the update source, and the update proxy.
**Editor** starts with the default WYSIWYG mode, Vim options, and document fonts and sizes.
Search matches English and Chinese labels and setting keys (for example `theme`, `vim_mode`, `tab_size`); **Ctrl+F / Cmd+F**
focuses the search field. The right pane contains the user-settings scope,
category title, and rows with descriptions on the left and controls on the right.
When a value differs from its default, a **Reset to default** arrow appears
beside the control. It resets that setting only. In Theme typography it removes
the individual override for the active light or dark variant.

Controls follow the setting's type:

| Control | Interaction |
| --- | --- |
| Switch | Click to toggle default WYSIWYG mode, Vim, cursor effects, card layout, or table borders; Space/Enter also toggles a focused switch |
| Dropdown | The checked option keeps its selected background while other options use a separate hover color. Adjacent highlights have a two-unit gap without reducing the clickable area. |
| Font picker | Search installed fonts by name (case-insensitive), preview each name in its font, and select with the mouse or Up/Down + Enter; Esc dismisses the picker |
| Number | Click the value to edit in place without changing the row layout, press Enter or click outside to save, or Esc to cancel. The −/+ buttons step through supported values without exceeding bounds. Invalid values are not saved. Optional line heights also accept `继承正文` |
| Text | Click to edit, Enter or click outside to save, Esc to cancel; used for the update proxy, Vim Insert escape sequence, and prediction color |

| Setting | Default | Effect |
| --- | --- | --- |
| `auto_update` | `true` | **General → Automatic updates**. Check and download in the background on Stable and Preview. Installing always requires clicking the title bar button. Manual checks still work when disabled. |
| `update_source` | `"auto"` | **General → Update source**. Starting with the next automatic or manual check, `"auto"` checks GitHub and GitCode in parallel for the newest compatible version. Choose `"github"` or `"gitcode"` to use only that source for checks and downloads. [How Note chooses a package](releases.md#in-app-updates) |
| `proxy` | `""` | **General → Update proxy**. Used for both manual and background checks and their package downloads, starting with the next check. Leave blank to keep environment proxy discovery. Examples: `http://127.0.0.1:7890`, `socks5h://localhost:1080`. A bare `host:port` uses HTTP. Supports HTTP, HTTPS, SOCKS4/4a and SOCKS5/5h; `NO_PROXY` exclusions still apply. For HTTP or HTTPS proxy authentication, use `http://username:password@host:port` or `https://username:password@host:port`. Percent-encode reserved characters in credentials (e.g. `@` as `%40`). Credentials are stored in plain text in `settings.json`. |
| `theme_family` | `"One"` | `"One"`, `"Ayu"`, `"Gruvbox"` or a [local theme](themes.md#添加自定义主题) name. Each file in `themes/` beside `settings.json` supplies both light and dark palettes. Restart to discover new or edited files. |
| `theme` | `"light"` | `"dark"`, `"light"` or `"system"` within the selected family. The legacy `"github_markdown"` value is an alias for `"light"`. |
| `ui_font_family` | `".SystemUIFont"` | UI font for custom title bars, tabs, sidebars, menus, search fields and dialogs; installed-font picker and system fallback |
| `ui_font_size` | `13` | Integer 10–24 logical pixels at 100% UI scale. Controls and spacing grow with the font |
| `ui_scale` | `100` | Percentage: 75, 100, 125, 150, 175 or 200. Applies immediately to UI layout, text, icons and hit regions |
| `project_panel.dock` | `"left"` | File panel placement: `"left"` or `"right"` |
| `search_panel.dock` | `"left"` | Find in Files panel placement: `"left"` or `"right"` |
| `project_panel.hide_gitignore` | `false` | JSON-only: hide Git-ignored entries instead of showing them muted |
| `file_scan_exclusions` | Zed-style VCS/OS metadata patterns | JSON-only: omit matching entries entirely; takes precedence over inclusions |
| `file_scan_inclusions` | `[".env*"]` | JSON-only: show matching ignored entries even when `hide_gitignore` is enabled |
| `outline_panel.dock` | `"left"` | Outline placement: `"left"` or `"right"` |
| `drawing_tools_panel.dock` | `"left"` | Excalidraw element properties panel placement: `"left"` or `"right"` |
| `comments_panel.dock` | `"right"` | Comments panel placement: `"left"` or `"right"` |
| `timeline_panel.dock` | `"left"` | [Timeline](local-history.md) panel placement, `"left"` or `"right"` |
| `status_bar_panel_order` | `{}` | JSON-only: [order panel icons on each side](#side-panels-and-status-bar) |
| `source_mode` | `false` | The **是否默认所见即所得** switch is on when this is `false` (rich Markdown), off when `true` (source); applies to documents opened or created afterward |
| `preview_edit` | See [Preview editing](#preview-editing) | Shared triggers and per-type display while editing images, Mermaid, display math and embedded drawings |
| `image_copy_mode` | `"assets"` | **Images → Copy inserted images to**. For both dropped and pasted images, choose `"current"` (document folder), `"assets"` (`./assets`), `"document_assets"` (`./${filename}.assets`) or `"custom"`. |
| `image_uploader` | `"disabled"` | **Images → Image uploader**. Choose `"picgo"` or `"custom"` to enable [manual uploads and publishing](images.md#图床与发布). |
| `picgo_path` | `"picgo"` | PicGo-Core executable. Note adds `upload` and a temporary image path. |
| `image_upload_command` | `""` | Trusted executable with optional quoted arguments. No shell. Configure credentials outside Note. |
| `image_auto_upload` | `false` | Upload newly pasted or dropped images after local insertion. Local files remain available even after undo. |
| `image_custom_path` | `"./assets/${YYYYMMDD}"` | In custom mode, enter an absolute directory or one relative to the Markdown document. `${filename}` is the document name without its final extension; `${YYYYMMDD}` is the local date. The path is retained when switching modes. |
| `markdown_content_width` | `900` | In **Editor → Markdown content width mode**, **Follow window** saves `null` and hides the width row. **Fixed width** shows the width row and saves a maximum of 320–3840 logical pixels; switching from **Follow window** starts at 900. Changes apply immediately in rendered mode; source mode and drawing sticky notes are unchanged |
| `section_number_depth` | `3` | Maximum heading level to number (1–6). Updates the outline and rendered headings of all documents with numbering enabled |
| `sticky_note_markdown` | `true` | Render and edit sticky note labels as Markdown in Note. Turn off for plain text. Stored only in Note's settings, not in drawing files |
| `sticky_note_vim_mode` | `false` | Start each Markdown sticky note edit in Vim Normal mode, independently of `vim_mode`. F6 toggles Vim for the current edit; Ctrl+Enter / Cmd+Enter finishes editing |
| `vim_mode` | `false` | New documents start in Vim Normal mode when enabled; existing documents and their F6 overrides are unchanged |
| `vim_insert_exit` | `"j k"` | Space-separated sequence of 1–3 keystrokes to leave Insert mode, e.g. `"j j"` or `"ctrl-["`; `""` disables it. Applies immediately; prefix text appears immediately while GPUI waits up to one second. See [Vim mapping](vim.md#configuring-the-insert-escape-mapping) |
| `code_indent_style` | `"space"` | Code block indentation: `"space"` inserts `tab_size` spaces, `"tab"` inserts a literal Tab. Applies immediately to Tab, automatic newline indentation and selected-line indentation, including Vim, in rich and source modes. Existing content is not converted; prose, structural list indentation and table navigation are unchanged |
| `tab_size` | `4` | Integer from 1 to 8; spaces per indentation level, including code blocks using `"space"` and Vim Insert mode. Code blocks using `"tab"` insert one Tab per level instead. Tab characters in code display at tab stops of this width; changing the width reflows their display without converting the source |
| `math_prediction.enabled` | `true` | Show local arithmetic ghost text at the caret, including `aa 1 + 10` and `aa 1+10│ aa`. Tab inserts the result, Escape dismisses it. Applies immediately; disabled predictions do not intercept Tab |
| `math_prediction.font_family` | `null` | Follows the current editor font (prose or source mode), including live font changes. Select **Follow editor font / 跟随编辑器字体** to inherit, or specify a font name to override. Existing explicit font names remain overrides |
| `math_prediction.font_size` | `14` | Integer 10–48 logical pixels; changes prediction layout without changing document fonts |
| `math_prediction.color` | `null` | `"#RRGGBB"` or `null` for subtle theme-aware text (enter `auto` in the settings window). Transparent background; inline predictions reserve display space without changing document content |
| `unit_rules` | Built-in storage and time rules, enabled, `best_fit`, 2 decimal places | JSON-only unit rules. Each rule has an `enabled` boolean; disabled rules do not participate in unit recognition or conversion |
| `cursor_blink` | `true` | Applies immediately to editor, find/replace and settings-search carets; disabling cancels blink timers and keeps the focused caret visible |
| `toolbar_shortcut_hints` | `true` | Shows small, muted, transparent shortcut labels at the lower-right of formatting-toolbar icons. Applies immediately; when disabled, hold Alt to show hints temporarily |
| `cursor_animation` | `true` | Applies immediately to editor and find/replace caret movement; disabling stops the current animation and snaps to the actual position |
| `buffer_font_family` | Platform and system language | Font for prose, headings and tables; the picker lists installed fonts |
| `buffer_font_size` | `16` | Integer 10–48, in logical pixels; H1–H6 scale by 2, 1.8, 1.6, 1.4, 1.2 and 1, respectively |
| `code_font_family` | `null` | Font for source, fenced code and inline code, including code in exported PDFs |
| `code_font_size` | `14` | Integer 10–48, for source and fenced code. Inline code uses 90% of the body size or the full heading size |
| `mermaid_font_family` | `null` | Mermaid labels in previews and PDF exports |
| `svg_font_family` | `null` | Default font for SVG images in previews and PDF exports. An explicit family in the SVG takes precedence |
| `pdf_font_family` | `null` | Body and heading font in exported PDFs |
| `theme_overrides` | `{}` | Sparse per-theme color and Markdown geometry overrides; see [theme parameters](themes.md#主题参数与-override) |

Code block indentation preserves existing leading whitespace when continuing a
line; the selected style controls newly added indentation levels. Makefile recipe
auto-indentation still uses the literal Tab required by Make syntax.

On Chinese systems the default body font is PingFang SC on macOS, Microsoft
YaHei on Windows and Noto Sans CJK SC on Linux. Otherwise Note uses the macOS
system font, Segoe UI or Noto Sans, respectively. Saved font names take precedence.

Under **Editor / 编辑器**, the default code font (`null`) uses monospace for
source, code blocks and inline code (Menlo on macOS, Consolas on Windows,
DejaVu Sans Mono on Linux). An explicit code font
applies to all three. Mermaid, SVG and PDF body fonts default to **Follow body
font / 跟随正文字体** (`null`). Choose the first entry to restore each default.

Line heights, block margins,
quote border/text spacing and code padding are theme parameters under **主题排版**. That page
shows the active theme name and writes to `theme_overrides.<theme name>.markdown`,
not global typography settings. Its reset button removes the current theme's
Markdown overrides without resetting fonts, colors or the other theme.
Settings UI edits reflow open documents immediately; manually edited JSON is
loaded at startup and before the next settings UI save (no file watcher).

### Preview editing

Under **Settings → Editor**, choose any combination of the four triggers.
They apply to standalone images, Mermaid diagrams, display math and embedded
drawings or frames in rendered Markdown:

| Key under `preview_edit.triggers` | Default | When enabled |
| --- | --- | --- |
| `caret` | `false` | Moving a single caret onto a preview or clicking it opens its source. Otherwise a single click only selects the preview. |
| `vim_i` | `true` | Press `i` on a selected preview in Vim Normal mode to open its source in Insert mode. |
| `enter` | `true` | Press Enter on a selected preview, with or without Vim, to open its source without inserting a newline. |
| `double_click` | `true` | Double-click a preview to open its source. |

Enter and double-click leave the Vim mode unchanged. From Normal mode, press
`i` after opening the source when you want to enter Insert mode.

Under `preview_edit.modes`, set `image`, `mermaid`, `formula` and `drawing`
independently to `"source_only"` or `"source_above"`. Mermaid defaults to
`"source_only"`; the other three default to `"source_above"` (keep the preview
below the source). The choices apply the next time an element enters editing.
Moving the caret out of the source returns the element to its preview, without
switching the whole document to source mode. Existing `</>` edit buttons still
work even when all four triggers are off.

### Keyboard shortcuts

Open **Settings → Keyboard Shortcuts**. The search box at the top of the page
filters rows by command name, context, or the currently displayed bindings.
Keys can be typed as saved (`ctrl-shift-k`) or with `+` or spaces
(`Ctrl+Shift+K`). The sidebar search can bring a matching query to this page,
but only the search box on the page filters its rows.
Each row is one line: the command, the context the binding applies in, and
the keys aligned to the right. Alternatives are separated by `/`; on Linux and
Windows the `cmd-` twins of `ctrl-` defaults are hidden (and the reverse on
macOS). Custom keys are shown in the accent color. Double-click a row to edit
it; with the row focused, **Enter** or **Space** does the same. The row's keys
column becomes a recorder in place — press up to four keys in sequence, then
**Enter** or the checkmark to save, **Esc** or the cross to cancel, **Backspace**
to drop the last key. While a row is being edited it also offers **Unbind**
(remove the shortcuts for that command) and, for a custom binding, **Restore
defaults**. Other rows show no controls and do not move. Changes apply in all
windows after saving, without restarting.

While recording, when the sequence shares keys or a prefix with another known
binding, a note below the row lists those commands together with the context
each one applies in.
Reuse is allowed because commands can be active in different contexts. GPUI
matches the focused context first; at the same depth user overrides are
installed after defaults. A replacement takes the place of all built-in
variants for that command, including Ctrl and Cmd variants.

Only commands listed on the page are configurable here: settings commands,
Open Folder, File Finder (`workspace.file_finder`), [menu and picker navigation](command-palette.md#列表快捷键)
(`menu.select_next`, `menu.select_previous`, `menu.select_first`, `menu.select_last`,
`menu.confirm`, `menu.cancel`, `menu.select_parent`, `menu.select_child`),
sidebar and panel shortcuts, Back and Forward (including their Vim bindings),
tab-group close commands, the drawing
link command, Markdown find/replace and match navigation, selected formatting and view
commands, and Ctrl/Cmd zoom shortcuts for text documents, whiteboards and media viewers.
The media viewer's single-key controls, text input, Vim modal commands, panel
navigation, and commands not listed remain unchanged. The Vim Insert escape
sequence still has its own setting under **Editor**.

Overrides can also be set in `settings.json`. A missing entry uses the
defaults; `null` unbinds a command. Use space-separated GPUI keystrokes.

| Sidebar command | `key_bindings` key | Default (Ctrl or Cmd) |
| --- | --- | --- |
| Toggle left sidebar | `workspace.toggle_left_dock` | `ctrl-shift-b` |
| Toggle right sidebar | `workspace.toggle_right_dock` | `ctrl-shift-r` |
| Open file panel | `workspace.show_files` | `ctrl-shift-e` |
| Open outline panel (Markdown) | `workspace.show_outline` | `ctrl-shift-o` |
| Open comments panel (Markdown) | `workspace.show_comments` | `ctrl-shift-c` |
| Open timeline panel (Markdown and comparisons) | `workspace.show_timeline` | `ctrl-shift-t` |
| Show element properties (whiteboard) | `drawing.show_tools` | `ctrl-shift-i` |

Toggling a side restores its previous selection when available. Opening a
specific panel never closes it. For example, to change the left sidebar
shortcut alongside other overrides:

```json
{
  "key_bindings": {
    "workspace.toggle_left_dock": "ctrl-k l",
    "editor.bold": "ctrl-k b",
    "editor.italic": null
  }
}
```

Zed's separate Keymap Editor uses a searchable table with command, key,
context, and source information, and a focused recorder that intercepts keys
before normal dispatch (`crates/keymap_editor/src/keymap_editor.rs` and
`ui_components/keystroke_input.rs`). Zed reads context sections from
`keymap.json`, and rebuilds the GPUI keymap from defaults and user bindings
when the file changes (`crates/settings/src/keymap_file.rs` and
`crates/zed/src/zed.rs`). Note uses the same GPUI dispatch and recording
mechanism, but integrates the list into settings search and stores command
overrides in the existing settings file. It does not accept Zed keymap files
or arbitrary action/context definitions.

### Unit-aware arithmetic

Configure `unit_rules` at the top level of `settings.json`. Built-in rules retain
their names, units and sequence definitions; their `enabled`, `output_unit` and
`max_decimal_places` values are configurable. Custom rules may define other units.
Symbols must be unique among enabled rules. Omitting `unit_sequences` from a
custom rule, or setting it to `[]`, makes all its units participate in BestFit.
Coefficients in JSON are numeric relative scales. The storage entry is:

```json
{
  "unit_rules": [
    {
      "name": "storage",
      "builtin": "storage",
      "enabled": true,
      "units": {
        "B": 1,
        "KB": 1000,
        "MB": 1000000,
        "GB": 1000000000,
        "KiB": 1024,
        "MiB": 1048576,
        "GiB": 1073741824
      },
      "unit_sequences": [
        ["B", "KB", "MB", "GB"],
        ["B", "KiB", "MiB", "GiB"]
      ],
      "output_unit": { "mode": "best_fit" },
      "max_decimal_places": 2
    }
  ]
}
```

Coefficients are relative scales within one rule. Units in the same rule can
be mixed; units from different rules cannot. A unitless term in addition or
subtraction uses **the smallest configured unit in that rule**. For example,
with the defaults, the last `1024` in `10MB + 1GB + 1024B + 1024` means 1024 B.
In a custom rule whose smallest unit is KB, a unitless addend means KB instead.
Pure-number expressions retain their existing presentation.

| `output_unit` | Behavior |
| --- | --- |
| `{"mode":"fixed","unit":"MB"}` | Always output in the specified unit, which must belong to this rule |
| `{"mode":"largest_in_expression"}` | Use the largest explicitly occurring unit by coefficient |
| `{"mode":"smallest_in_expression"}` | Use the smallest explicitly occurring unit by coefficient |
| `{"mode":"best_fit"}` | Default: prefer the sequences identified by explicitly occurring units, then choose the largest eligible unit whose converted absolute value is at least 1; use the smallest eligible unit for zero or smaller magnitudes |

`unit_sequences` groups compatible output families without changing their
conversion coefficients. BestFit prefers the most specific evidence: a symbol
belonging to fewer sequences takes precedence over a shared symbol. Thus MB
selects the decimal sequence even if B also occurs, and MiB selects the binary
sequence. If both MB and MiB occur, both sequences participate; B alone also
allows both. The choice is independent of expression and sequence ordering.
Units outside every configured sequence act as individual families.
Fixed, largest-in-expression and smallest-in-expression modes are unchanged.

An empty `unit_sequences` in a custom rule treats all its units as one family.
Custom rules without this field retain that behavior.

Built-in identities are `storage` and `time`; their canonical definitions are
provided by the application. The latter includes ms, s, min, h and d (a fixed
24-hour duration). Old matching presets are adopted without losing output
preferences. Missing built-ins are restored; conflicting custom definitions
are preserved and the newly introduced conflicting built-in starts disabled.
A legacy empty `unit_rules` list becomes disabled built-ins. Use `enabled: false`
to disable a rule without deleting it. A custom rule has `builtin: null`.

Equal-scale aliases are selected by unit-name lexical order, making output
independent of JSON field order. Selection uses the unrounded result.
`max_decimal_places` accepts integers from 0 to 15, defaults to 2, and rounds
only the final displayed/accepted result (halves away from zero).
Trailing decimal zeros and negative zero are removed. Intermediate arithmetic
uses finite floating-point values; this is not an arbitrary-precision calculator.

With the default rule:

| Expression | Ghost result |
| --- | --- |
| `10MB + 1GB + 1024B + 1024` | ` = 1.01GB` |
| `1024B` | ` = 1KiB` |
| `102400B` | ` = 100KiB` |
| `1024KB` | ` = 1.02MB` |
| `1024KiB` | ` = 1MiB` |
| `9MB * 10` | ` = 90MB` |
| `9KB * 1024 * 10` | ` = 92.16MB` |
| `9KB * 1000 * 10` | ` = 90MB` |
| `9KiB * 1024 * 10` | ` = 90MiB` |
| `1GB / 1MB` | ` = 1000` |

A single quantity can receive a conversion suggestion. Units are case-sensitive;
both `1024B` and `1024 B` are accepted. Number literals support decimals, unary
signs and parentheses. Multiplication/division by a scalar preserves the unit;
dividing compatible quantities produces a scalar. Quantity multiplication and
scalar/quantity division are not supported. Invalid expressions, unknown units,
incompatible rules, division by zero and non-finite results produce no suggestion.
Predictions are also suppressed before a continuing operator, unit or equals
sign, including when separated by whitespace. Trailing prose is still supported.

To configure another category, append a rule such as:

```json
{
  "name": "length",
  "units": { "cm": 0.01, "m": 1, "km": 1000 },
  "output_unit": { "mode": "largest_in_expression" },
  "max_decimal_places": 2
}
```

This makes `1m + 25` display ` = 1.25m`. Rule names must be nonempty and unique.
Unit symbols must be unique across rules and contain only letters (Unicode
letters are supported, up to 32 UTF-8 bytes). Each rule needs at least one unit;
coefficients must be finite and positive. Sequences must be nonempty and
distinct, and reference configured units without duplicates within a sequence.
Shared units may belong to multiple sequences. Invalid configurations are rejected
without overwriting the file or replacing the active settings.

### Persistence and migration

Old top-level line-height keys are migrated to One Dark and One Light on load.
Explicit named overrides take precedence; the next successful save removes the
old keys. Invalid settings are never overwritten during migration.

Changes save automatically to `$XDG_CONFIG_HOME/note/settings.json`, or
`~/.config/note/settings.json` when XDG_CONFIG_HOME is unset or relative.
Windows uses `%APPDATA%/note/settings.json`.
Preview uses `note-preview` and Dev (the default for source builds) uses `note-dev` in place of `note`.

```json
{
  "theme_family": "One",
  "theme": "light",
  "ui_font_family": ".SystemUIFont",
  "ui_font_size": 13,
  "ui_scale": 100,
  "project_panel": { "dock": "left" },
  "search_panel": { "dock": "left" },
  "outline_panel": { "dock": "left" },
  "drawing_tools_panel": { "dock": "left" },
  "source_mode": false,
  "vim_mode": false,
  "code_indent_style": "space",
  "tab_size": 4,
  "cursor_blink": true,
  "cursor_animation": true,
  "buffer_font_size": 16,
  "code_font_family": null,
  "code_font_size": 14,
  "mermaid_font_family": null,
  "svg_font_family": null,
  "pdf_font_family": null,
  "theme_overrides": {
    "GitHub Markdown": {
      "markdown": {
        "code_line_height": 22,
        "quote_padding": 8
      }
    }
  }
}
```

## Side panels and status bar

Each side displays at most one panel. Clicking a panel's status-bar icon opens
it, replacing the other panel on that side; clicking the active icon closes it.
Panels on opposite sides can be open together. Each side has its own width
and open/closed state, shared by all panels on that side. Drag the divider
to resize the side. Switching panels keeps the divider in place, and moving
a panel uses the destination side's width. Switching tabs never reopens a
closed side. If the selected panel is unavailable on a tab, an open side
temporarily shows another available panel, if any.

Right-click a panel or its status-bar icon and choose **放在左边** or **放在右边**.
This saves the corresponding `dock` setting and moves its icon to that side of
the status bar. These settings can also be edited in `settings.json`; only
`left` and `right` are accepted. Placement persists in settings; panel visibility
and preferred widths are restored by [session recovery](session-recovery.md).

`status_bar_panel_order` sets the icon order **from left to right** within each
side. It does not change where panels dock. The default orders are:

| Side | Icons, before filtering by dock and document type |
| --- | --- |
| `left` | `project`, `outline`, `drawing_tools`, `comments`, `timeline`, `search` |
| `right` | `project`, `search`, `outline`, `drawing_tools`, `comments`, `timeline` |

For example, to put search first on the left and comments first on the right:

```json
{
  "status_bar_panel_order": {
    "left": ["search"],
    "right": ["comments"]
  }
}
```

Unlisted icons follow in their default order. Unknown names and repeated
occurrences are ignored. Omit a side or use `[]` to keep its default order.
Moving a panel uses the destination side's order.

The single status bar spans the entire window beneath both docks and the
document. It shows the panel buttons, current line/column, total line count,
and Vim mode only when enabled. Indexing, file size, wrap-mode descriptions and
mode-switch hints are no longer displayed there.

Choose **Theme** and **Theme mode** independently under **Settings → Appearance**.
Click **Open themes folder** to create and open the current version's folder, or hover to see its path.
Add your custom theme JSON file there and restart Note to select it. Failed settings changes
show an error rather than taking effect. Invalid files are not overwritten; correct the file
and retry the change. Unknown JSON fields are preserved. External file edits
are loaded at startup and reread before each UI update; there is no live file
watcher. This initial version supports JSON, not JSONC. Missing keys use defaults,
so old two-field configuration files remain compatible. Invalid Tab widths are
reported as errors, not silently clamped or written back.

Typography changes apply to every document when rendered, without reopening
files or altering their content, selections, undo history or Vim modes. Layout
and scrolling measurements are invalidated together. Unavailable font families
use GPUI/system fallback, including glyph fallback for Unicode; a configured
name is retained when opening the same settings on a different machine.
Font names must be nonblank, at most 128 UTF-8 bytes, and contain no control
characters. Invalid sizes/heights are rejected on both load and save.

Document typography and UI sizing are independent. The UI uses a shared scale
`(ui_font_size / 13) × (ui_scale / 100)`, so a 14px UI font at 150% renders
ordinary UI text at 21 logical pixels with proportionally sized controls.
Changing UI sizing does not alter document font sizes, image dimensions, native
display DPI, or native OS dialogs/decorations. It can change the available
document width and therefore cause wrapping, without changing source content.
In-document preview-status labels retain their existing typography.

Settings rows stack vertically when space is limited, long menus scroll and
stay inside the window, and short windows omit redundant section headers.
Use **Ctrl+0 / Cmd+0 inside the settings window** to restore all
three UI preferences. Document typography and other settings are preserved.

## Structure and Zed reference

- `crates/settings`: typed defaults, application-global store, atomic replacement
  of user settings, and error reporting.
- `crates/settings_ui`: independent settings window, singleton
  activation, search/navigation, and open/close actions.
- `crates/ui`: shared rem-based UI units/font setup, window frame, controls and
  platform gestures/placement.
- `crates/workspace`: document ownership and the entry point calling
  `settings_ui::open`; `settings_ui` does not depend on `workspace`.
- Document entities and the active tab stay in their original workspace.

This separation follows Zed's `crates/settings/src/settings_store.rs`.
Window creation/reuse follows `open_settings_editor_with` in
`crates/settings_ui/src/settings_ui.rs`; layout follows `render_nav`,
`render_page`, and `render_settings_item_layout` in that file. The default
900×750 size follows GPUI's `DEFAULT_ADDITIONAL_WINDOW_SIZE`. The Ctrl+, action follows
`assets/keymaps/default-linux.json`. Note does not import Zed's project settings,
extension settings, or its full settings editor.

See [configuration candidate audit](settings-audit.md) for implemented settings
and remaining candidates.

## Validation boundaries

The Rust workspace tests include settings persistence, window lifecycle,
mouse selection, typography geometry, and UI scaling coverage.
Redundant settings/typography/interface Python smoke scripts have been removed
in favor of these GPUI tests. The optional `chrome_theme_smoke.py` probe checks
actual compositor pixels, not application state, and still needs X11/XWayland.
Native window placement and rasterized pixels are not covered by headless
GPUI tests; see [testing](testing.md) for the migration and boundaries.
Windows, macOS, and native Wayland UI behavior have not been validated.

Note retains its pinned upstream GPUI dependencies. The separately investigated
local Zed surface-retry patch is not included in this change or required to
build it; no local Zed checkout or Cargo cache modification is required.
