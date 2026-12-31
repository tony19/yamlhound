//! The value of a scalar, made from its source text when a rule needs it.

use std::borrow::Cow;

use crate::scanner::{Source, hex};
use crate::text;
use crate::token::{Style, Token};

pub fn value<'a>(token: &Token, src: &Source<'a>) -> Cow<'a, [u8]> {
    let (start, end) = (token.start.at(), token.end.at());
    let quote = usize::from(token.style.is_quoted());
    if token.verbatim {
        return Cow::Borrowed(&src.bytes[start + quote..end - quote]);
    }
    if token.empty {
        return Cow::Borrowed(&[]);
    }
    let decoder = Decoder {
        src,
        at: start + quote,
        end: end - quote,
        out: Vec::with_capacity(end - start),
    };
    Cow::Owned(match token.style {
        Style::Single | Style::Double => decoder.quoted(token.style),
        Style::Literal | Style::Folded => decoder.block(token),
        _ => decoder.plain(),
    })
}

/// Decodes the `%` escapes of a tag.
pub fn unescape_uri(uri: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(uri.len());
    let mut at = 0;
    while at < uri.len() {
        if let [b'%', high, low, ..] = uri[at..] {
            out.push((hex(high) << 4 | hex(low)) as u8);
            at += 3;
        } else {
            out.push(uri[at]);
            at += 1;
        }
    }
    out
}

struct Decoder<'a, 's> {
    src: &'s Source<'a>,
    at: usize,
    end: usize,
    out: Vec<u8>,
}

impl Decoder<'_, '_> {
    fn peek(&self) -> Option<u8> {
        (self.at < self.end).then(|| self.src.byte(self.at))
    }

    fn copy(&mut self, length: usize) {
        self.out.extend(&self.src.bytes[self.at..self.at + length]);
        self.at += length;
    }

    /// Length of the line break here, or 0.
    fn line_break(&self) -> usize {
        if self.at < self.end {
            self.src.line_break(self.at)
        } else {
            0
        }
    }

