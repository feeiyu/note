//! Shared CSS decoding for validation, painting and transparent-fill behavior.
//! Keep the original string in the document; decoding must not rewrite imports.
pub fn parse(value: &str) -> Option<[u8; 4]> {
    let value = value.trim();
    if value.eq_ignore_ascii_case("rebeccapurple") {
        return Some([102, 51, 153, 255]);
    }
    // svgtypes accepts percentage RGB channels, but only decimal RGB alpha.
    if let Some((function, args)) = value.split_once('(')
        && (function.eq_ignore_ascii_case("rgb") || function.eq_ignore_ascii_case("rgba"))
        && let Some(body) = args
            .strip_suffix(')')
            .map(str::trim_end)
            .and_then(|s| s.strip_suffix('%'))
        && let Some(i) = body.rfind([',', '/'])
        && (body.as_bytes()[i] == b'/' || body.matches(',').count() == 3)
    {
        let alpha = body[i + 1..].trim().parse::<f64>().ok()?;
        if !alpha.is_finite() {
            return None;
        }
        let mut color = format!("rgb({})", &body[..i])
            .parse::<svgtypes::Color>()
            .ok()?;
        color.alpha = (alpha / 100. * 255.).round() as u8;
        return Some([color.red, color.green, color.blue, color.alpha]);
    }
    let color = value.parse::<svgtypes::Color>().ok()?;
    Some([color.red, color.green, color.blue, color.alpha])
}

pub fn is_transparent(value: &str) -> bool {
    parse(value).is_some_and(|rgba| rgba[3] == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn css_hex_channels_and_alpha() {
        for (value, expected) in [
            ("transparent", [0, 0, 0, 0]),
            ("rgb(255, 0, 0)", [255, 0, 0, 255]),
            ("rgba(12, 34, 56, 0.5)", [12, 34, 56, 128]),
            ("hsl(120, 100%, 50%)", [0, 255, 0, 255]),
            ("hsla(240, 100%, 50%, 0)", [0, 0, 255, 0]),
            ("steelblue", [70, 130, 180, 255]),
            ("rebeccapurple", [102, 51, 153, 255]),
            ("rgb(100% 0% 0% / 50%)", [255, 0, 0, 128]),
            ("#AbC", [170, 187, 204, 255]),
            ("#AbC8", [170, 187, 204, 136]),
            ("#123456", [18, 52, 86, 255]),
            ("#12345680", [18, 52, 86, 128]),
            ("#fff0", [255, 255, 255, 0]),
            ("#ffffff00", [255, 255, 255, 0]),
        ] {
            assert_eq!(parse(value), Some(expected), "{value}");
            assert_eq!(is_transparent(value), expected[3] == 0, "{value}");
        }
        for value in [
            "",
            "#12",
            "#12345",
            "#1234567",
            "#123456789",
            "#ggg0",
            "1234",
            "#你好",
        ] {
            assert_eq!(parse(value), None, "{value}");
            assert!(!is_transparent(value));
        }
    }
}
