//! Text helpers. Text is UTF-8 in byte slices, except that a lone surrogate,
//! which only YAML escapes and undecodable paths produce, is three bytes like
//! any other code point of its size ("WTF-8").

use crate::unicode;

pub const BOM: &[u8] = "\u{feff}".as_bytes();

/// The code point that starts at `at`, and its length in bytes.
pub fn char_at(text: &[u8], at: usize) -> (u32, usize) {
    let byte = |i: usize| u32::from(text.get(at + i).copied().unwrap_or(0));
    let first = byte(0);
    match first {
        0..0xc0 => (first, 1),
        0xc0..0xe0 => ((first & 0x1f) << 6 | byte(1) & 0x3f, 2),
        0xe0..0xf0 => (
            (first & 0x0f) << 12 | (byte(1) & 0x3f) << 6 | byte(2) & 0x3f,
            3,
        ),
        _ => (
            (first & 0x07) << 18 | (byte(1) & 0x3f) << 12 | (byte(2) & 0x3f) << 6 | byte(3) & 0x3f,
            4,
        ),
    }
}

pub fn chars(text: &[u8]) -> impl Iterator<Item = u32> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        (at < text.len()).then(|| {
            let (c, len) = char_at(text, at);
            at += len;
            c
        })
    })
}

pub fn push_char(out: &mut Vec<u8>, c: u32) {
    let low = |shift: u32| 0x80 | (c >> shift & 0x3f) as u8;
    match c {
        0..0x80 => out.push(c as u8),
        0x80..0x800 => out.extend([0xc0 | (c >> 6) as u8, low(0)]),
        0x800..0x1_0000 => out.extend([0xe0 | (c >> 12) as u8, low(6), low(0)]),
        _ => out.extend([0xf0 | (c >> 18 & 7) as u8, low(12), low(6), low(0)]),
    }
}

/// Length in code points.
pub fn char_count(text: &[u8]) -> usize {
    text.iter().filter(|&&b| b & 0xc0 != 0x80).count()
}

/// Byte offset of the code point number `n`, or the length if there are fewer.
pub fn char_offset(text: &[u8], n: usize) -> usize {
    let mut starts = (0..text.len()).filter(|&i| text[i] & 0xc0 != 0x80);
    starts.nth(n).unwrap_or(text.len())
}

pub fn find(text: &[u8], wanted: &[u8]) -> Option<usize> {
    text.windows(wanted.len()).position(|w| w == wanted)
}

/// The place of the first byte from `at` on that is `wanted`, or the length.
///
/// Tests 16 bytes at once, in a way that the compiler can turn into vector code. For
/// that, `wanted` must not branch: it needs `|` and `&` instead of `||` and `&&`.
#[inline(always)]
pub fn find_byte(text: &[u8], mut at: usize, wanted: impl Fn(u8) -> bool) -> usize {
    let (groups, _) = text[at..].as_chunks::<16>();
    for group in groups {
        if group.iter().fold(false, |found, &b| found | wanted(b)) {
            break;
        }
        at += group.len();
    }
    let rest = &text[at..];
    at + rest.iter().position(|&b| wanted(b)).unwrap_or(rest.len())
}

/// How many spaces the text starts with. Tests 8 at once, because lines are often
/// indented by more than that.
#[inline]
pub fn count_spaces(text: &[u8]) -> usize {
    let (groups, _) = text.as_chunks::<8>();
    let count = 8 * groups.iter().take_while(|&g| g == b"        ").count();
    count + text[count..].iter().take_while(|&&b| b == b' ').count()
}

fn is_surrogate(c: u32) -> bool {
    (0xd800..0xe000).contains(&c)
}

/// Python's `str.rstrip()`.
pub fn trim_end(mut text: &[u8]) -> &[u8] {
    while !text.is_empty() {
        let mut start = text.len() - 1;
        while start > 0 && text[start] & 0xc0 == 0x80 {
            start -= 1;
        }
        if !unicode::is_space(char_at(text, start).0) {
            break;
        }
        text = &text[..start];
    }
    text
}

pub fn trim_start(mut text: &[u8]) -> &[u8] {
    while !text.is_empty() {
        let (c, len) = char_at(text, 0);
        if !unicode::is_space(c) {
            break;
        }
        text = &text[len..];
    }
    text
}

