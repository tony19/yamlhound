//! The regular expressions in rule options: the subset of Python's syntax that
//! reference/REGEX.md defines, translated for the regex crate.
//!
//! Python's meaning differs from the crate's in three ways, which are solved by
//! changing the text to search in as well as the pattern:
//! - `$` also matches before a last newline. That newline becomes the byte FF,
//!   which the crate is told is the end of a line, and `$` becomes `(?m:$)`.
//! - `\b` follows Unicode 17 and ignores marks. If a pattern has it, every
//!   character is written between two tags, `w` for a word character and `-` for
//!   others. Then the crate's ASCII `\b` gives the right answer.
//! - Values can have lone surrogates. They are matched as bytes.

use std::borrow::Cow;
use std::fmt::Write;

use regex::bytes::{Regex, RegexBuilder};

use crate::text;
use crate::unicode::{self, DIGIT, WORD};

const MAX_SIZE: u64 = 1000;
const MAX_DEPTH: u32 = 50;
const MAX_CHAR: u32 = 0x10_ffff;
/// Stands for a newline at the very end.
const LAST_NEWLINE: u8 = 0xff;

type Ranges = Vec<(u32, u32)>;

enum Node {
    /// Sequences of which one must match.
    Any(Vec<Vec<Node>>),
    Repeat(Box<Node>, u32, Option<u32>),
    Set(Ranges),
    Start,
    End,
    Boundary,
}

/// The pattern isn't in the subset.
#[derive(Debug, PartialEq, Eq)]
pub struct Unsupported;

type Result<T> = std::result::Result<T, Unsupported>;

#[derive(Clone, Debug)]
pub struct Pattern {
    regex: Regex,
    is_tagged: bool,
}

impl Pattern {
    pub fn new(pattern: &[u8]) -> Result<Self> {
        let mut parser = Parser {
            text: text::chars(pattern).collect(),
            at: 0,
            has_boundary: false,
        };
        let tree = parser.any(0)?;
        if parser.at < parser.text.len() {
            return Err(Unsupported);
        }
        if size(&tree) > MAX_SIZE {
            return Err(Unsupported);
        }

        let is_tagged = parser.has_boundary;
        let mut out = String::new();
        if is_tagged {
            // Only start at whole characters.
            out.push_str(r"\A(?:");
            write_set(&mut out, &[(0, MAX_CHAR)], true);
            out.push_str(")*?");
        }
        write_node(&mut out, &tree, is_tagged);
        let regex = RegexBuilder::new(&out)
            .line_terminator(LAST_NEWLINE)
            .size_limit(1 << 32)
            .nest_limit(1000)
            .build()
            .map_err(|_| Unsupported)?;
        Ok(Pattern { regex, is_tagged })
    }

    /// Whether the pattern is found anywhere in the value.
    pub fn is_match(&self, value: &[u8]) -> bool {
        let ends_with_newline = value.last() == Some(&b'\n');
        let start = &value[..value.len() - usize::from(ends_with_newline)];
        let mut haystack = Cow::Borrowed(start);
        if self.is_tagged {
            haystack = Cow::Owned(with_tags(start));
        }
        if ends_with_newline {
            haystack.to_mut().push(LAST_NEWLINE);
        }
        self.regex.is_match(&haystack)
    }
}

fn with_tags(value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len() * 3);
    for c in text::chars(value) {
        let tag = if unicode::contains(WORD, c) {
            b'w'
        } else {
            b'-'
        };
        out.push(tag);
        text::push_char(&mut out, c);
        out.push(tag);
    }
    out
}

struct Parser {
    text: Vec<u32>,
    at: usize,
    has_boundary: bool,
}

/// One part of a `[...]`.
enum Member {
    Char(u32),
    Class(Ranges),
}

impl Parser {
    fn peek(&self, c: char) -> bool {
        self.text.get(self.at) == Some(&u32::from(c))
    }

    fn take_if(&mut self, c: char) -> bool {
        let found = self.peek(c);
        self.at += usize::from(found);
        found
    }

    fn take(&mut self) -> Result<u32> {
        let c = self.text.get(self.at).copied().ok_or(Unsupported)?;
        self.at += 1;
        Ok(c)
    }

    fn any(&mut self, depth: u32) -> Result<Node> {
        if depth > MAX_DEPTH {
            return Err(Unsupported);
        }
        let mut branches = Vec::new();
        let mut branch = Vec::new();
        while self.at < self.text.len() && !self.peek(')') {
            if self.take_if('|') {
                branches.push(std::mem::take(&mut branch));
            } else {
                branch.push(self.repeated(depth)?);
            }
        }
        branches.push(branch);
        Ok(Node::Any(branches))
    }

