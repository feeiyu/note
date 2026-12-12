//! Shared CSS hex decoding for validation, painting and transparent-fill behavior.
//! Keep the original string in the document; decoding must not rewrite imports.
pub fn parse(value: &str) -> Option<[u8; 4]> {
    if value == "transparent" {
        return Some([0; 4]);
    }
    let hex = value.strip_prefix('#')?;
    if !matches!(hex.len(), 3 | 4 | 6 | 8) || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut rgba = [0, 0, 0, 255];
    if hex.len() <= 4 {
        for (channel, digit) in rgba.iter_mut().zip(hex.bytes()) {
            *channel = (digit as char).to_digit(16)? as u8 * 17;
        }
    } else {
        for (channel, pair) in rgba.iter_mut().zip(hex.as_bytes().as_chunks::<2>().0) {
            *channel = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
        }
    }
    Some(rgba)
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
