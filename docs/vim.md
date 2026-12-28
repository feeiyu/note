# Vim support

Press **F6** in the document to toggle Vim for the current tab. This override
is not persisted. The persistent `vim_mode` setting (default `false`) controls
documents opened afterward. The status bar displays NORMAL, INSERT, REPLACE,
VISUAL, VISUAL LINE, or VISUAL BLOCK.

Normal and Visual use a block cursor sized to the displayed grapheme, with
inverse text like Zed. Insert, Vim-off, and search inputs retain a thin bar.
Document block and bar cursors share the same height and vertical inset.
Empty lines and end-of-line positions use one editor monospace cell
(DejaVu Sans Mono at 14px), independent of prose or heading fonts.
The block uses the original line's glyphs and spacing, including fallback fonts
and contextual punctuation. If several characters form one ligature, the block
covers the shared glyph; blinking changes its color without reshaping it.
In Normal mode, clicking past the text or moving up/down from a longer line
stops on the last visible character of the target screen line. A rendered
inline formula at the end of a prose line is one such character: `l` stays on
the formula. Drag selections and Insert mode can still reach the insertion
point after the last character.
In rendered Markdown, `x` deletes the displayed character under the block cursor;
`X` deletes the preceding one. Counts skip hidden inline markers and stop at the
line or table-cell edge. In source mode the markers are ordinary characters.

| Keys | Action |
| --- | --- |
| `i`, `a`, `I`, `A` | Insert at cursor, after character, first nonblank, end of line |
| `Esc` | Normal mode; leaving Insert steps back one grapheme within the line. In Normal mode, `Esc` reduces multiple cursors to one. |
| Insert `j k` | Normal mode, like `Esc`; configurable with `vim_insert_exit` |
| `v` | Toggle characterwise Visual mode (inclusive, reversible selection) |
| `V` (Shift+V) | Toggle linewise Visual mode, including complete logical lines and their line endings |
| `Ctrl+Q` | Toggle Visual Block. Use `h j k l` or the arrows to select a rectangle. |
| Visual `v`, `V`, `Ctrl+Q`, `o` | Switch selection kind without losing the anchor; repeat the current kind to exit; `o` swaps endpoints |
| `g l` | In Normal mode, select the current word and its next whole-word occurrence. In Visual mode, add the next match; repeat to add more. |
| `g L` | Like `g l`, but add the previous occurrence. |
| `g >` / `g <` | Replace the newest selection with the next / previous occurrence, without changing the older selections. |
| `g a` | Select all occurrences of the current word or Visual selection. The current match stays primary. |
| Visual `I` / `A` | Start Insert before / after each selected range, without replacing it. |
| Visual `g I` / `g A` | Start Insert at the first nonblank character / end of each selected logical line. |
| Normal or characterwise Visual `Tab` / `Shift+Tab` | Jump to the next / previous cell in a rendered table. Keep the Visual anchor, skip covered cells and the delimiter row, and stop at the table boundary without editing. |
| Visual Block `Tab` | In a rendered table, toggle between character and cell rectangles. |
| Normal `Ctrl+M` then `u` | Split the merged cell under the cursor, keeping its text in the top-left cell. |
| `h j k l`, arrows | Logical lines in source mode; visible-line/code-block/table navigation in rendered mode |
| `w b e`, `W B E` | Word start/back/end; uppercase ignores punctuation |
| `0`, `^`, `$` | Start, first nonblank, last character of line |
| `Ctrl+O`, `Ctrl+I` | Go back / forward in the window’s [navigation history](workspace.md). Works in Normal and Visual modes across document tabs. |
| `gg`, `G`, `5gg`, `5G` | First/last/specified document line |
| `f{char}`, `F{char}`, `t{char}`, `T{char}` | Find forward/backward on the current source line, or stop before/after the character |
| `;`, `,` | Repeat the last character find in its original/opposite direction; till repeats skip stationary matches |
| `%`, `50%` | Match nested `()`, `[]`, `{}`; a count from 1 to 100 selects a document percentage |
| `{`, `}`, `(`, `)` | Previous/next paragraph or sentence |
| `/`, `?` | Open forward/backward search; Enter confirms, Esc cancels and restores the original position/selection |
| `n`, `N`, `*`, `#` | Repeat search in its original/opposite direction; search the word under the cursor forward/backward |
| Counts | Repeat motions, e.g. `3w`, `10j` (maximum 100000) |
| Visual `y`, `d` / `x`, `c` | Copy, cut, cut then Insert, using the system clipboard; `x` also cuts complete lines in Visual Line |
| Visual `>` / `<` | Indent / outdent all selected source lines by `tab_size` spaces per count, then return to Normal; also works in Visual Line |
| Normal `d`, `c`, `y` + motion | Operate on a motion: `dw`, `de`, `d$`, `cw`, `yw`, `dj`, `dgg`; counts multiply (`2d3w`) |
| `dd`, `cc`, `yy` | Delete, change, or copy complete logical lines; supports counts |
| `iw` / `aw`, `iW` / `aW` | Inner/around word objects after an operator or in Visual |
| `i"` / `a"`, `i'` / `a'`, `` i` `` / `` a` `` | Quote objects on the current logical line, with escaped quotes |
| `i(` / `a(`, `i[` / `a[`, `i{` / `a{`, `i<` / `a<` | Nested delimiter objects; closing delimiters and `b`/`B` aliases also work |
| `ip` / `ap` | Inner/around paragraph, including complete source lines |
| `o` / `O` | Open an indented line below/above and enter Insert. In a rendered Markdown list, `o` opens a continuation aligned with the current item's text, without another marker or checkbox |
| `x` / `X`, `s` / `S`, `D` / `C` | Delete characters, substitute characters/lines, delete/change to end of line |
| `r{char}`, `R` | Replace characters, or enter Replace mode; Backspace restores replaced text |
| `J` | Join logical lines with whitespace normalization |
| `p` / `P` | Paste after/before, retaining characterwise versus linewise clipboard metadata |
| `u`, `Ctrl+R`, `.` | Undo, redo, repeat the last edit |

