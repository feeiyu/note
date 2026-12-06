//! Bounded LZ-String Base64 decoding. Unlike a general decompression helper,
//! this limits both expanded UTF-16 output and dictionary storage while decoding.
use crate::Error;

pub fn decompress(input: &str, maximum: usize) -> Result<String, Error> {
    let invalid = || Error::invalid("compressed-json", "invalid LZ-String Base64");
    let mut symbols = Vec::new();
    let mut padding = false;
    for b in input.bytes().filter(|b| !matches!(b, b'\r' | b'\n')) {
        if b == b'=' {
            padding = true;
            continue;
        }
        if padding {
            return Err(invalid());
        }
        symbols.push(match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(invalid()),
        });
    }
    let mut position = 0usize;
    let mut bits = |count: usize| -> Result<usize, Error> {
        let mut value = 0;
        for shift in 0..count {
            let symbol = symbols.get(position / 6).ok_or_else(invalid)?;
            value |= (((symbol >> (5 - position % 6)) & 1) as usize) << shift;
            position += 1;
        }
        Ok(value)
    };
    let first = match bits(2)? {
        0 => bits(8)? as u16,
        1 => bits(16)? as u16,
        2 => return Ok(String::new()),
        _ => return Err(invalid()),
    };
    // Each entry is a range in the already expanded output, rather than a
    // separately allocated string. Dictionary memory is linear in input size.
    let mut output = vec![first];
    let mut dictionary = vec![(0usize, 0usize); 3];
    dictionary.push((0, 1));
    let mut previous = (0, 1);
    let mut width = 3;
    let mut remaining = 4usize;
    loop {
        let code = bits(width)?;
        if code == 2 {
            let result = String::from_utf16(&output).map_err(|_| invalid())?;
            if result.len() > maximum {
                return Err(Error::limit("decompressed bytes", maximum));
            }
            return Ok(result);
        }
        if output.len() >= maximum {
            return Err(Error::limit("decompressed units", maximum));
        }
        if code < 2 {
            let character = bits(if code == 0 { 8 } else { 16 })? as u16;
            // Store a literal directly in the output, then reference it from
            // the dictionary without an additional allocation.
            dictionary.push((output.len(), 1));
            output.push(character);
            remaining -= 1;
            if remaining == 0 {
                remaining = 1usize << width;
                width += 1;
            }
            let start = output.len() - 1;
            // The previous entry followed by the first new character is
            // contiguous in output (literal included).
            dictionary.push((previous.0, previous.1 + 1));
            previous = (start, 1);
        } else {
            let start = output.len();
            if code == dictionary.len() {
                if previous.1 + 1 > maximum.saturating_sub(start) {
                    return Err(Error::limit("decompressed units", maximum));
                }
                output.extend_from_within(previous.0..previous.0 + previous.1);
                output.push(output[previous.0]);
            } else {
                let &(offset, length) = dictionary.get(code).ok_or_else(invalid)?;
                if length == 0 || length > maximum.saturating_sub(start) {
                    return Err(invalid());
                }
                output.extend_from_within(offset..offset + length);
            }
            dictionary.push((previous.0, previous.1 + 1));
            previous = (start, output.len() - start);
        }
        remaining -= 1;
        if remaining == 0 {
            remaining = 1usize << width;
            width += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interoperates_with_lz_string_and_bounds_expansion() {
        for text in ["", "Hello world!", "中文😀\r\n", &"abc你好😀".repeat(10000)] {
            let encoded = lz_str::compress_to_base64(text);
            assert_eq!(decompress(&encoded, text.len().max(1)).unwrap(), text);
            if text.len() > 1 {
                assert!(decompress(&encoded, 1).is_err());
            }
        }
        // lz-string JavaScript compressToBase64("Hello world!")
        assert_eq!(
            decompress("BIUwNmD2AEDukCcwBMCEQ===", 100).unwrap(),
            "Hello world!"
        );
        assert!(decompress("bad!", 100).is_err());
        assert!(decompress("B", 100).is_err());
    }

    #[test]
    fn varied_unicode_dictionary_growth_matches_reference_codec() {
        let mut random = 7u32;
        for length in [1, 2, 7, 64, 513, 4096] {
            let mut text = String::new();
            for _ in 0..length {
                random = random.wrapping_mul(1664525).wrapping_add(1013904223);
                let code = random % 0x110000;
                text.push(char::from_u32(code).unwrap_or('中'));
            }
            let compressed = lz_str::compress_to_base64(&text);
            let folded = compressed
                .as_bytes()
                .chunks(17)
                .map(|c| std::str::from_utf8(c).unwrap())
                .collect::<Vec<_>>()
                .join("\r\n\r\n");
            assert_eq!(decompress(&folded, text.len()).unwrap(), text);
        }
    }
}
