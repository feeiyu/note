use serde::{Deserialize, Serialize};
use std::fmt;

/// An empty address leaves the HTTP client's environment-based routing untouched.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct ProxySetting(String);

impl ProxySetting {
    pub fn url(&self) -> Option<&str> {
        (!self.0.is_empty()).then_some(self.0.as_str())
    }
}

impl fmt::Display for ProxySetting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some((scheme, address)) = self.0.split_once("://")
            && let Some((_, host)) = address.rsplit_once('@')
        {
            write!(f, "{scheme}://***@{host}")
        } else {
            f.write_str(&self.0)
        }
    }
}

impl fmt::Debug for ProxySetting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl TryFrom<String> for ProxySetting {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let value = value.trim();
        if value.is_empty() {
            return Ok(Self::default());
        }
        let explicit = value.split_once("://");
        let (scheme, address) = explicit.unwrap_or(("http", value));
        let address = address.strip_suffix('/').unwrap_or(address);
        let scheme = scheme.to_ascii_lowercase();
        let endpoint = format!("{scheme}://{address}");
        if let Some((credentials, host)) = address.split_once('@')
            && !(explicit.is_some()
                && matches!(scheme.as_str(), "http" | "https")
                && credentials
                    .split_once(':')
                    .is_some_and(|(user, pass)| !user.is_empty() && !pass.is_empty())
                && !host.contains('@'))
        {
            return Err(i18n::t!("validation.proxy"));
        }
        if !matches!(
            scheme.as_str(),
            "http" | "https" | "socks4" | "socks4a" | "socks5" | "socks5h"
        ) || address.contains(['/', '\\', '?', '#'])
            || address.contains(char::is_whitespace)
            || address.contains(char::is_control)
            || !url::Url::parse(&endpoint).is_ok_and(|url| url.has_host())
        {
            return Err(i18n::t!("validation.proxy"));
        }
        Ok(Self(endpoint))
    }
}

#[cfg(test)]
mod tests {
    use crate::Settings;

    #[test]
    fn proxy_round_trips_and_rejects_non_endpoints() {
        let read =
            |proxy| serde_json::from_value::<Settings>(serde_json::json!({ "proxy": proxy }));
        assert_eq!(Settings::default().proxy.url(), None);
        assert_eq!(read(" ").unwrap().proxy.url(), None);
        for (input, expected) in [
            (" localhost:8080 ", "http://localhost:8080"),
            ("HTTPS://proxy.example/", "https://proxy.example"),
            ("socks5h://[::1]:1080", "socks5h://[::1]:1080"),
            (
                "http://user:pass@127.0.0.1:8080",
                "http://user:pass@127.0.0.1:8080",
            ),
            (
                "HTTPS://user:p%40ss@[::1]:8443/",
                "https://user:p%40ss@[::1]:8443",
            ),
        ] {
            let setting = read(input).unwrap().proxy;
            assert_eq!(setting.url(), Some(expected));
            assert_eq!(serde_json::to_value(setting).unwrap(), expected);
        }
        for invalid in [
            "ftp://host",
            "https://",
            "host:99999",
            "http://a b",
            "host/path",
            "user:pass@host",
            "socks5://user:pass@host",
            "http://user@host",
            "http://user:pass@",
            "https://user:pass@host/path",
            "https://user:pass@host?query",
            "https://user:pass@host#fragment",
            "https://user:p@ss@host",
        ] {
            assert!(read(invalid).is_err());
        }
    }

    #[test]
    fn formatted_proxy_hides_credentials() {
        let proxy = super::ProxySetting::try_from("http://user:pass@host:8080".to_owned()).unwrap();
        assert_eq!(proxy.to_string(), "http://***@host:8080");
        assert_eq!(format!("{proxy:?}"), "http://***@host:8080");
    }
}