    fn repeated(&mut self, depth: u32) -> Result<Node> {
        if self.quantifier()?.is_some() {
            return Err(Unsupported);
        }
        let item = self.item(depth)?;
        let Some((least, most)) = self.quantifier()? else {
            return Ok(item);
        };
        if matches!(item, Node::Start | Node::End | Node::Boundary) {
            return Err(Unsupported);
        }
        self.take_if('?'); // As few as possible, which changes nothing here.
        if self.quantifier()?.is_some() {
            return Err(Unsupported);
        }
        Ok(Node::Repeat(Box::new(item), least, most))
    }

    fn quantifier(&mut self) -> Result<Option<(u32, Option<u32>)>> {
        for (c, limits) in [('*', (0, None)), ('+', (1, None)), ('?', (0, Some(1)))] {
            if self.take_if(c) {
                return Ok(Some(limits));
            }
        }
        let before = self.at;
        if self.take_if('{') {
            let least = self.digits();
            let has_comma = self.take_if(',');
            let most = if has_comma { self.digits() } else { Vec::new() };
            if self.take_if('}') && (has_comma || !least.is_empty()) {
                let low = number(&least)?;
                let high = match (has_comma, most.is_empty()) {
                    (false, _) => Some(low),
                    (true, true) => None,
                    (true, false) => Some(number(&most)?),
                };
                if high.is_some_and(|high| high < low) {
                    return Err(Unsupported);
                }
                return Ok(Some((low, high)));
            }
        }
        self.at = before;
        Ok(None)
    }

    fn digits(&mut self) -> Vec<u32> {
        let rest = &self.text[self.at..];
        let digits = rest.iter().take_while(|&&c| (0x30..0x3a).contains(&c));
        let digits: Vec<u32> = digits.map(|c| c - 0x30).collect();
        self.at += digits.len();
        digits
    }

    fn item(&mut self, depth: u32) -> Result<Node> {
        let c = self.take()?;
        Ok(match char::from_u32(c) {
            Some('(') => {
                if self.take_if('?') && !self.take_if(':') {
                    return Err(Unsupported);
                }
                let tree = self.any(depth + 1)?;
                if !self.take_if(')') {
                    return Err(Unsupported);
                }
                tree
            }
            Some('[') => Node::Set(self.set()?),
            Some('\\') if self.take_if('b') => {
                self.has_boundary = true;
                Node::Boundary
            }
            Some('\\') if self.take_if('A') => Node::Start,
            Some('\\') => match self.escape()? {
                Member::Char(c) => Node::Set(vec![(c, c)]),
                Member::Class(ranges) => Node::Set(ranges),
            },
            Some('.') => Node::Set(complement(vec![(10, 10)])),
            Some('^') => Node::Start,
            Some('$') => Node::End,
            _ => Node::Set(vec![(c, c)]),
        })
    }

    fn escape(&mut self) -> Result<Member> {
        const SPACE: &[(u32, u32)] = &[
            (0x09, 0x0d),
            (0x1c, 0x20),
            (0x85, 0x85),
            (0xa0, 0xa0),
            (0x1680, 0x1680),
            (0x2000, 0x200a),
            (0x2028, 0x2029),
            (0x202f, 0x202f),
            (0x205f, 0x205f),
            (0x3000, 0x3000),
        ];
        let c = char::from_u32(self.take()?).ok_or(Unsupported)?;
        Ok(match c {
            'd' => Member::Class(DIGIT.to_vec()),
            'w' => Member::Class(WORD.to_vec()),
            's' => Member::Class(SPACE.to_vec()),
            'D' => Member::Class(complement(DIGIT.to_vec())),
            'W' => Member::Class(complement(WORD.to_vec())),
            'S' => Member::Class(complement(SPACE.to_vec())),
            't' => Member::Char(9),
            'n' => Member::Char(10),
            'v' => Member::Char(11),
            'f' => Member::Char(12),
            'r' => Member::Char(13),
            'x' => Member::Char(self.hex(2)?),
            'u' => Member::Char(self.hex(4)?),
            _ if c.is_ascii() && !c.is_ascii_alphanumeric() => Member::Char(c.into()),
            _ => return Err(Unsupported),
        })
    }

    fn hex(&mut self, length: u32) -> Result<u32> {
        (0..length).try_fold(0, |code, _| {
            let digit = char::from_u32(self.take()?).and_then(|c| c.to_digit(16));
            Ok(code << 4 | digit.ok_or(Unsupported)?)
        })
    }