In Normal and Visual modes, `Ctrl+O` and `Ctrl+I` take precedence over Open File
and Italic while the document has focus. Insert, Replace and Vim-off keep the
usual shortcuts. On macOS, `Cmd+O` and `Cmd+I` remain available in every mode.
Insert and Replace use the existing input and IME handling. Normal and Visual reject text/IME commits.
Word and document motions use source-buffer boundaries, with destinations mapped
through the editor's rendered-caret handling. Normal and Visual can navigate
between table cells; a cross-cell Visual selection includes intervening Markdown source.
Visual Line selects logical source lines, not soft-wrapped screen rows.
`y` copies the selected range, `d` removes the selected lines, and `c` leaves
an empty insertion line. Linewise changes preserve LF/CRLF line endings.

In a rendered table, press `Ctrl+Q` then `Tab` to select whole cells, or drag
across cells with the mouse. `VISUAL BLOCK · CELL` shows the row and column
counts. `h j k l` and the arrows move one cell per step, skipping merged spans
and stopping at the edges. Counts work; `0` / `$` go to the first / last column,
`gg` / `G` to the first / last row, and `o` swaps the corners. Press `m` to merge,
`s` to split a single merged cell, or `y` to copy the grid for a spreadsheet.
These actions return to Normal. `Ctrl+M` still opens the toolbar. `Tab` returns
to a character block at the active cell; `Esc` or `Ctrl+Q` exits Visual Block.
Characterwise and linewise selections never imply a cell rectangle.

Character-based Visual Block uses logical source rows in both editor views, not soft wraps or
pixel positions. Each grapheme (including a tab) occupies one source column.
Short rows are clipped at end of line and no row slice includes a newline.
`j` / `k` can cross between prose, lists and multiple Markdown tables. Each
table remembers its own column: starting in a cell uses that column; entering
a new table vertically uses its first column. Returning to a table preserves
the same alignment. Within that table, offsets start at each cell's content;
`w` on the last word stops at the last character, not at the pipe.

Prose rows share a text-relative origin. In rendered view column zero is the
first body character, not a list bullet, heading marker, or quote prefix. In
source view these markers are literal. `j` / `k` stop on visible empty lines;
only a paragraph separator rendered as spacing has no caret stop. Source view
keeps every blank line. Table delimiters and rows missing the selected cell
are still skipped. Skipped rows aren't copied or edited.
`I` / `A` insert at the left / right edge of each slice; `c` replaces the slices
together. `y` and `d` copy the rows in document order. At a single Normal caret,
`p` / `P` paste that block across successive rows, padding short lines as needed.

In rendered Markdown, Normal-mode `j` / `k` and `↑` / `↓` skip the code block's
language field. In Insert mode, `↑` / `↓` can enter the field without leaving
Insert. You can also open it explicitly with `Ctrl+Shift+L` or by clicking the
language label.

