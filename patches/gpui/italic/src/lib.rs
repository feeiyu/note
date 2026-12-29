//! Shared contract between the patched GPUI backends and Note's prose layout.
use gpui::{FontId, ShapedGlyph};
use unicode_properties::UnicodeEmoji;

pub const ANGLE: f32 = 14.;

// Allocate two consecutive GPUI IDs per physical face: the selected face
// and its synthetic italic. Both use the same variable weight and refreshed
// fallback chain. The IDs stay small enough for GPUI's dense metrics cache.
pub fn face(index: usize) -> FontId {
    FontId(index * 2)
}

pub fn index(id: FontId) -> usize {
    id.0 / 2
}

pub fn synthetic(id: FontId) -> FontId {
    debug_assert!(!is_synthetic(id));
    FontId(id.0 + 1)
}

pub fn is_synthetic(id: FontId) -> bool {
    cfg!(any(target_os = "linux", target_os = "macos")) && !id.0.is_multiple_of(2)
}

pub fn base(id: FontId) -> FontId {
    face(index(id))
}

pub fn can_slant(text: &str, glyph: &ShapedGlyph) -> bool {
    if glyph.is_emoji || glyph.id.0 == 0 {
        return false;
    }
    // Also protect monochrome emoji. ASCII digits, '*' and '#' can start
    // keycaps, but are ordinary text without the emoji presentation selector.
    let mut chars = text[glyph.index..].chars();
    chars.next().is_some_and(|ch| {
        (ch.is_ascii() || !ch.is_emoji_char()) && chars.next() != Some('\u{fe0f}')
    })
}