    /// Takes a line break, and returns what it stands for: a newline, except
    /// for U+2028 and U+2029.
    fn take_break(&mut self) -> &'static [u8] {
        let length = self.line_break();
        let result: &[u8] = match (length, self.src.byte(self.at + 2)) {
            (3, 0xa8) => "\u{2028}".as_bytes(),
            (3, _) => "\u{2029}".as_bytes(),
            _ => b"\n",
        };
        self.at += length;
        result
    }

    fn skip_blanks(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.at += 1;
        }
    }

    /// White space inside a plain or quoted scalar. A single line break counts
    /// as a space, and of several the first is dropped.
    fn fold(&mut self) {
        let start = self.at;
        self.skip_blanks();
        if self.line_break() == 0 {
            self.out.extend(&self.src.bytes[start..self.at]);
            return;
        }
        let first = self.take_break();
        let before = self.out.len();
        if first != b"\n" {
            self.out.extend(first);
        }
        if !self.more_breaks() && self.out.len() == before {
            self.out.push(b' ');
        }
    }

    fn more_breaks(&mut self) -> bool {
        let mut found = false;
        loop {
            self.skip_blanks();
            if self.line_break() == 0 {
                return found;
            }
            let text = self.take_break();
            self.out.extend(text);
            found = true;
        }
    }

    fn plain(mut self) -> Vec<u8> {
        while let Some(byte) = self.peek() {
            if matches!(byte, b' ' | b'\t') || self.line_break() > 0 {
                self.fold();
            } else {
                self.copy(1);
            }
        }
        self.out
    }

    fn quoted(mut self, style: Style) -> Vec<u8> {
        while let Some(byte) = self.peek() {
            match byte {
                b' ' | b'\t' => self.fold(),
                b'\'' if style == Style::Single => {
                    self.out.push(b'\'');
                    self.at += 2;
                }
                b'\\' if style == Style::Double => self.escape(),
                _ if self.line_break() > 0 => self.fold(),
                _ => self.copy(1),
            }
        }
        self.out
    }

    fn escape(&mut self) {
        self.at += 1;
        if self.line_break() > 0 {
            self.take_break();
            self.more_breaks();
            return;
        }
        let byte = self.src.byte(self.at);
        self.at += 1;
        let digits = match byte {
            b'x' => 2,
            b'u' => 4,
            b'U' => 8,
            _ => 0,
        };
        let code = match byte {
            b'0' => 0,
            b'a' => 7,
            b'b' => 8,
            b't' => 9,
            b'n' => 10,
            b'v' => 11,
            b'f' => 12,
            b'r' => 13,
            b'e' => 27,
            b'N' => 0x85,
            b'_' => 0xa0,
            b'L' => 0x2028,
            b'P' => 0x2029,
            b'x' | b'u' | b'U' => {
                let number = &self.src.bytes[self.at..self.at + digits];
                number.iter().fold(0, |code, &d| code << 4 | hex(d))
            }
            other => u32::from(other),
        };
        self.at += digits;
        text::push_char(&mut self.out, code);
    }

    fn block(mut self, token: &Token) -> Vec<u8> {
        let mut chomping = None;
        while self.peek().is_some() && self.line_break() == 0 {
            let byte = self.src.byte(self.at);
            if byte == b' ' || byte == b'\t' || byte == b'#' {
                // A comment may follow, which can have any characters.
                while self.peek().is_some() && self.line_break() == 0 {
                    self.at += 1;
                }
                break;
            }
            if byte == b'+' || byte == b'-' {
                chomping = Some(byte);
            }
            self.at += 1;
        }
        self.take_break();

        let is_blank = |byte: Option<u8>| matches!(byte, Some(b' ' | b'\t'));
        let mut line_break: &[u8] = b"";
        let mut previous_blank = true;
        let mut is_first = true;
        loop {
            let mut breaks: Vec<u8> = Vec::new();
            loop {
                let mut spaces = 0;
                while spaces < token.indent && self.peek() == Some(b' ') {
                    self.at += 1;
                    spaces += 1;
                }
                if self.line_break() == 0 {
                    break;
                }
                breaks.extend(self.take_break());
            }
            if self.peek().is_none() {
                if chomping != Some(b'-') {
                    self.out.extend(line_break);
                }
                if chomping == Some(b'+') {
                    self.out.extend(breaks);
                }
                return self.out;
            }
            let blank = is_blank(self.peek());
            if !is_first {
                let is_folded = token.style == Style::Folded
                    && line_break == b"\n"
                    && !previous_blank
                    && !blank;
                if !is_folded {
                    self.out.extend(line_break);
                } else if breaks.is_empty() {
                    self.out.push(b' ');
                }
            }
            self.out.extend(breaks);
            while self.peek().is_some() && self.line_break() == 0 {
                self.copy(1);
            }
            line_break = if self.line_break() > 0 {
                self.take_break()
            } else {
                b""
            };
            previous_blank = blank;
            is_first = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::Scanner;
    use crate::token::Kind;

    fn scalar(yaml: &str, compat: bool) -> String {
        let bytes = [yaml.as_bytes(), b"\0"].concat();
        let mut scanner = Scanner::new(Source::new(&bytes, compat));
        let mut index = 0;
        loop {
            let token = scanner.token(index).unwrap().unwrap();
            if token.kind == Kind::Scalar {
                let value = value(&token, &scanner.src);
                assert_eq!(value.is_empty(), token.empty, "{yaml:?}");
                return String::from_utf8(value.into_owned()).unwrap();
            }
            index += 1;
        }
    }

    #[track_caller]
    fn check(yaml: &str, expected: &str) {
        for compat in [false, true] {
            assert_eq!(scalar(yaml, compat), expected, "{yaml:?} {compat}");
        }
    }

    #[test]
    fn plain() {
        check("a b  c # x", "a b  c");
        check("a\n  b\n\n\n  c\n", "a b\n\nc");
        check("a \r\n  b\r\r c", "a b\nc");
        assert_eq!(scalar("a\u{2028} b", true), "a\u{2028}b");
        assert_eq!(scalar("a\u{85} b", true), "a b");
        assert_eq!(scalar("a\u{2028} b", false), "a\u{2028} b");
        assert_eq!(scalar("a\tb", false), "a\tb");
    }

    #[test]
    fn quoted() {
        check("''", "");
        check("'it''s \\'", "it's \\");
        check("'a  \n  b\n\n c '", "a b\nc ");
        check(r#""\x41\u00e9\U0001f600\0\N\"\/""#, "Aé😀\0\u{85}\"/");
        check("\"a \\\n  b\\\n\n c\"", "a b\nc");
        check("\"\\\n  \"", "");
        check("\"\n\"", " ");
    }

    #[test]
    fn block() {
        check("|\n a\n  b\n\n", "a\n b\n");
        check("|+\n a\n\n", "a\n\n");
        check("|-\n a\n\n", "a");
        check(">\n a\n b\n\n c\n  d\n e\n", "a b\nc\n d\ne\n");
        check(">\n\n a\n", "\na\n");
        check("|2 # x\n   a", " a");
        check("|\n\n", "");
        check("|+\n\n", "\n");
        assert_eq!(scalar("|\na\n b\n", false), "a\n b\n");
    }

    #[test]
    fn uri() {
        assert_eq!(unescape_uri(b"a%C3%a9%"), "aé%".as_bytes());
    }
}
