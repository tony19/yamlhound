//! Python's `int()` and `float()`, and a check for base64.

use crate::resolver::strip_sign;
use crate::scanner::MAX_DIGITS;
use crate::text;
use crate::unicode;

/// Larger numbers are cut to this. Rules only compare numbers with counts, or
/// add a few of them.
const LIMIT: i128 = 10i128.pow(36);

/// Turns Unicode digits and spaces into ASCII, and other characters into `?`.
fn to_ascii(text: &[u8]) -> Vec<u8> {
    let ascii = text::chars(text).map(|c| match unicode::digit(c) {
        Some(digit) => b'0' + digit as u8,
        None if unicode::is_space(c) => b' ',
        None => u8::try_from(c).ok().filter(u8::is_ascii).unwrap_or(b'?'),
    });
    ascii.collect::<Vec<u8>>().trim_ascii().to_vec()
}

/// `int(text, base)`, for text without underscores.
pub fn parse_int(text: &[u8], base: u32) -> Option<i128> {
    let text = to_ascii(text);
    let mut digits = strip_sign(&text);
    let prefix: &[u8] = match base {
        2 => b"0b",
        8 => b"0o",
        16 => b"0x",
        _ => b"",
    };
    if base != 10 && digits.len() >= 2 && digits[..2].eq_ignore_ascii_case(prefix) {
        digits = &digits[2..];
    }
    if digits.is_empty() || base == 10 && digits.len() > MAX_DIGITS {
        return None;
    }
    let value = digits.iter().try_fold(0i128, |n, &b| {
        let digit = char::from(b).to_digit(base)?;
        Some((n * i128::from(base) + i128::from(digit)).min(LIMIT))
    })?;
    Some(if text[0] == b'-' { -value } else { value })
}

/// Adds up `a:b:c` in base 60.
pub fn base60(parts: &[i128]) -> i128 {
    parts
        .iter()
        .fold(0, |n, part| (n * 60 + part).clamp(-LIMIT, LIMIT))
}

/// `float(text)`, for text without underscores.
pub fn parse_float(text: &[u8]) -> Option<f64> {
    String::from_utf8(to_ascii(text)).ok()?.parse().ok()
}

/// Whether Python's `base64.decodebytes` accepts the text.
pub fn is_base64(text: &[u8]) -> bool {
    let mut digits = 0;
    let mut pads = 0;
    for &b in text {
        match b {
            b'=' => pads += 1,
            b'+' | b'/' | b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' => {
                digits = (digits + 1) % 4;
                pads = 0;
            }
            _ if !b.is_ascii() => return false,
            _ => {}
        }
    }
    digits == 0 || digits >= 2 && digits + pads >= 4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ints() {
        for (text, base, value) in [
            ("12", 10, Some(12)),
            (" -5\n", 10, Some(-5)),
            ("٣1", 10, Some(31)),
            ("0o17", 8, Some(15)),
            ("017", 8, Some(15)),
            ("0b11", 2, Some(3)),
            ("fF", 16, Some(255)),
            ("", 10, None),
            ("- 5", 10, None),
            ("--5", 10, None),
            ("8", 8, None),
            ("é", 10, None),
        ] {
            assert_eq!(parse_int(text.as_bytes(), base), value, "{text}");
        }
        let long = "9".repeat(MAX_DIGITS);
        assert_eq!(parse_int(long.as_bytes(), 10), Some(LIMIT));
        assert_eq!(parse_int((long + "9").as_bytes(), 10), None);
        assert_eq!(parse_int("7".repeat(9999).as_bytes(), 8), Some(LIMIT));
        assert_eq!(base60(&[1, 2, 3]), 3723);
    }

    #[test]
    fn base64() {
        for ok in ["", "ab==", "ab=c=", "ab==cd", "abc=", "a b\nc d", "=", "?"] {
            assert!(is_base64(ok.as_bytes()), "{ok}");
        }
        for bad in ["a", "ab", "ab=", "a=b=", "ab==c", "é"] {
            assert!(!is_base64(bad.as_bytes()), "{bad}");
        }
    }
}
