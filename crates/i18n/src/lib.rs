//! Embedded interface translations. UI calls `t!` on the application thread;
//! background work can use an explicit Locale without depending on UI state.
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// Format a filesystem path for people, not for subsequent filesystem access.
pub fn display_path(path: impl AsRef<std::path::Path>) -> String {
    let path = path.as_ref().to_string_lossy();
    #[cfg(windows)]
    if let Some(display) = windows_display_path(&path) {
        return display;
    }
    path.into_owned()
}

#[cfg(any(windows, test))]
fn windows_display_path(path: &str) -> Option<String> {
    let rest = path.strip_prefix(r"\\?\")?;
    if let Some(share) = rest.strip_prefix(r"UNC\") {
        return Some(format!(r"\\{share}"));
    }
    // Other namespaces (e.g. Volume{GUID}) have no ordinary drive spelling.
    let bytes = rest.as_bytes();
    (bytes.first()?.is_ascii_alphabetic() && rest.get(1..3) == Some(r":\")).then(|| rest.to_owned())
}

#[test]
fn windows_display_paths_preserve_the_drive_or_network_share() {
    assert_eq!(
        windows_display_path(r"\\?\C:\笔记\a.md").as_deref(),
        Some(r"C:\笔记\a.md")
    );
    assert_eq!(
        windows_display_path(r"\\?\UNC\server\share\a").as_deref(),
        Some(r"\\server\share\a")
    );
    for path in [
        r"C:\a",
        r"\\server\share",
        r"\\?\Volume{abc}\a",
        r"\\.\pipe\name",
    ] {
        assert!(windows_display_path(path).is_none());
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    #[serde(rename = "system")]
    System,
    #[serde(rename = "en")]
    English,
    #[serde(rename = "zh-CN")]
    SimplifiedChinese,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locale {
    English,
    SimplifiedChinese,
}

static SYSTEM_LOCALE: LazyLock<Locale> =
    LazyLock::new(|| Locale::from_system_name(sys_locale::get_locale().as_deref()));
static ENGLISH: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../locales/en.json")).expect("English catalog")
});
static CHINESE: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../locales/zh-CN.json")).expect("Chinese catalog")
});

thread_local! {
    // GPUI renders all application windows on one thread. Thread-local state
    // also prevents independently running UI tests from changing each other's
    // language. Background tasks should return message keys and parameters.
    static CURRENT_LOCALE: Cell<Locale> = Cell::new(Language::System.resolve());
}

/// Publish the language on the application thread after loading or saving settings.
pub fn set_language(language: Language) {
    CURRENT_LOCALE.set(language.resolve());
}

/// Translate a UI message, optionally with named `Display` arguments.
///
/// Without arguments, returns a borrowed static string; with arguments,
/// returns an owned string. Values are evaluated once and are not recursively
/// interpreted as templates.
///
/// ```
/// use i18n::t;
/// let label = t!("welcome.start");
/// let error = std::io::Error::other("disk full");
/// let message = t!("settings.save_failed", error = error);
/// ```
#[macro_export]
macro_rules! t {
    ($key:expr $(,)?) => {
        $crate::__current_locale().text($key)
    };
    ($key:expr, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::__current_locale().format(
            $key,
            &[$((stringify!($name), &::std::format!("{}", $value))),+],
        )
    };
}

/// Implementation detail for macro expansion in downstream crates.
#[doc(hidden)]
pub fn __current_locale() -> Locale {
    CURRENT_LOCALE.get()
}

/// Deferred user-facing message. Safe to create on workers and keep in caches;
/// translation happens only when the UI displays it, using its current locale.
#[derive(Clone, Debug)]
pub enum Message {
    Literal(String),
    Translated {
        key: &'static str,
        arguments: Vec<(&'static str, Message)>,
    },
}

impl Message {
    pub fn new(key: &'static str) -> Self {
        Self::Translated {
            key,
            arguments: Vec::new(),
        }
    }

    pub fn arg(mut self, name: &'static str, value: impl Into<Message>) -> Self {
        if let Self::Translated { arguments, .. } = &mut self {
            arguments.push((name, value.into()));
        }
        self
    }

    pub fn render(&self, locale: Locale) -> String {
        match self {
            Self::Literal(text) => text.clone(),
            Self::Translated { key, arguments } => {
                let values: Vec<_> = arguments
                    .iter()
                    .map(|(name, value)| (*name, value.render(locale)))
                    .collect();
                locale.format(
                    key,
                    &values
                        .iter()
                        .map(|(name, value)| (*name, value.as_str()))
                        .collect::<Vec<_>>(),
                )
            }
        }
    }
}

impl From<String> for Message {
    fn from(value: String) -> Self {
        Self::Literal(value)
    }
}

impl From<&str> for Message {
    fn from(value: &str) -> Self {
        Self::Literal(value.into())
    }
}

impl std::fmt::Display for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.render(__current_locale()))
    }
}

