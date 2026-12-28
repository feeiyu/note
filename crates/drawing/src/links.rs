//! External element links are inert document data until explicitly opened.
use crate::Error;

fn parse(value: &str) -> Result<url::Url, Error> {
    if value.len() > 4096 || value.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(Error::invalid(
            "link",
            "expected a URL of at most 4096 bytes without whitespace",
        ));
    }
    let url = url::Url::parse(value).map_err(|e| Error::invalid("link", e.to_string()))?;
    if !matches!(url.scheme(), "http" | "https" | "mailto") {
        return Err(Error::unsupported(
            "link",
            "only http, https and mailto links can be opened",
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Error::invalid(
            "link",
            "credentials in URLs are not supported",
        ));
    }
    Ok(url)
}

pub fn validate(value: &str) -> Result<(), Error> {
    parse(value).map(|_| ())
}

/// An embed is a web destination, never a mail client or an OS protocol.
/// Require an explicit authority even for URLs a browser could repair.
pub fn web_url(value: &str) -> Result<url::Url, Error> {
    let url = parse(value)?;
    if !matches!(url.scheme(), "http" | "https")
        || !value.split_once("://").is_some_and(|(scheme, authority)| {
            scheme.eq_ignore_ascii_case(url.scheme()) && !authority.starts_with('/')
        })
        || value.contains('\\')
        || url.as_str().len() > 4096
    {
        return Err(Error::unsupported("link", "expected an HTTP(S) web URL"));
    }
    Ok(url)
}

/// The field accepts a bare host for convenience, but saves an explicit scheme.
pub fn normalize(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return Some(String::new());
    }
    let value = if value.contains(':') {
        value.to_owned()
    } else {
        format!("https://{value}")
    };
    let normalized = parse(&value).ok()?.to_string();
    // Canonicalization can expand Unicode into percent-encoded ASCII.
    (normalized.len() <= 4096).then_some(normalized)
}

#[cfg(test)]
mod tests {
    #[test]
    fn normalization_checks_canonical_length_and_preserves_safety_rules() {
        assert_eq!(
            super::normalize(" example.com "),
            Some("https://example.com/".into())
        );
        assert_eq!(super::normalize(" "), Some(String::new()));
        assert_eq!(
            super::normalize("https://example.com/中"),
            Some("https://example.com/%E4%B8%AD".into())
        );
        let expanded = format!("https://example.com/{}", "中".repeat(500));
        assert!(expanded.len() < 4096);
        assert!(super::normalize(&expanded).is_none());
        for invalid in [
            "javascript:alert(1)",
            "https://user:password@example.com",
            "https://example.com/a b",
        ] {
            assert!(super::normalize(invalid).is_none());
        }
    }
}
