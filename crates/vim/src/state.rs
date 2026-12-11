use crate::{EditAction, Motion, Object, Operator, Target, line_bounds};
use std::ops::Range;
use text::Rope;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Insert,
    Replace,
    Visual,
    VisualLine,
    VisualBlock,
}

impl Mode {
    pub fn is_visual(self) -> bool {
        matches!(self, Self::Visual | Self::VisualLine | Self::VisualBlock)
    }
}

/// Normalized host key. Named keys use lowercase (`escape`, `left`, `f6`).
/// `shortcut` means Control, Alt or the platform command modifier.
pub struct Key<'a> {
    pub key: &'a str,
    pub shift: bool,
    pub shortcut: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertPosition {
    Cursor,
    After,
    First,
    End,
}

impl InsertPosition {
    pub fn destination(self, rope: &Rope, cursor: usize) -> usize {
        match self {
            Self::Cursor => cursor,
            Self::After => text::grapheme_boundary(rope, cursor, true)
                .min(line_bounds(rope, rope.char_to_line(cursor)).end),
            Self::First => Motion::First.destination(rope, cursor, 1, &mut None),
            Self::End => line_bounds(rope, rope.char_to_line(cursor)).end,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchKind {
    Prompt,
    Word,
    Repeat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Occurrences {
    Add { backward: bool },
    Skip { backward: bool },
    All,
}

/// Intent to execute synchronously against the current document.
/// Mode commands are committed by the host through `Vim::set_mode`, allowing
/// it to reconcile selections and display positions using the previous mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    PassThrough,
    Consumed,
    SetMode(Option<Mode>),
    Escape,
    Move {
        motion: Motion,
        count: usize,
    },
    SwapEnds,
    Operate(Operator),
    Insert(InsertPosition),
    SelectOccurrences {
        action: Occurrences,
        count: Option<usize>,
    },
    InsertOnSelectedLines(InsertPosition),
    Edit {
        action: EditAction,
        count: usize,
    },
    SelectObject {
        object: Object,
        around: bool,
        count: usize,
    },
    Undo {
        redo: bool,
        count: usize,
    },
    Repeat {
        count: Option<usize>,
    },
    Search {
        kind: SearchKind,
        /// For Repeat, reverse the last search direction.
        backward: bool,
        count: usize,
        operator: Option<Operator>,
    },
}

#[derive(Default)]
pub struct Vim {
    mode: Option<Mode>,
    count: usize,
    pending_g: bool,
    operator: Option<(Operator, usize)>,
    object: Option<bool>,
    replace: Option<usize>,
    find: Option<(bool, bool)>,
    last_find: Option<Motion>,
}

impl Vim {
    pub fn mode(&self) -> Option<Mode> {
        self.mode
    }

    /// All mode transitions clear pending keys and counts. Motion goals
    /// belong to the host's individual carets.
    pub fn set_mode(&mut self, mode: Option<Mode>) {
        *self = Self {
            mode,
            last_find: self.last_find,
            ..Self::default()
        };
    }

    pub fn is_visual(&self) -> bool {
        self.mode.is_some_and(Mode::is_visual)
    }

    pub fn selection(&self, rope: &Rope, anchor: usize, cursor: usize) -> Option<Range<usize>> {
        match self.mode? {
            // Each block row is a separate selection. An empty slice at
            // the end of a short row must never select its line ending.
            Mode::VisualBlock => {
                let end = cursor.max(anchor);
                let eol = line_bounds(rope, rope.char_to_line(end)).end;
                Some(anchor.min(cursor)..text::grapheme_boundary(rope, end, true).min(eol))
            }
            Mode::Visual => {
                Some(anchor.min(cursor)..text::grapheme_boundary(rope, anchor.max(cursor), true))
            }
            Mode::VisualLine => {
                let first = rope.char_to_line(anchor.min(cursor));
                let last = rope.char_to_line(anchor.max(cursor));
                Some(rope.line_to_char(first)..rope.line_to_char(last + 1))
            }
            _ => None,
        }
    }

    pub fn accepts_text(&self) -> bool {
        matches!(self.mode, None | Some(Mode::Insert | Mode::Replace))
    }

    pub fn label(&self) -> &'static str {
        match self.mode {
            None => "Vim OFF (F6)",
            Some(Mode::Normal) => "NORMAL (F6)",
            Some(Mode::Insert) => "INSERT (F6)",
            Some(Mode::Replace) => "REPLACE (F6)",
            Some(Mode::Visual) => "VISUAL (F6)",
            Some(Mode::VisualLine) => "VISUAL LINE (F6)",
            Some(Mode::VisualBlock) => "VISUAL BLOCK (F6)",
        }
    }

    pub fn key(&mut self, key: Key<'_>) -> Command {
        if key.key == "f6" {
            return Command::SetMode(if self.mode.is_some() {
                None
            } else {
                Some(Mode::Normal)
            });
        }
        let Some(mode) = self.mode else {
            return Command::PassThrough;
        };
        if key.key == "escape" {
            return Command::Escape;
        }
        if matches!(mode, Mode::Insert | Mode::Replace) {
            return Command::PassThrough;
        }
        if key.shortcut {
            self.count = 0;
            self.pending_g = false;
            self.operator = None;
            self.object = None;
            self.replace = None;
            self.find = None;
            return Command::PassThrough;
        }
        let shifted = if key.shift {
            key.key.to_uppercase()
        } else {
            key.key.to_owned()
        };
        let key = shifted.as_str();
        if let Some((backward, till)) = self.find.take() {
            let mut chars = if key == "space" { " " } else { key }.chars();
            if let Some(character) = chars.next()
                && chars.next().is_none()
            {
                let motion = Motion::Find {
                    character,
                    backward,
                    till,
                    repeat: false,
                };
                self.last_find = Some(motion);
                let count = std::mem::take(&mut self.count).max(1);
                return self.motion_command(motion, count);
            }
            self.count = 0;
            self.operator = None;
            return Command::Consumed;
        }
        if let Some(count) = self.replace.take() {
            let mut chars = key.chars();
            return if let Some(ch) = chars.next()
                && chars.next().is_none()
            {
                Command::Edit {
                    action: EditAction::Replace(ch),
                    count,
                }
            } else {
                Command::Consumed
            };
        }
        if let Some(around) = self.object.take() {
            let count = std::mem::take(&mut self.count).max(1);
            let operator = self.operator.take();
            return if let Some(object) = Object::from_key(key) {
                if let Some((operator, prefix)) = operator {
                    Command::Edit {
                        action: EditAction::Operator {
                            operator,
                            target: Target::Object { object, around },
                        },
                        count: prefix.saturating_mul(count).min(100_000),
                    }
                } else {
                    Command::SelectObject {
                        object,
                        around,
                        count,
                    }
                }
            } else {
                Command::Consumed
            };
        }
        if key.len() == 1 && key.as_bytes()[0].is_ascii_digit() && (key != "0" || self.count > 0) {
            self.count = (self.count * 10 + (key.as_bytes()[0] - b'0') as usize).min(100_000);
            return Command::Consumed;
        }
        let count = self.count.max(1);
        let pending_g = std::mem::take(&mut self.pending_g);
        if pending_g && key != "g" {
            let count = (self.count != 0).then_some(count);
            self.count = 0;
            if self.operator.take().is_some() {
                return Command::Consumed;
            }
            return match key {
                "a" | "l" | "L" | ">" | "<" => Command::SelectOccurrences {
                    action: match key {
                        "a" => Occurrences::All,
                        "l" | "L" => Occurrences::Add {
                            backward: key == "L",
                        },
                        _ => Occurrences::Skip {
                            backward: key == "<",
                        },
                    },
                    count,
                },
                "I" if mode.is_visual() => Command::InsertOnSelectedLines(InsertPosition::First),
                "A" if mode.is_visual() => Command::InsertOnSelectedLines(InsertPosition::End),
                _ => Command::Consumed,
            };
        }
        if (self.operator.is_some() || mode.is_visual()) && matches!(key, "i" | "a") {
            self.object = Some(key == "a");
            return Command::Consumed;
        }
        if let Some((operator, prefix)) = self.operator
            && matches!(
                (operator, key),
                (Operator::Delete, "d") | (Operator::Change, "c") | (Operator::Yank, "y")
            )
        {
            self.operator = None;
            self.count = 0;
            return Command::Edit {
                action: EditAction::Operator {
                    operator,
                    target: Target::Lines,
                },
                count: prefix.saturating_mul(count).min(100_000),
            };
        }
        if key == "g" && !pending_g {
            self.pending_g = true;
            return Command::Consumed;
        }
        if !pending_g && matches!(key, "f" | "F" | "t" | "T") {
            self.find = Some((matches!(key, "F" | "T"), matches!(key, "t" | "T")));
            return Command::Consumed;
        }
        if !pending_g && matches!(key, "/" | "?" | "*" | "#" | "n" | "N") {
            let operator = self.operator.take();
            self.count = 0;
            return Command::Search {
                kind: match key {
                    "/" | "?" => SearchKind::Prompt,
                    "*" | "#" => SearchKind::Word,
                    _ => SearchKind::Repeat,
                },
                backward: matches!(key, "?" | "#" | "N"),
                count: operator.map_or(count, |(_, prefix)| {
                    prefix.saturating_mul(count).min(100_000)
                }),
                operator: operator.map(|(operator, _)| operator),
            };
        }
        let motion = match key {
            ";" | "," => self.last_find.map(|motion| {
                let Motion::Find {
                    character,
                    backward,
                    till,
                    ..
                } = motion
                else {
                    unreachable!()
                };
                Motion::Find {
                    character,
                    backward: backward ^ (key == ","),
                    till,
                    repeat: true,
                }
            }),
            "%" => Some(if self.count == 0 {
                Motion::Matching
            } else {
                Motion::Percentage(count)
            }),
            "{" | "}" => Some(Motion::Paragraph {
                backward: key == "{",
            }),
            "(" | ")" => Some(Motion::Sentence {
                backward: key == "(",
            }),
            "h" | "left" => Some(Motion::Left),
            "l" | "right" => Some(Motion::Right),
            "j" | "down" => Some(Motion::Down),
            "k" | "up" => Some(Motion::Up),
            "0" | "home" => Some(Motion::Start),
            "^" => Some(Motion::First),
            "$" | "end" => Some(Motion::End),
            "w" | "W" | "b" | "B" | "e" | "E" => Some(Motion::Word {
                backward: matches!(key, "b" | "B"),
                end: matches!(key, "e" | "E"),
                big: matches!(key, "W" | "B" | "E"),
            }),
            "g" if pending_g => Some(Motion::Line(count - 1)),
            "G" => Some(Motion::Line(if self.count == 0 {
                usize::MAX
            } else {
                count - 1
            })),
            _ => None,
        };
        let explicit_count = (self.count != 0).then_some(count);
        self.count = 0;
        if let Some((operator, prefix)) = self.operator.take() {
            return if let Some(mut motion) = motion {
                let total = prefix.saturating_mul(count).min(100_000);
                if matches!(motion, Motion::Line(_))
                    && (key == "g" || explicit_count.is_some() || prefix > 1)
                {
                    motion = Motion::Line(total - 1);
                }
                Command::Edit {
                    action: EditAction::Operator {
                        operator,
                        target: Target::Motion(motion),
                    },
                    count: total,
                }
            } else {
                Command::Consumed
            };
        }
        if let Some(motion) = motion {
            return Command::Move { motion, count };
        }
        if mode == Mode::Normal {
            let action = match key {
                "d" | "c" | "y" => {
                    let operator = match key {
                        "d" => Operator::Delete,
                        "c" => Operator::Change,
                        _ => Operator::Yank,
                    };
                    self.operator = Some((operator, count));
                    return Command::Consumed;
                }
                "r" => {
                    self.replace = Some(count);
                    return Command::Consumed;
                }
                "u" => return Command::Undo { redo: false, count },
                "." => {
                    return Command::Repeat {
                        count: explicit_count,
                    };
                }
                "o" | "O" => Some(EditAction::Open { above: key == "O" }),
                "R" => Some(EditAction::ReplaceMode),
                "J" => Some(EditAction::Join),
                "p" | "P" => Some(EditAction::Paste { before: key == "P" }),
                "x" | "X" | "s" => Some(EditAction::Operator {
                    operator: if key == "s" {
                        Operator::Change
                    } else {
                        Operator::Delete
                    },
                    target: Target::Characters {
                        backward: key == "X",
                    },
                }),
                "D" | "C" | "S" => Some(EditAction::Operator {
                    operator: if key == "D" {
                        Operator::Delete
                    } else {
                        Operator::Change
                    },
                    target: if key == "S" {
                        Target::Lines
                    } else {
                        Target::Motion(Motion::End)
                    },
                }),
                _ => None,
            };
            if let Some(action) = action {
                return Command::Edit { action, count };
            }
        }
        if mode.is_visual() && matches!(key, "p" | "P") {
            return Command::Edit {
                action: EditAction::Paste { before: key == "P" },
                count,
            };
        }
        match key {
            "v" | "V" => {
                let target = if key == "V" {
                    Mode::VisualLine
                } else {
                    Mode::Visual
                };
                Command::SetMode(Some(if mode == target { Mode::Normal } else { target }))
            }
            "o" if mode.is_visual() => Command::SwapEnds,
            "y" if mode.is_visual() => Command::Operate(Operator::Yank),
            "d" | "x" if mode.is_visual() => Command::Operate(Operator::Delete),
            "c" if mode.is_visual() => Command::Operate(Operator::Change),
            "<" | ">" if mode.is_visual() => Command::Edit {
                action: EditAction::Indent {
                    outdent: key == "<",
                },
                count,
            },
            "i" if mode == Mode::Normal => Command::Insert(InsertPosition::Cursor),
            "a" if mode == Mode::Normal => Command::Insert(InsertPosition::After),
            "I" if mode == Mode::Normal => Command::Insert(InsertPosition::First),
            "A" if mode == Mode::Normal => Command::Insert(InsertPosition::End),
            "I" if mode.is_visual() => Command::Insert(InsertPosition::Cursor),
            "A" if mode.is_visual() => Command::Insert(InsertPosition::After),
            // Unknown normal/visual keys must never become text insertion.
            _ => Command::Consumed,
        }
    }

    fn motion_command(&mut self, motion: Motion, count: usize) -> Command {
        if let Some((operator, prefix)) = self.operator.take() {
            Command::Edit {
                action: EditAction::Operator {
                    operator,
                    target: Target::Motion(motion),
                },
                count: prefix.saturating_mul(count).min(100_000),
            }
        } else {
            Command::Move { motion, count }
        }
    }
}