    fn set(&mut self) -> Result<Ranges> {
        let negated = self.take_if('^');
        let mut ranges = Vec::new();
        let mut is_empty = true;
        while is_empty || !self.peek(']') {
            is_empty = false;
            let first = self.member()?;
            let is_range = self.peek('-') && self.text.get(self.at + 1) != Some(&u32::from(']'));
            if is_range {
                self.at += 1;
                match (first, self.member()?) {
                    (Member::Char(a), Member::Char(b)) if a <= b => ranges.push((a, b)),
                    _ => return Err(Unsupported),
                }
            } else {
                match first {
                    Member::Char(c) => ranges.push((c, c)),
                    Member::Class(class) => ranges.extend(class),
                }
            }
        }
        self.at += 1;
        Ok(if negated { complement(ranges) } else { ranges })
    }

    fn member(&mut self) -> Result<Member> {
        match self.take()? {
            0x5c => self.escape(),
            c => Ok(Member::Char(c)),
        }
    }
}

fn number(digits: &[u32]) -> Result<u32> {
    digits.iter().try_fold(0, |n, digit| {
        let n = n * 10 + digit;
        if n > 9999 { Err(Unsupported) } else { Ok(n) }
    })
}

/// How much `{m,n}` makes the pattern grow. REGEX.md has the rules.
fn size(node: &Node) -> u64 {
    match node {
        Node::Repeat(item, least, most) => {
            let largest = (*least).max(most.unwrap_or(0));
            match (largest, size(item)) {
                (0 | 1, inner) => inner,
                (_, inner) => inner.max(1).saturating_mul(largest.into()),
            }
        }
        Node::Any(branches) => {
            let nodes = branches.iter().flatten();
            nodes.fold(0, |sum, node| size(node).saturating_add(sum))
        }
        _ => 0,
    }
}

fn complement(mut ranges: Ranges) -> Ranges {
    ranges.sort_unstable();
    let mut out = Vec::new();
    let mut next = 0;
    for (first, last) in ranges {
        if first > next {
            out.push((next, first - 1));
        }
        next = next.max(last + 1);
    }
    if next <= MAX_CHAR {
        out.push((next, MAX_CHAR));
    }
    out
}

fn write_node(out: &mut String, node: &Node, tagged: bool) {
    match node {
        Node::Any(branches) => {
            out.push_str("(?:");
            for (i, branch) in branches.iter().enumerate() {
                if i > 0 {
                    out.push('|');
                }
                for node in branch {
                    write_node(out, node, tagged);
                }
            }
            out.push(')');
        }
        Node::Repeat(item, least, most) => {
            write_node(out, item, tagged);
            let most = most.map_or(String::new(), |n| n.to_string());
            let _ = write!(out, "{{{least},{most}}}");
        }
        Node::Set(ranges) => write_set(out, ranges, tagged),
        Node::Start => out.push_str(r"\A"),
        Node::End => out.push_str("(?m:$)"),
        Node::Boundary => out.push_str(r"(?-u:\b)"),
    }
}

