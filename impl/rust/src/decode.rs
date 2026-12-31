//! From the bytes of a file to UTF-8 text, choosing the encoding as yamllint does.

use crate::text;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Encoding {
    Utf8,
    /// Without the byte order mark that may come first.
    Utf8Sig,
    /// The byte order mark decides, or else it is little-endian.
    Utf16,
    Utf16Le,
    Utf16Be,
    Utf32,
    Utf32Le,
    Utf32Be,
}

/// Text that ends in the middle because the rest can't be decoded.
#[derive(Debug, PartialEq, Eq)]
pub struct Undecodable {
    pub before: Vec<u8>,
    pub name: &'static str,
}

impl Encoding {
    /// A value of `YAMLLINT_FILE_ENCODING` (D25).
    pub fn from_name(name: &[u8]) -> Option<Self> {
        let name = name.to_ascii_lowercase();
        let name: Vec<u8> = name
            .iter()
            .map(|&b| if b == b'-' { b'_' } else { b })
            .collect();
        Some(match name.as_slice() {
            b"utf_8" | b"utf8" => Self::Utf8,
            b"utf_8_sig" => Self::Utf8Sig,
            b"utf_16" | b"utf16" => Self::Utf16,
            b"utf_16_le" | b"utf_16le" => Self::Utf16Le,
            b"utf_16_be" | b"utf_16be" => Self::Utf16Be,
            b"utf_32" | b"utf32" => Self::Utf32,
            b"utf_32_le" | b"utf_32le" => Self::Utf32Le,
            b"utf_32_be" | b"utf_32be" => Self::Utf32Be,
            _ => return None,
        })
    }

    fn detect(data: &[u8]) -> Self {
        match data {
            [0, 0, 0xfe, 0xff, ..] => Self::Utf32,
            [0, 0, 0, _, ..] => Self::Utf32Be,
            [0xff, 0xfe, 0, 0, ..] => Self::Utf32,
            [_, 0, 0, 0, ..] => Self::Utf32Le,
            [0xfe, 0xff, ..] => Self::Utf16,
            [0, _, ..] => Self::Utf16Be,
            [0xff, 0xfe, ..] => Self::Utf16,
            [_, 0, ..] => Self::Utf16Le,
            [0xef, 0xbb, 0xbf, ..] => Self::Utf8Sig,
            _ => Self::Utf8,
        }
    }
}

pub fn decode(data: Vec<u8>, encoding: Option<Encoding>) -> Result<Vec<u8>, Undecodable> {
    let encoding = encoding.unwrap_or_else(|| Encoding::detect(&data));
    match encoding {
        Encoding::Utf8 => utf8(data),
        Encoding::Utf8Sig => match data.strip_prefix(text::BOM) {
            Some(rest) => utf8(rest.to_vec()),
            None => utf8(data),
        },
        Encoding::Utf16 => match data.as_slice() {
            [0xfe, 0xff, rest @ ..] => utf16(rest, u16::from_be_bytes),
            [0xff, 0xfe, rest @ ..] => utf16(rest, u16::from_le_bytes),
            rest => utf16(rest, u16::from_le_bytes),
        },
        Encoding::Utf16Le => utf16(&data, u16::from_le_bytes),
        Encoding::Utf16Be => utf16(&data, u16::from_be_bytes),
        Encoding::Utf32 => match data.as_slice() {
            [0, 0, 0xfe, 0xff, rest @ ..] => utf32(rest, u32::from_be_bytes),
            [0xff, 0xfe, 0, 0, rest @ ..] => utf32(rest, u32::from_le_bytes),
            rest => utf32(rest, u32::from_le_bytes),
        },
        Encoding::Utf32Le => utf32(&data, u32::from_le_bytes),
        Encoding::Utf32Be => utf32(&data, u32::from_be_bytes),
    }
}

fn utf8(mut data: Vec<u8>) -> Result<Vec<u8>, Undecodable> {
    match std::str::from_utf8(&data) {
        Ok(_) => Ok(data),
        Err(e) => {
            data.truncate(e.valid_up_to());
            Err(Undecodable {
                before: data,
                name: "UTF-8",
            })
        }
    }
}

