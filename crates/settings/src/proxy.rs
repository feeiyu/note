use serde::{Deserialize, Serialize};

/// An empty address leaves the HTTP client's environment-based routing untouched.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct ProxySetting(String);

impl ProxySetting {
    pub fn url(&self) -> Option<&str> {
        (!self.0.is_empty()).then_some(self.0.as_str())
    }
}

impl TryFrom<String> for ProxySetting {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let value = value.trim();
        if value.is_empty() {
            return Ok(Self::default());
        }
        let (scheme, address) = value.split_once("://").unwrap_or(("http", value));
        let address = address.strip_suffix('/').unwrap_or(address);
        let scheme = scheme.to_ascii_lowercase();
        let endpoint = format!("{scheme}://{address}");
        // Accept only an endpoint, not credentials or other URL components that
        // could otherwise be saved and shown in the settings window.
        if !matches!(
            scheme.as_str(),
            "http" | "https" | "socks4" | "socks4a" | "socks5" | "socks5h"
        ) || address.contains(['@', '/', '\\', '?', '#'])
            || address.contains(char::is_whitespace)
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
        ] {
            assert!(read(invalid).is_err());
        }
    }
}
