//! Validate against successive drafts without touching the buffer or its undo stack.
use super::AppliedReplacement;
use imara_diff::{Algorithm, Diff, InternedInput};
use note_comments::Location;
use std::ops::Range;
use text::EditSpan;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewEdit {
    pub old_text: String,
    pub new_text: String,
}

/// Each batch addresses the document produced by the preceding batch.
/// Within one batch byte ranges are disjoint and ordered right to left.
pub(super) struct Plan<'a> {
    pub batches: Vec<Vec<(Range<usize>, &'a str)>>,
    pub target: Location,
    pub patches: Vec<AppliedReplacement>,
}

fn locate(source: &str, old: &str, target: &Location) -> Result<Range<usize>, &'static str> {
    let Some(first_char) = old.chars().next() else {
        return Err("old_text must not be empty");
    };
    if let Location::Attached(range) = target
        && source.get(range.clone()) == Some(old)
    {
        return Ok(range.clone());
    }
    let start = source.find(old).ok_or("old_text not found")?;
    // match_indices would miss overlapping occurrences, e.g. "aa" in "aaa".
    if source[start + first_char.len_utf8()..].contains(old) {
        return Err("ambiguous old_text; include more surrounding text");
    }
    Ok(start..start + old.len())
}

fn diff<'a>(offset: usize, old: &str, new: &'a str) -> Vec<(Range<usize>, &'a str)> {
    if new.is_empty() {
        return vec![(offset..offset + old.len(), new)];
    }
    let mut input = InternedInput::default();
    input.update_before(old.graphemes(true));
    input.update_after(new.graphemes(true));
    let [before, after] = [old, new].map(|text| {
        text.grapheme_indices(true)
            .map(|(i, _)| i)
            .chain([text.len()])
            .collect::<Vec<_>>()
    });
    let mut batch = Vec::new();
    // Avoid quadratic minimal-diff work on a wholesale block rewrite.
    let algorithm = if old.len() + new.len() <= 8192 {
        Algorithm::MyersMinimal
    } else {
        Algorithm::Myers
    };
    for hunk in Diff::compute(algorithm, &input).hunks() {
        let start = offset + before[hunk.before.start as usize];
        let end = offset + before[hunk.before.end as usize];
        let replacement = &new[after[hunk.after.start as usize]..after[hunk.after.end as usize]];
        batch.push((start..end, replacement));
    }
    batch.reverse();
    batch
}

pub(super) fn plan<'a>(
    source: &mut String,
    target: Option<Range<usize>>,
    edits: &'a [ReviewEdit],
) -> Result<Plan<'a>, String> {
    if edits.is_empty() {
        return Err("edits must not be empty".into());
    }
    let mut target = target.map_or(Location::Orphaned, Location::Attached);
    let mut batches = Vec::new();
    let mut patches = Vec::new();
    for (i, ReviewEdit { old_text, new_text }) in edits.iter().enumerate() {
        let range =
            locate(source, old_text, &target).map_err(|error| format!("edits[{i}]: {error}"))?;
        if old_text == new_text {
            continue;
        }
        let batch = diff(range.start, old_text, new_text);
        if matches!(&target, Location::Attached(r) if *r == range) {
            // Explicit quote replacement includes inserted prefixes/suffixes,
            // unlike the normal boundary affinities of unrelated comments.
            target = if new_text.is_empty() {
                Location::Deleted
            } else {
                Location::Attached(range.start..range.start + new_text.len())
            };
        } else {
            for (bytes, inserted) in &batch {
                target.apply(EditSpan {
                    start_byte: bytes.start,
                    old_end_byte: bytes.end,
                    new_end_byte: bytes.start + inserted.len(),
                });
            }
        }
        patches.push(AppliedReplacement {
            range: range.clone(),
            text: new_text.clone(),
        });
        source.replace_range(range, new_text);
        batches.push(batch);
    }
    if patches.is_empty() {
        return Err("edits do not change the document".into());
    }
    if matches!(&target, Location::Attached(r) if r.len() > note_comments::MAX_QUOTE_BYTES) {
        return Err(format!(
            "edited comment range exceeds {} bytes",
            note_comments::MAX_QUOTE_BYTES
        ));
    }
    Ok(Plan {
        batches,
        target,
        patches,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use text::{Buffer, Rope};

    fn edit(old_text: &str, new_text: &str) -> ReviewEdit {
        ReviewEdit {
            old_text: old_text.into(),
            new_text: new_text.into(),
        }
    }

    #[test]
    fn rejects_missing_ambiguous_overlapping_and_empty_matches() {
        let mut draft = "铁铁铁\nabc abc".to_owned();
        for (old, reason) in [
            ("铁铁", "ambiguous"),
            ("abc", "ambiguous"),
            ("Abc", "not found"),
            ("", "empty"),
        ] {
            let error = plan(&mut draft, Some(0..3), &[edit(old, "x")])
                .err()
                .unwrap();
            assert!(error.contains(reason), "{error}");
        }
        assert!(plan(&mut draft, None, &[]).is_err());
        assert!(plan(&mut draft, None, &[edit("abc abc", "abc abc")]).is_err());
    }

    #[test]
    fn prefers_the_live_quote_after_moves_and_explicit_replacements() {
        let mut draft = "a 重 重 **重**".to_owned();
        let target = "a 重 ".len();
        let edits = [
            edit("a 重", "前文 重"),
            edit("重", "**重**"),
            edit("**重**", "新"),
        ];
        let plan = plan(&mut draft, Some(target..target + "重".len()), &edits).unwrap();
        assert_eq!(draft, "前文 重 新 **重**");
        assert_eq!(plan.patches.len(), 3);
        let start = "前文 重 ".len();
        assert_eq!(plan.target, Location::Attached(start..start + "新".len()));
        assert_eq!(plan.batches[2], [(start..start + "**重**".len(), "新")]);
    }

    #[test]
    fn deletion_does_not_migrate_to_another_occurrence() {
        let edits = [edit("same", ""), edit("same", "other")];
        let plan = plan(&mut "same same".to_owned(), Some(5..9), &edits).unwrap();
        assert_eq!(plan.target, Location::Deleted);
        assert_eq!(plan.batches[0], [(5..9, "")]);
        assert_eq!(plan.batches[1].last().unwrap().0.start, 0);
    }

    #[test]
    fn unique_context_preserves_graphemes_and_interior_anchors() {
        let source = "重\r\n重 👩‍💻 e\u{301} 留下 旧";
        let rope = Rope::from_str(source);
        let mut draft = source.to_owned();
        let old = "重 👩‍💻 e\u{301} 留下 旧";
        let new = "重 👨‍💻 e\u{300} 留下 新";
        let start = source.find("留下").unwrap();
        let anchor = start..start + "留下".len();
        let edits = [edit(old, new)];
        let plan = plan(&mut draft, Some(anchor.clone()), &edits).unwrap();
        let mut buffer = Buffer::new(rope.clone());
        assert_eq!(plan.target, Location::Attached(anchor));
        let batch = &plan.batches[0];
        let removed: Vec<_> = batch.iter().map(|(r, _)| &source[r.clone()]).collect();
        assert_eq!(removed, ["旧", "e\u{301}", "👩‍💻"]);
        buffer.replace_batch(
            batch.iter().map(|(bytes, text)| {
                (
                    rope.byte_to_char(bytes.start)..rope.byte_to_char(bytes.end),
                    *text,
                )
            }),
            None,
        );
        assert_eq!(buffer.rope().to_string(), format!("重\r\n{new}"));
    }
}
