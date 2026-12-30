//! Application identity, fixed at build time. Only release CI opts into updates.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Stable,
    Preview,
    Dev,
}

/// The download preference is independent of the build's fixed release channel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateSource {
    #[default]
    Auto,
    GitHub,
    GitCode,
}

impl Channel {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Preview => "preview",
            Self::Dev => "dev",
        }
    }
}

pub const CHANNEL: Channel = match option_env!("NOTE_RELEASE_CHANNEL") {
    None => Channel::Dev,
    Some(channel) => match channel.as_bytes() {
        b"stable" => Channel::Stable,
        b"preview" => Channel::Preview,
        b"dev" => Channel::Dev,
        _ => panic!("NOTE_RELEASE_CHANNEL must be stable, preview or dev"),
    },
};

pub const APP_NAME: &str = match CHANNEL {
    Channel::Stable => "Note",
    Channel::Preview => "Note Preview",
    Channel::Dev => "Note Dev",
};
/// Command used in CLI hints and copied commands. Preview is installed
/// alongside Stable; using `note` would address the wrong GUI.
pub const CLI_NAME: &str = match CHANNEL {
    Channel::Preview => "note-preview",
    Channel::Stable | Channel::Dev => "note",
};
pub const APP_ID: &str = match CHANNEL {
    Channel::Stable => "com.github.feeiyu.note",
    Channel::Preview => "com.github.feeiyu.note.preview",
    Channel::Dev => "com.github.feeiyu.note.dev",
};
pub const DIRECTORY: &str = match CHANNEL {
    Channel::Stable => "note",
    Channel::Preview => "note-preview",
    Channel::Dev => "note-dev",
};

#[test]
fn identity_matches_build_channel() {
    let channel = option_env!("NOTE_RELEASE_CHANNEL").unwrap_or("dev");
    assert_eq!(CHANNEL.name(), channel);
    let identity = match channel {
        "stable" => ("Note", "note", "com.github.feeiyu.note"),
        "preview" => (
            "Note Preview",
            "note-preview",
            "com.github.feeiyu.note.preview",
        ),
        "dev" => ("Note Dev", "note-dev", "com.github.feeiyu.note.dev"),
        _ => unreachable!(),
    };
    assert_eq!((APP_NAME, DIRECTORY, APP_ID), identity);
}

/// A literal argument for the shell used in copied commands and installed skills.
pub fn shell_argument(value: &str) -> String {
    #[cfg(windows)]
    let escaped = value.replace('\'', "''");
    #[cfg(not(windows))]
    let escaped = value.replace('\'', "'\\''");
    format!("'{escaped}'")
}

pub fn cli_command() -> std::io::Result<String> {
    let path = std::env::current_exe()?;
    let path = path
        .to_str()
        .filter(|s| path.is_absolute() && !s.contains(['\n', '\r']))
        .ok_or_else(|| {
            std::io::Error::other("expected an absolute, single-line UTF-8 Note path")
        })?;
    let invocation = if cfg!(windows) { "& " } else { "" };
    Ok(format!("{invocation}{}", shell_argument(path)))
}

/// A display hint should not turn an otherwise successful request into a failure.
pub fn cli_hint() -> String {
    cli_command().unwrap_or_else(|_| CLI_NAME.into())
}