fn utf16(data: &[u8], unit: fn([u8; 2]) -> u16) -> Result<Vec<u8>, Undecodable> {
    let (pairs, rest) = data.as_chunks::<2>();
    let mut out = Vec::with_capacity(data.len());
    for c in char::decode_utf16(pairs.iter().map(|&p| unit(p))) {
        match c {
            Ok(c) => text::push_char(&mut out, u32::from(c)),
            Err(_) => return Err(cut(out, "UTF-16")),
        }
    }
    if rest.is_empty() {
        Ok(out)
    } else {
        Err(cut(out, "UTF-16"))
    }
}

fn utf32(data: &[u8], unit: fn([u8; 4]) -> u32) -> Result<Vec<u8>, Undecodable> {
    let (fours, rest) = data.as_chunks::<4>();
    let mut out = Vec::with_capacity(data.len());
    for &four in fours {
        match char::from_u32(unit(four)) {
            Some(c) => text::push_char(&mut out, u32::from(c)),
            None => return Err(cut(out, "UTF-32")),
        }
    }
    if rest.is_empty() {
        Ok(out)
    } else {
        Err(cut(out, "UTF-32"))
    }
}

fn cut(mut before: Vec<u8>, name: &'static str) -> Undecodable {
    if before.starts_with(text::BOM) {
        before.drain(..text::BOM.len());
    }
    Undecodable { before, name }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auto(data: &[u8]) -> Result<String, (String, &'static str)> {
        match decode(data.to_vec(), None) {
            Ok(text) => Ok(String::from_utf8(text).unwrap()),
            Err(e) => Err((String::from_utf8(e.before).unwrap(), e.name)),
        }
    }

    #[test]
    fn detects_encodings() {
        for data in [
            b"a\n".as_slice(),
            b"\xef\xbb\xbfa\n",
            b"\xff\xfea\0\n\0",
            b"\xfe\xff\0a\0\n",
            b"a\0\n\0",
            b"\0a\0\n",
            b"\xff\xfe\0\0a\0\0\0\n\0\0\0",
            b"\0\0\xfe\xff\0\0\0a\0\0\0\n",
            b"a\0\0\0\n\0\0\0",
            b"\0\0\0a\0\0\0\n",
        ] {
            assert_eq!(auto(data).as_deref(), Ok("a\n"), "{data:?}");
        }
        assert_eq!(auto(b"").as_deref(), Ok(""));
        assert_eq!(auto(b"\0").as_deref(), Ok("\0"));
        assert_eq!(auto(b"\xff\xfe=\xd8\0\xde").as_deref(), Ok("😀"));
    }

    #[test]
    fn bad_input() {
        let error = |before: &str, name| Err((before.to_string(), name));
        assert_eq!(auto(b"a\xe2\x80"), error("a", "UTF-8"));
        assert_eq!(auto(b"a\xed\xa0\x80"), error("a", "UTF-8"));
        assert_eq!(auto(b"a\0\0\xdcb\0"), error("a", "UTF-16"));
        assert_eq!(auto(b"a\0\0\xd8"), error("a", "UTF-16"));
        assert_eq!(auto(b"a\0b"), error("a", "UTF-16"));
        assert_eq!(auto(b"a\0\0\0\0\0\x11\0"), error("a", "UTF-32"));
        assert_eq!(auto(b"a\0\0\0b"), error("a", "UTF-32"));
    }

    #[test]
    fn names() {
        assert_eq!(Encoding::from_name(b"UTF-16-le"), Some(Encoding::Utf16Le));
        assert_eq!(Encoding::from_name(b"utf_8-SIG"), Some(Encoding::Utf8Sig));
        for bad in ["", "utf-7", "utf-8 ", "utf8-sig", "utf16le", "latin-1"] {
            assert_eq!(Encoding::from_name(bad.as_bytes()), None, "{bad}");
        }
    }
}
