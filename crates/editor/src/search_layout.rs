//! Search toolbar geometry and match controls shared with workspace search.
use gpui::{Div, Stateful};
use ui::{Icon, icon_button};

pub(super) const INPUT_HEIGHT: f32 = 32.;
pub(super) const TEXT_HEIGHT: f32 = 20.;
pub(super) const ACTION_WIDTH: f32 = 256.;
pub(super) const COMPACT_ACTION_WIDTH: f32 = 80.;

#[derive(Clone, Copy)]
pub enum SearchMatchOption {
    Case,
    Word,
    Regex,
}

impl SearchMatchOption {
    pub fn button(self, id: &'static str, selected: bool, theme: &theme::Theme) -> Stateful<Div> {
        let (icon, tooltip) = match self {
            Self::Case => (Icon::CaseSensitive, i18n::t!("search.case")),
            Self::Word => (Icon::WholeWord, i18n::t!("search.word")),
            Self::Regex => (Icon::Regex, i18n::t!("search.regex")),
        };
        icon_button(id, icon, tooltip, selected, false, theme)
    }
}