fn write_set(out: &mut String, ranges: &[(u32, u32)], tagged: bool) {
    let tag = if tagged { "[w-]" } else { "" };
    let mut choices = Vec::new();
    let mut class = String::new();
    for &(first, last) in ranges {
        for (low, high) in [(0, 0xd7ff), (0xe000, MAX_CHAR)] {
            let (first, last) = (first.max(low), last.min(high));
            if first <= last {
                let _ = write!(class, r"\x{{{first:x}}}-\x{{{last:x}}}");
            }
        }
        let (mut from, to) = (first.max(0xd800), last.min(0xdfff));
        while from <= to {
            // Up to the end of the block with the same second byte.
            let until = to.min(from | 0x3f);
            choices.push(format!(
                r"{tag}(?-u:\xED\x{:02X}[\x{:02X}-\x{:02X}]){tag}",
                0x80 | (from >> 6 & 0x3f),
                0x80 | (from & 0x3f),
                0x80 | (until & 0x3f),
            ));
            from = until + 1;
        }
    }
    if !class.is_empty() {
        choices.push(format!("{tag}[{class}]{tag}"));
    }
    if ranges.iter().any(|r| (r.0..=r.1).contains(&10)) {
        choices.push(r"(?-u:\xFF)".to_string());
    }
    if choices.is_empty() {
        // A set that nothing is in, such as `[^\s\S]`.
        choices.push(r"[^\s\S]".to_string());
    }
    let _ = write!(out, "(?:{})", choices.join("|"));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(pattern: &str, value: &str) -> bool {
        let pattern = Pattern::new(pattern.as_bytes()).expect(pattern);
        pattern.is_match(value.as_bytes())
    }

    #[test]
    fn meaning() {
        for (pattern, yes, no) in [
            ("a|", vec!["", "b"], vec![]),
            ("^b", vec!["b", "bc"], vec!["ab", "a\nb"]),
            ("b$", vec!["b", "ab\n"], vec!["b\n\n", "b\nc"]),
            ("^$", vec!["", "\n"], vec!["\n\n", "a"]),
            ("$\n", vec!["\n", "a\n"], vec!["a", "\na"]),
            ("a.c", vec!["abc", "aéc", "a\rc"], vec!["ac", "a\nc"]),
            ("a[^b]$", vec!["a\n", "a\n\n", "ac"], vec!["ab", "a"]),
            (
                r"\bé\b",
                vec!["é", "a é.", "é\u{301}", "é\n"],
                vec!["éa", "_é"],
            ),
            (r"^\bw+\b$", vec!["w", "ww", "www\n"], vec!["-", "", "w w"]),
            (r"ww\b", vec!["ww"], vec!["aw", "awa", "w"]),
            (r"\b-\b", vec!["a-b"], vec!["-", "--", "a-", "-a"]),
            (r"^\w$", vec!["a", "_", "٣", "½"], vec!["-", "\u{301}"]),
            (r"[]-]", vec!["]", "-"], vec!["["]),
            (r"[^]a]", vec!["b"], vec!["]", "a", "]a"]),
            (r"[a&&b]", vec!["&", "a"], vec!["c"]),
            (r"[\x5d-\x5f]", vec!["]", "^", "_"], vec!["\\"]),
            ("^a{2}$", vec!["aa"], vec!["a", "aaa", "a{2}"]),
            ("^a{,2}$", vec!["", "aa"], vec!["aaa"]),
            ("^{{", vec!["{{ x }}"], vec!["{", "a{{"]),
            ("a{x}|{}|b{", vec!["a{x}", "{}", "b{"], vec!["a", "b"]),
            ("(?:ab)+?c", vec!["ababc"], vec!["bc"]),
            (r"[^\s\S]", vec![], vec!["", "a", "\n"]),
        ] {
            for value in yes {
                assert!(matches(pattern, value), "{pattern:?} {value:?}");
            }
            for value in no {
                assert!(!matches(pattern, value), "{pattern:?} {value:?}");
            }
        }
    }

    #[test]
    fn surrogates() {
        for code in [0xd7ff, 0xd800, 0xd83f, 0xd840, 0xdfff, 0xe000] {
            let mut value = Vec::new();
            text::push_char(&mut value, code);
            let is_match = |p: &str| Pattern::new(p.as_bytes()).unwrap().is_match(&value);
            let in_range = (0xd800..0xd840).contains(&code);
            assert_eq!(is_match(r"^[\ud800-\ud83f]$"), in_range, "{code:x}");
            assert_eq!(is_match(r"\b|^[\ud800-\ud83f]$"), in_range, "{code:x}");
            assert!(is_match(r"^.$") && is_match(r"^\W$"));
        }
    }

    #[test]
    fn unsupported() {
        let deep = "(".repeat(51) + &")".repeat(51);
        for pattern in [
            "*",
            "a**",
            "a*+",
            "a{2}{3}",
            "^*",
            r"\b?",
            "$+",
            "(",
            ")",
            "(?i)a",
            "(?=a)",
            "[a",
            "[z-a]",
            r"[\d-a]",
            r"[\b]",
            r"\Z",
            r"\B",
            r"\0",
            r"\1",
            r"\x4",
            r"\N{DASH}",
            "\\",
            r"\é",
            "a{2,1}",
            "a{1001}",
            "(a{40}){40}",
            r"\w{600}\w{600}",
            "a{600}|b{600}",
            "a{1000}(b{2})?",
            "(a{10}b{11}){50}",
            "(a{501}){2}",
            "a{99999}",
            "(a|*)",
            &deep,
        ] {
            let result = Pattern::new(pattern.as_bytes()).map(|_| ());
            assert_eq!(result, Err(Unsupported), "{pattern:?}");
        }
        let nested = "(".repeat(50) + &")".repeat(50);
        for pattern in [
            "a{1000}",
            "(a{20}){50}",
            r"\w{1000}",
            "(ab{20}c){50}",
            "(a*b+){1000}",
            "a{500}b*c{500}d{1}e{,1}",
            "(a{1000}){0}(a?)*",
            &nested,
        ] {
            assert!(Pattern::new(pattern.as_bytes()).is_ok(), "{pattern:?}");
        }
    }
}
