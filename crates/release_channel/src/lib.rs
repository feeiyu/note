//! Application identity, fixed at build time. Release CI derives the channel from the tag.

pub const IS_PREVIEW: bool = match option_env!("NOTE_RELEASE_CHANNEL") {
    None => false,
    Some(channel) => match channel.as_bytes() {
        b"stable" => false,
        b"preview" => true,
        _ => panic!("NOTE_RELEASE_CHANNEL must be stable or preview"),
    },
};

pub const APP_NAME: &str = if IS_PREVIEW { "Note Preview" } else { "Note" };
pub const APP_ID: &str = if IS_PREVIEW {
    "com.github.feeiyu.note.preview"
} else {
    "com.github.feeiyu.note"
};
pub const DIRECTORY: &str = if IS_PREVIEW { "note-preview" } else { "note" };

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_matches_build_channel() {
        let preview = option_env!("NOTE_RELEASE_CHANNEL") == Some("preview");
        assert_eq!(IS_PREVIEW, preview);
        assert_eq!(APP_NAME, if preview { "Note Preview" } else { "Note" });
        assert_eq!(DIRECTORY, if preview { "note-preview" } else { "note" });
        assert_eq!(
            APP_ID,
            if preview {
                "com.github.feeiyu.note.preview"
            } else {
                "com.github.feeiyu.note"
            }
        );
    }
}
