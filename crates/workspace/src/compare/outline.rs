//! The two documents have independent heading trees. Only their positions
//! in the shared list depend on the current diff layout.
use super::*;
use editor::{OutlineHost, OutlineTree};
use gpui::{ScrollStrategy, UniformListScrollHandle};

#[derive(Default)]
struct Side {
    tree: OutlineTree,
    scroll: UniformListScrollHandle,
    active: Option<usize>,
}

pub(super) struct Outline {
    sides: [Side; 2],
    side: usize,
}

impl Default for Outline {
    fn default() -> Self {
        Self {
            sides: Default::default(),
            side: 1,
        }
    }
}

impl Outline {
    pub fn swap(&mut self) {
        self.sides.swap(0, 1);
    }
}

impl OutlineHost for ReadOnlyText {
    fn outline_tree(&mut self) -> &mut OutlineTree {
        &mut self.outline.sides[self.outline.side].tree
    }

    fn outline_heading(&self, index: usize) -> (&language::Heading, Option<&str>) {
        (&self.diff.outlines[self.outline.side][index], None)
    }

    fn open_heading(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        let side = self.outline.side;
        if self.loading {
            return;
        }
        let index = self.diff.outlines[side].partition_point(|heading| heading.line < line);
        let Some(item) = self.index.position(side, line) else {
            return;
        };
        self.navigation = Navigation::Heading(index);
        self.selection.clear();
        self.current = self
            .index
            .changes
            .partition_point(|change| change.start <= item)
            .saturating_sub(1);
        self.scroll_to(item);
        window.focus(&self.focus, cx);
        cx.notify();
    }
}

impl ReadOnlyText {
    pub(super) fn target_item(&self) -> Option<usize> {
        let side = self.outline.side;
        let Navigation::Heading(index) = self.navigation else {
            return None;
        };
        let line = self.diff.outlines[side].get(index)?.line;
        self.index.position(side, line)
    }

    pub(crate) fn outline_panel(&mut self, width: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let theme = theme::theme(cx);
        let side = self.outline.side;
        let next = 1 - side;
        let names = self.names();
        let tooltip = t!(
            "compare.switch_outline",
            target = if next == 0 {
                t!("compare.old")
            } else {
                t!("compare.new")
            },
            file = &names[next],
            current = &names[side]
        );
        let icon = [Icon::OutlineLeft, Icon::OutlineRight][side];
        let switch =
            ui::compact_icon_button("compare-outline-switch", icon, tooltip, false, &theme)
                .invisible()
                .when(!self.single(), |el| {
                    el.group_hover("outline-card", |style| style.visible())
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.outline.side = next;
                    this.navigation = Navigation::FollowScroll;
                    window.focus(&this.focus, cx);
                    cx.notify();
                }));
        let state = &mut self.outline.sides[side];
        state.tree.refresh(&self.diff.outlines[side]);
        let top = self.list.logical_scroll_top().item_ix;
        let active = match self.navigation {
            Navigation::Heading(index) => Some(index),
            _ => self.diff.outlines[side]
                .partition_point(|heading| {
                    self.index
                        .position(side, heading.line)
                        .is_some_and(|item| item <= top)
                })
                .checked_sub(1),
        }
        .and_then(|index| state.tree.visible_position(index));
        if active != state.active {
            state.active = active;
            if let Some(index) = active {
                state.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            }
        }
        state.tree.panel(width, switch, &state.scroll, active, cx)
    }
}