/// Python's `str.splitlines()`.
pub fn split_lines(text: &[u8]) -> Vec<&[u8]> {
    let mut lines = Vec::new();
    let (mut start, mut at) = (0, 0);
    while at < text.len() {
        let (c, mut len) = char_at(text, at);
        if matches!(c, 0x0a..=0x0d | 0x1c..=0x1e | 0x85 | 0x2028 | 0x2029) {
            lines.push(&text[start..at]);
            if text[at..].starts_with(b"\r\n") {
                len = 2;
            }
            start = at + len;
        }
        at += len;
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// Python's `repr()` of a string.
pub fn repr(text: &[u8]) -> Vec<u8> {
    let quote = if text.contains(&b'\'') && !text.contains(&b'"') {
        b'"'
    } else {
        b'\''
    };
    let mut out = vec![quote];
    for c in chars(text) {
        match c {
            0x0a => out.extend(b"\\n"),
            0x0d => out.extend(b"\\r"),
            0x09 => out.extend(b"\\t"),
            0x5c => out.extend(b"\\\\"),
            _ if c == u32::from(quote) => out.extend([b'\\', quote]),
            _ if !unicode::contains(unicode::UNPRINTABLE, c) => push_char(&mut out, c),
            0..0x100 => out.extend(format!("\\x{c:02x}").bytes()),
            0x100..0x1_0000 => out.extend(format!("\\u{c:04x}").bytes()),
            _ => out.extend(format!("\\U{c:08x}").bytes()),
        }
    }
    out.push(quote);
    out
}

/// Adds text for stdout: U+DC80 to U+DCFF stand for single bytes, and other
/// lone surrogates are written as escapes (D22).
pub fn push_output(out: &mut Vec<u8>, text: &[u8]) {
    push_surrogates(out, text, |out, c| match c {
        0xdc80..=0xdcff => out.push((c - 0xdc00) as u8),
        _ => out.extend(format!("\\u{c:04x}").bytes()),
    });
}

/// Adds text for stderr, where every lone surrogate is an escape (D24).
pub fn push_message(out: &mut Vec<u8>, text: &[u8]) {
    push_surrogates(out, text, |out, c| {
        out.extend(format!("\\u{c:04x}").bytes());
    });
}

fn push_surrogates(out: &mut Vec<u8>, text: &[u8], write: impl Fn(&mut Vec<u8>, u32)) {
    let mut done = 0;
    let mut at = 0;
    loop {
        at = find_byte(text, at, |b| b == 0xed);
        if at == text.len() {
            break;
        }
        let (c, len) = char_at(text, at);
        if is_surrogate(c) {
            out.extend(&text[done..at]);
            write(out, c);
            done = (at + len).min(text.len());
        }
        at = (at + len).min(text.len());
    }
    out.extend(&text[done..]);
}

/// A path or argument as Python's text: bytes that aren't UTF-8 become
/// U+DC80 to U+DCFF.
pub fn from_os(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        out.extend(chunk.valid().as_bytes());
        for &b in chunk.invalid() {
            push_char(&mut out, 0xdc00 + u32::from(b));
        }
    }
    out
}

/// The reverse. `None` if the text can't be a path.
pub fn to_os(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len());
    for c in chars(text) {
        match c {
            0 => return None,
            0xdc80..=0xdcff => out.push((c - 0xdc00) as u8),
            _ if is_surrogate(c) => return None,
            _ => push_char(&mut out, c),
        }
    }
    Some(out)
}

/// The first character that YAML forbids: its position and code. With `fixed`,
/// the ones that are allowed in quotes only (F14) are let through.
pub fn first_forbidden(text: &[u8], fixed: bool) -> Option<(usize, u32)> {
    let is_suspect = |b: u8| {
        let is_space = (b == b'\t') | (b == b'\n') | (b == b'\r');
        (b < 0x20) & !is_space | (b >= 0x7f)
    };
    let mut at = find_byte(text, 0, is_suspect);
    while at < text.len() {
        let is_forbidden = match text[at] {
            0..0x20 => true,
            0x7f => !fixed,
            0xc2 => !fixed && is_quoted_only(&text[at..]),
            0xed => text[at + 1] >= 0xa0,
            0xef => text[at + 1] == 0xbf && text[at + 2] >= 0xbe,
            _ => false,
        };
        if is_forbidden {
            return Some((at, char_at(text, at).0));
        }
        at += 1;
        // Bytes that aren't ASCII come in groups.
        if text.get(at).is_some_and(|&b| b < 0x7f) {
            at = find_byte(text, at, is_suspect);
        }
    }
    None
}