impl std::error::Error for Message {}

impl Language {
    pub fn resolve(self) -> Locale {
        match self {
            Self::System => *SYSTEM_LOCALE,
            Self::English => Locale::English,
            Self::SimplifiedChinese => Locale::SimplifiedChinese,
        }
    }
}

impl Locale {
    /// Unsupported or unavailable system locales fall back to English.
    pub fn from_system_name(name: Option<&str>) -> Self {
        let language = name
            .unwrap_or("")
            .split(['-', '_', '.', '@'])
            .next()
            .unwrap_or("");
        if language.eq_ignore_ascii_case("zh") {
            Self::SimplifiedChinese
        } else {
            Self::English
        }
    }

    pub fn text(self, key: &'static str) -> &'static str {
        let catalog = match self {
            Self::English => &*ENGLISH,
            Self::SimplifiedChinese => &*CHINESE,
        };
        catalog
            .get(key)
            .or_else(|| ENGLISH.get(key))
            .map(String::as_str)
            .unwrap_or(key)
    }

    /// Substitute named arguments once. Parameter contents (paths, errors,
    /// user text) are never interpreted as another translation template.
    pub fn format(self, key: &'static str, arguments: &[(&str, &str)]) -> String {
        let mut rest = self.text(key);
        let mut output = String::new();
        while let Some(start) = rest.find('{') {
            output.push_str(&rest[..start]);
            let Some(end) = rest[start..].find('}').map(|end| start + end) else {
                output.push_str(&rest[start..]);
                return output;
            };
            let name = &rest[start + 1..end];
            if let Some((_, value)) = arguments.iter().find(|(key, _)| *key == name) {
                output.push_str(value);
            } else {
                output.push_str(&rest[start..=end]);
            }
            rest = &rest[end + 1..];
        }
        output.push_str(rest);
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn ui_translation_follows_language_and_is_thread_local() {
        let previous = CURRENT_LOCALE.get();
        set_language(Language::English);
        assert_eq!(t!("welcome.start"), "Get started");
        std::thread::spawn(|| {
            set_language(Language::SimplifiedChinese);
            assert_eq!(t!("welcome.start"), "开始使用");
            assert_eq!(
                t!("settings.save_failed", error = "{path}"),
                "设置保存失败：{path}"
            );
        })
        .join()
        .unwrap();
        assert_eq!(t!("welcome.start"), "Get started");
        set_language(Language::SimplifiedChinese);
        assert_eq!(t!("welcome.start"), "开始使用");
        CURRENT_LOCALE.set(previous);
    }

    fn placeholders(text: &str) -> BTreeSet<&str> {
        let mut names = BTreeSet::new();
        let mut rest = text;
        while let Some((prefix, suffix)) = rest.split_once('{') {
            assert!(!prefix.contains('}'));
            let (name, suffix) = suffix.split_once('}').expect("closed placeholder");
            assert!(
                !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            );
            names.insert(name);
            rest = suffix;
        }
        assert!(!rest.contains('}'));
        names
    }

    #[test]
    fn catalogs_have_identical_keys_and_parameters() {
        assert_eq!(
            ENGLISH.keys().collect::<Vec<_>>(),
            CHINESE.keys().collect::<Vec<_>>()
        );
        for (key, english) in ENGLISH.iter() {
            assert!(!english.is_empty(), "{key}");
            assert!(!CHINESE[key].is_empty(), "{key}");
            assert_eq!(placeholders(english), placeholders(&CHINESE[key]), "{key}");
        }
    }

    #[test]
    fn system_locale_mapping() {
        for name in ["zh-CN", "zh_TW.UTF-8", "ZH-hans", "zh"] {
            assert_eq!(
                Locale::from_system_name(Some(name)),
                Locale::SimplifiedChinese
            );
        }
        for name in [None, Some("en-US"), Some("fr_FR"), Some("C"), Some("")] {
            assert_eq!(Locale::from_system_name(name), Locale::English);
        }
    }

    #[test]
    fn arguments_are_not_recursively_expanded() {
        assert_eq!(
            Locale::English.format("settings.save_failed", &[("error", "{path} 中文")]),
            "Unable to save settings: {path} 中文"
        );
        assert_eq!(Locale::English.text("missing.key"), "missing.key");
    }

    #[test]
    fn language_serialization_is_stable_and_strict() {
        for (language, value) in [
            (Language::System, "\"system\""),
            (Language::English, "\"en\""),
            (Language::SimplifiedChinese, "\"zh-CN\""),
        ] {
            assert_eq!(serde_json::to_string(&language).unwrap(), value);
            assert_eq!(serde_json::from_str::<Language>(value).unwrap(), language);
        }
        assert!(serde_json::from_str::<Language>("\"invalid\"").is_err());
    }
}
