//! A dense keystroke on equally spaced carets needs one arithmetic progression,
//! not a vector with a byte mapping for every caret in every keystroke.
use super::{EditSpan, HistoryChange, InputEdit, inverse};

#[derive(Clone)]
pub(super) enum Batch<T = Vec<EditSpan>> {
    Explicit(T),
    Regular(Series),
}

#[derive(Clone, Copy)]
pub(super) struct Series {
    first: EditSpan,
    stride: isize,
    count: usize,
}

impl Series {
    fn detect(edits: &[InputEdit]) -> Option<Self> {
        if edits.len() < 256 {
            return None;
        }
        let first = EditSpan::from(&edits[0]);
        let stride = edits[1].start_byte as isize - first.start_byte as isize;
        let series = Self {
            first,
            stride,
            count: edits.len(),
        };
        edits
            .iter()
            .enumerate()
            .all(|(i, edit)| series.at(i) == EditSpan::from(edit))
            .then_some(series)
    }

    fn at(&self, i: usize) -> EditSpan {
        // Detection may extrapolate past an irregular batch's bounds.
        let offset = self.stride.wrapping_mul(i as isize);
        EditSpan {
            start_byte: self.first.start_byte.wrapping_add_signed(offset),
            old_end_byte: self.first.old_end_byte.wrapping_add_signed(offset),
            new_end_byte: self.first.new_end_byte.wrapping_add_signed(offset),
        }
    }
}

impl Batch {
    pub(super) fn len(&self) -> usize {
        match self {
            Self::Explicit(spans) => spans.len(),
            Self::Regular(series) => series.count,
        }
    }

    fn iter(&self) -> impl Clone + Iterator<Item = EditSpan> + '_ {
        (0..self.len()).map(|i| match self {
            Self::Explicit(spans) => spans[i],
            Self::Regular(series) => series.at(i),
        })
    }

    fn invert(&mut self) {
        let swap = |s: &mut EditSpan| std::mem::swap(&mut s.old_end_byte, &mut s.new_end_byte);
        match self {
            Self::Explicit(spans) => {
                spans.reverse();
                spans.iter_mut().for_each(swap);
            }
            Self::Regular(series) => {
                series.first = series.at(series.count - 1);
                series.stride = -series.stride;
                swap(&mut series.first);
            }
        }
    }
}

impl HistoryChange {
    pub fn spans(&self) -> impl Clone + Iterator<Item = EditSpan> + '_ {
        self.spans
            .is_empty()
            .then(|| EditSpan::from(&self.merged))
            .into_iter()
            .chain(self.spans.iter().flat_map(Batch::iter))
    }

    pub(super) fn append(&mut self, edits: &[InputEdit]) {
        if let Some(series) = Series::detect(edits) {
            self.spans.push(Batch::Regular(series));
        } else if let Some(Batch::Explicit(spans)) = self.spans.last_mut() {
            spans.extend(edits.iter().map(EditSpan::from));
        } else {
            self.spans
                .push(Batch::Explicit(edits.iter().map(EditSpan::from).collect()));
        }
    }

    pub(super) fn invert(&mut self) {
        self.merged = inverse(&self.merged);
        self.spans.reverse();
        self.spans.iter_mut().for_each(Batch::invert);
    }
}
