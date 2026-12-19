use gpui::{Pixels, WrapBoundary, WrappedLine, WrappedLineLayout, px};
use std::sync::Arc;
use unicode_linebreak::linebreaks;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy)]
struct Stop {
    byte: usize,
    x: Pixels,
    boundary: WrapBoundary,
}

/// Keep words intact if they fit on a fresh row; otherwise use the remaining
/// space before continuing on the next row. Change only the breaks on the
/// shaped line so paint, selection and hit testing all get the same geometry.
pub(super) fn wrap_prose(line: &mut WrappedLine, width: Pixels) {
    if line.wrap_boundaries.is_empty() && line.unwrapped_layout.width <= width {
        return;
    }
    let shaped = &line.unwrapped_layout;
    let glyphs = shaped.runs.iter().enumerate().flat_map(|(run_ix, run)| {
        run.glyphs
            .iter()
            .enumerate()
            .map(move |(glyph_ix, glyph)| Stop {
                byte: glyph.index,
                x: glyph.position.x,
                boundary: WrapBoundary { run_ix, glyph_ix },
            })
    });
    // A logical byte range is not an interval in a visually reordered run.
    // Leave such lines to the native wrapper.
    if !glyphs.clone().map(|stop| stop.byte).is_sorted() {
        return;
    }
    let mut glyphs = glyphs.peekable();
    let mut word = glyphs.clone();
    let mut wrapped = WrappedLineLayout {
        unwrapped_layout: shaped.clone(),
        wrap_width: Some(width),
        ..Default::default()
    };
    let mut left = px(0.);
    let mut place = |start: Stop, right: Pixels| {
        if right - left > width && start.x > left {
            wrapped.wrap_boundaries.push(start.boundary);
            left = start.x;
        }
    };
    for (end, _) in linebreaks(&line.text) {
        // A trailing separator can hang at the right edge. It still has its
        // source position but mustn't push a word that just fits off the row.
        let ink_end = end - usize::from(line.text[..end].ends_with(' '));
        while glyphs.next_if(|stop| stop.byte < ink_end).is_some() {}
        let right = glyphs.peek().map_or(shaped.width, |stop| stop.x);
        while glyphs.next_if(|stop| stop.byte < end).is_some() {}
        // A line break inside a shaped cluster is not paintable.
        if glyphs.peek().map_or(line.len(), |stop| stop.byte) != end {
            continue;
        }
        let Some(&first) = word.peek() else { break };
        if right - first.x <= width {
            place(first, right);
        } else {
            let mut cluster = first;
            for (offset, _) in line.text[first.byte..ink_end]
                .grapheme_indices(true)
                .skip(1)
            {
                let byte = first.byte + offset;
                while word.next_if(|stop| stop.byte < byte).is_some() {}
                if let Some(&next) = word.peek().filter(|stop| stop.byte == byte) {
                    place(cluster, next.x);
                    cluster = next;
                }
            }
            place(cluster, right);
        }
        word = glyphs.clone();
    }
    if wrapped.wrap_boundaries != line.wrap_boundaries {
        **line = Arc::new(wrapped);
    }
}