After `g l`, use `c` to replace all selections, `d` or `x` to delete them,
or `y` to copy them. Use `I` or `A` to add text without replacing the matches:
`g l g l A` appends at the end of up to three occurrences.
`g I` and `g A` work in both Visual and Visual Line, including reversed selections.
In a rendered table, `g I` inserts at the start of the first cell on each selected
row, and `g A` appends to the last cell. Both skip the header delimiter row.
Returning to Normal with `Esc` at the start of a cell leaves the cursor on its
first character. Normal `A` then appends inside the last cell of each cursor's
row, before the closing pipe.
`g l` can match text in different cells, but a match cannot span cell boundaries.

Visual and Insert preserve the cursor set when you return to Normal with
`Esc` (or the configured Insert exit sequence). In Normal, motions, operators,
and commands such as `x`, `r`, `p`, and `.` act on all carets; `v` and `V`
start a selection at each caret. One undo restores the whole parallel Insert
session. Carets that move to the same position merge. See
[Markdown editing](markdown-editing.md) for native shortcuts and rendered-mode
limitations.

Visual `>` and `<` shift complete logical source lines even when only part of
a line is selected. For example, `Vj2>` indents two lines by two levels.
They use the current `tab_size` setting (default 4), leave blank lines unchanged
when indenting, and do not modify the clipboard. Each shift is one undo step;
`.` repeats it on the same number of lines starting at the cursor.
Inside fenced code bodies, `code_indent_style` chooses spaces (the default)
or one literal Tab per level, preserving Markdown quote/list container prefixes.
Unlike structural Tab, these commands do not navigate tables or extend the
selection to unselected Markdown list children.

Operator ranges are evaluated against logical source text, even in rendered
mode; standalone navigation retains the rendered mapping described above.
`cw` on nonblank text changes through the word end without consuming trailing
whitespace. `cc`/`S` retain indentation. An edit plus its subsequent insertion
session is one undo group, shared with native undo/redo shortcuts.

Dot repeat stores the semantic initiating action and relative insert edits,
not keyboard events; this includes committed Unicode input. Motions, yanks,
and failed edits do not replace the last change. A count before `.` overrides
the preceding edit-command count. Clipboard metadata is carried between Note
documents; external plain text ending in a newline is treated as linewise.

Character finds, matching, paragraph/sentence motions and search work with
counts, Visual selections and operators (for example `2df,`, `d%`, `c)`,
`d/word<Enter>`, `cn`). Failed finds/searches do not edit. Character-find history
survives mode changes; `,` and `N` reverse only that invocation, not the saved
direction.

Search reuses the editor toolbar, input/IME, regex engine and highlights.
Typing previews matches asynchronously; Enter resolves against the current
document and returns focus to it. Esc restores the pre-search position and
Visual anchor. Pending operators are discarded if the document or selection
changes externally. Empty Enter reuses the last Vim query. Searches wrap;
`*`/`#` use a literal whole keyword (punctuation falls back to a literal word).
Queries default to case-sensitive Rust regex syntax, not Vim's regex dialect;
the toolbar can change the matching options. A committed search motion uses
cached results, or computes them synchronously when stale so operator edits,
undo grouping and dot replay remain atomic. Dot replay retains the initiating
search query even if a later search changes it.

Paragraph boundaries are empty source lines (whitespace-only lines are not
boundaries), following Zed's motions. Sentences end at `.`, `!`, `?` followed by
optional closing punctuation and whitespace, or at empty source lines.
`%` scans from the cursor to the first bracket on the current source line,
then balances that bracket across the document; strings/comments are not
parsed specially. These motions operate on source text in rendered mode too.

This is not exact Vim compatibility for every count, text-object whitespace
rule, or display-column behavior. In particular,
insert-entry counts (`3i`, `3a`) and repeated open-line counts are not implemented.
Delimiter objects use balanced source characters, not language-specific syntax
trees; they do not exclude delimiters inside strings/comments. Replace-mode
Backspace restores the preceding input commit (which may contain multiple characters).

## Configuring the Insert escape mapping

In **Settings → Editor → Exit Vim Insert mode**, enter a space-separated
sequence such as `j k` (default), `j j`, or `k j`. One to three strokes are
supported, including GPUI modifier notation such as `ctrl-[`. Leave the field
empty to disable it; `Esc` still works. Settings UI changes apply to open
documents immediately. The equivalent `settings.json` entry is:

```json
{
  "vim_insert_exit": "j k"
}
```