/// Whether the text has characters that fixed mode allows in quotes only.
pub fn has_quoted_only(text: &[u8]) -> bool {
    let is_suspect = |b: u8| (b == 0x7f) | (b == 0xc2);
    let mut at = find_byte(text, 0, is_suspect);
    while at < text.len() && !is_quoted_only(&text[at..]) {
        at = find_byte(text, at + 1, is_suspect);
    }
    at < text.len()
}

/// Whether the text starts with a character of F14: DEL or U+0080 to U+009F,
/// except U+0085.
pub fn is_quoted_only(text: &[u8]) -> bool {
    match text {
        [0x7f, ..] => true,
        [0xc2, next, ..] => (0x80..0xa0).contains(next) && *next != 0x85,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repr_str(text: &str) -> String {
        String::from_utf8(repr(text.as_bytes())).unwrap()
    }

    #[test]
    fn repr_like_python() {
        assert_eq!(repr_str("a"), "'a'");
        assert_eq!(repr_str("it's"), "\"it's\"");
        assert_eq!(repr_str("'\""), "'\\'\"'");
        assert_eq!(repr_str("\\\n\r\t\0\x7f"), r"'\\\n\r\t\x00\x7f'");
        assert_eq!(repr_str("é\u{85}\u{2028}\u{feff}"), r"'é\x85\u2028\ufeff'");
        assert_eq!(repr_str("😀\u{e0001}"), r"'😀\U000e0001'");
        let mut lone = Vec::new();
        push_char(&mut lone, 0xd800);
        assert_eq!(repr(&lone), b"'\\ud800'");
    }

    #[test]
    fn surrogates_in_output() {
        let mut text = b"a".to_vec();
        push_char(&mut text, 0xdc80);
        push_char(&mut text, 0xd800);
        text.extend("\u{d7ff}b".bytes());
        let (mut out, mut message) = (Vec::new(), Vec::new());
        push_output(&mut out, &text);
        push_message(&mut message, &text);
        assert_eq!(out, b"a\x80\\ud800\xed\x9f\xbfb");
        assert_eq!(message, b"a\\udc80\\ud800\xed\x9f\xbfb");
    }

    #[test]
    fn paths_round_trip() {
        let path = b"a\xff\xed\xa0\x80\xc3\xa9";
        let text = from_os(path);
        assert_eq!(char_count(&text), 6);
        assert_eq!(to_os(&text).unwrap(), path);
        assert_eq!(to_os(b"a\0"), None);
        assert_eq!(to_os(b"\xed\xa0\x80"), None);
    }

    #[test]
    fn splits_lines_like_python() {
        let text = "a\r\nb\rc\n\nd\x0be\x1cf\u{85}g\u{2028}h";
        let lines: Vec<_> = split_lines(text.as_bytes())
            .into_iter()
            .map(|l| std::str::from_utf8(l).unwrap())
            .collect();
        assert_eq!(lines, ["a", "b", "c", "", "d", "e", "f", "g", "h"]);
        assert_eq!(split_lines(b""), Vec::<&[u8]>::new());
        assert_eq!(split_lines(b"a\n"), [b"a"]);
    }

    #[test]
    fn trims_unicode_space() {
        assert_eq!(trim_end("a\u{3000}\x1f ".as_bytes()), b"a");
        assert_eq!(trim_end("é".as_bytes()), "é".as_bytes());
        assert_eq!(trim_start("\u{a0} a ".as_bytes()), b"a ");
        assert_eq!(trim_end(b" \n"), b"");
    }

    #[test]
    fn forbidden_characters() {
        let first = |s: &str, fixed| first_forbidden(s.as_bytes(), fixed);
        assert_eq!(first("a\t\n\r\u{85}\u{a0}\u{fffd}😀", false), None);
        assert_eq!(first("é\x07", true), Some((2, 7)));
        assert_eq!(first("a\u{80}", false), Some((1, 0x80)));
        assert_eq!(first("a\u{80}\x7f", true), None);
        assert_eq!(first("\u{fffe}", true), Some((0, 0xfffe)));
        assert_eq!(first("\0", true), Some((0, 0)));
        assert_eq!(first_forbidden(b"\xed\xb3\xbf", false), Some((0, 0xdcff)));
    }
}