These are successive key presses, not a simultaneous chord or the literal
string `jk`. As in Zed, a matching prefix is displayed immediately at the caret
with an underline while GPUI waits up to one second for the next stroke.
For example, pressing `j` immediately shows `j`; pressing `k` completes the
default mapping, removes the preview, and returns to Normal.
A mismatch or timeout commits the prefix as ordinary input exactly once. For example,
`j x` inserts `jx`, and `j j k` inserts one `j` before returning to Normal.
The timeout is GPUI's fixed timeout, not a separate Note setting.

Pending text uses the document's font, alignment and wrapping, including code
and table cells. It is a display-only preview until committed: it does not mark
the document dirty, enter saved text, or add an undo/dot-repeat edit.

The mapping is active only while the document has focus in Insert mode.
Normal/Visual motions, Replace mode, Vim-off editing, search fields, and
active IME composition do not use it. Pasted or committed text is not scanned
for the sequence. Focus changes cancel GPUI's pending sequence.
The action shares `Esc`'s grapheme-aware cursor movement, undo grouping and
dot-repeat behavior.

## Crate boundary

`editor → vim → text`. `vim` has no GPUI, editor, workspace,
clipboard or filesystem integration. Each editor owns its own `Vim` instance.

| Location | Responsibility |
| --- | --- |
| `crates/vim/src/state.rs` | Modes, pending keys/counts, input gating and typed command interpretation |
| `crates/vim/src/motion.rs` | Source-buffer motions and grapheme-aware positions |
| `crates/vim/src/navigation.rs` | Character finds, bracket matching, paragraph/sentence boundaries |
| `crates/vim/src/operation.rs` | Operator ranges, text objects and semantic edit actions |
| `crates/vim/src/visual.rs` | Visual selection operation plans, including linewise LF/CRLF semantics |
| `crates/editor/src/vim.rs` | GPUI key adapter, rendered navigation, clipboard and editing transactions |
| `crates/editor/src/vim_edit.rs` | Edit execution, clipboard kinds, insert sessions and dot replay |
| `crates/editor/src/search.rs` | Shared search UI/engine, Vim previews, confirmation and search motions |

All positions crossing this boundary are Rope character offsets, not byte or
UTF-16 offsets. Commands are executed synchronously against the current document.
The editor commits mode transitions via `set_mode`, which clears pending keys,
counts and the vertical motion goal. The editor retains selection/display
reconciliation, IME handling and its existing unified edit/undo path.
Logical motions remain in Vim; rendered arrows still use the editor's table,
fold and fence mapping.

The architecture references Zed at the same revision as the GPUI dependency:
[`aed37547`](https://github.com/zed-industries/zed/tree/aed37547d8543000494fb69101c05daec5891068/crates/vim/src).
Zed separates `state`, `motion`, normal/visual actions and uses an editor addon
with registered actions and editor-event subscriptions. Note adopts the
separation of responsibilities, not that full integration framework: a typed
command boundary suffices for its single-cursor subset. The additional editing
implementation follows Zed's operator/motion separation, `normal/change.rs`
special handling of `cw`, `object.rs` object ranges, `normal/paste.rs` register
kinds, `replace.rs` replacement history, and `normal/repeat.rs` semantic actions
plus insertions. It is a Note-specific implementation, not a copy of Zed's
editor integration.

Navigation and search also reference that revision's `motion.rs` (find-repeat
direction, stationary till matches, paragraph/sentence boundaries) and
`normal/search.rs` (reuse the editor search UI, retain prior selections and
operators, then apply a search result as a motion).

The Insert escape mapping follows Zed's `insert.rs::NormalBefore` action and
mode-scoped key bindings. It directly reuses the pinned GPUI `key_dispatch.rs`
and `window.rs` sequence matching, replay and timeout handling rather than
implementing another input buffer or deleting already-inserted characters.
Zed's `editor/src/input.rs::observe_pending_input` also displays the buffered
text. Note observes the same GPUI notifications but uses a temporary text layout
instead of buffer edits, keeping pending characters out of persistence and history.

Run `cargo test -p vim` for core semantics, and
`cargo test -p editor vim::tests` for GPUI/Markdown integration.
The GPUI tests cover visual delete, undo, Insert, Normal input gating and
toggling in both rendered and source modes; the redundant Python smoke
script has been removed. See [testing](testing.md).

This is not a full Vim port: marks/jump lists, named/numbered registers, macros,
Ex commands, general custom keymaps, and vimrc are not implemented.
Only the Insert-to-Normal mapping described above is configurable.
