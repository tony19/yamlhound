//! File patterns as in `.gitignore`, with the results of Python's pathspec.
//!
//! pathspec turns a pattern into a regular expression, and it matters which of
//! several possible matches that finds first. So this makes a small program for
//! each pattern and runs it in the same order, but tries nothing twice.

use crate::search;
use crate::text;

/// Why a pattern isn't used.
#[derive(Debug, PartialEq, Eq)]
enum Unusable {
    /// It is blank or a comment, or has a `[` without `]`.
    Skip,
    Invalid,
}

#[derive(Clone, Debug)]
enum Op {
    /// One character that is, or isn't, in the ranges.
    Char {
        negated: bool,
        ranges: Vec<(u32, u32)>,
    },
    /// Go on at the first place, or else at the second.
    Either(usize, usize),
    /// The end, or just before a newline that ends the text.
    AtEnd,
    /// Found. In a directory, it counts less than a match of the file itself.
    Found { in_directory: bool },
}

#[derive(Clone, Debug)]
struct Pattern {
    ops: Vec<Op>,
    /// Text that is in every path that matches. Most paths don't have it, and
    /// looking for it is much faster than running the program.
    literal: Vec<u8>,
    include: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PathSpec {
    patterns: Vec<Pattern>,
}

impl PathSpec {
    /// The error is the first invalid line.
    pub fn new<'a>(lines: impl IntoIterator<Item = &'a [u8]>) -> Result<Self, &'a [u8]> {
        let mut patterns = Vec::new();
        for line in lines {
            match Pattern::new(line) {
                Ok(pattern) => patterns.push(pattern),
                Err(Unusable::Skip) => {}
                Err(Unusable::Invalid) => return Err(line),
            }
        }
        Ok(PathSpec { patterns })
    }

    pub fn matches(&self, path: &[u8]) -> bool {
        if self.patterns.is_empty() {
            return false;
        }
        let path = path
            .strip_prefix(b"/")
            .unwrap_or_else(|| path.strip_prefix(b"./").unwrap_or(path));
        let chars: Vec<u32> = text::chars(path).collect();
        let mut in_directory_include = None;
        for pattern in self.patterns.iter().rev() {
            if !contains(path, &pattern.literal) {
                continue;
            }
            match pattern.find(&chars) {
                Some(false) => return pattern.include,
                Some(true) if in_directory_include.is_none() => {
                    in_directory_include = Some(pattern.include);
                }
                _ => {}
            }
        }
        in_directory_include.unwrap_or(false)
    }
}

fn contains(text: &[u8], part: &[u8]) -> bool {
    part.is_empty() || search::find(text, part).is_some()
}

const SLASH: u32 = b'/' as u32;
const NEWLINE: u32 = b'\n' as u32;

fn only(c: u32) -> Op {
    Op::Char {
        negated: false,
        ranges: vec![(c, c)],
    }
}

fn not(c: u32) -> Op {
    Op::Char {
        negated: true,
        ranges: vec![(c, c)],
    }
}

impl Pattern {
    fn new(line: &[u8]) -> Result<Self, Unusable> {
        let line = if line.ends_with(b"\\ ") {
            line
        } else {
            text::trim_end(line)
        };
        if line.is_empty() || line[0] == b'#' || line == b"/" {
            return Err(Unusable::Skip);
        }
        let (line, include) = match line.strip_prefix(b"!") {
            Some(rest) => (rest, false),
            None => (line, true),
        };
        let mut segments: Vec<&[u8]> = line.split(|&b| b == b'/').collect();
        let is_directory = line.is_empty() || line.ends_with(b"/");

        if segments[0].is_empty() {
            segments.remove(0);
        } else if (segments.len() == 1 || segments.len() == 2 && segments[1].is_empty())
            && segments[0] != b"**"
        {
            segments.insert(0, b"**");
        }
        match segments.last_mut() {
            None => return Err(Unusable::Invalid),
            Some(last) if last.is_empty() => *last = b"**",
            Some(_) => {}
        }
        segments.dedup_by(|a, b| *a == b"**" && *b == b"**");

        let mut program = Program::default();
        match segments.as_slice() {
            [b"**"] if !is_directory => program.anywhere(not(NEWLINE), false),
            [b"**", b"*"] => program.anywhere(not(NEWLINE), false),
            [b"**"] | [b"**", b"*", b"**"] => program.anywhere(only(SLASH), is_directory),
            _ => program.path(&segments, is_directory)?,
        }
        Ok(Pattern {
            ops: program.ops,
            literal: program.literal,
            include,
        })
    }

    /// Whether the first match is in a directory. `None` if there is no match.
    fn find(&self, path: &[u32]) -> Option<bool> {
        let width = path.len() + 1;
        let mut tried = vec![false; self.ops.len() * width];
        let mut to_try = vec![(0, 0)];
        while let Some((mut op, mut at)) = to_try.pop() {
            while !std::mem::replace(&mut tried[op * width + at], true) {
                match &self.ops[op] {
                    Op::Char { negated, ranges } => {
                        let Some(&c) = path.get(at) else { break };
                        let found = ranges.iter().any(|r| (r.0..=r.1).contains(&c));
                        if found == *negated {
                            break;
                        }
                        at += 1;
                        op += 1;
                    }
                    Op::Either(first, second) => {
                        to_try.push((*second, at));
                        op = *first;
                    }
                    Op::AtEnd => {
                        if !matches!(path[at..], [] | [NEWLINE]) {
                            break;
                        }
                        op += 1;
                    }
                    Op::Found { in_directory } => return Some(*in_directory),
                }
            }
        }
        None
    }
}

#[derive(Default)]
struct Program {
    ops: Vec<Op>,
    /// The longest text without wildcards in a segment.
    literal: Vec<u8>,
}

impl Program {
    /// Finds a character anywhere.
    fn anywhere(&mut self, wanted: Op, in_directory: bool) {
        self.ops = vec![
            Op::Either(1, 3),
            wanted,
            Op::Found { in_directory },
            Op::Char {
                negated: true,
                ranges: Vec::new(),
            },
            Op::Either(0, 0),
        ];
    }

    /// As many of this character as possible, and then fewer.
    fn repeat(&mut self, char: Op, at_least_one: bool) {
        if at_least_one {
            self.ops.push(char.clone());
        }
        let start = self.ops.len();
        self.ops.push(Op::Either(start + 1, start + 3));
        self.ops.push(char);
        self.ops.push(Op::Either(start, start));
    }

    /// The part that `write` adds, or else nothing.
    fn optional(&mut self, write: impl Fn(&mut Self)) {
        let start = self.ops.len();
        self.ops.push(Op::Either(start + 1, 0));
        write(self);
        self.ops[start] = Op::Either(start + 1, self.ops.len());
    }

    fn found(&mut self, in_directory: bool) {
        self.ops.push(Op::Found { in_directory });
    }

    fn path(&mut self, segments: &[&[u8]], is_directory: bool) -> Result<(), Unusable> {
        let last = segments.len() - 1;
        let mut need_slash = false;
        let mut is_valid = true;
        for (i, &segment) in segments.iter().enumerate() {
            if segment == b"**" {
                if i == 0 {
                    self.optional(|program| {
                        program.repeat(not(NEWLINE), true);
                        program.ops.push(only(SLASH));
                    });
                } else if i < last {
                    self.optional(|program| {
                        program.ops.push(only(SLASH));
                        program.repeat(not(NEWLINE), true);
                    });
                    need_slash = true;
                } else {
                    self.ops.push(only(SLASH));
                    self.found(is_directory);
                }
                continue;
            }
            if need_slash {
                self.ops.push(only(SLASH));
            }
            if segment == b"*" {
                self.repeat(not(SLASH), true);
            } else {
                is_valid &= self.segment(segment)?;
            }
            if i == last {
                let start = self.ops.len();
                self.ops.push(Op::Either(start + 1, start + 3));
                self.ops.push(only(SLASH));
                self.found(true);
                self.ops.push(Op::AtEnd);
                self.found(false);
            }
            need_slash = true;
        }
        if is_valid {
            Ok(())
        } else {
            Err(Unusable::Invalid)
        }
    }

    /// Returns whether all ranges in it are in order.
    fn segment(&mut self, segment: &[u8]) -> Result<bool, Unusable> {
        let segment: Vec<u32> = text::chars(segment).collect();
        let is = |at: usize, c: char| segment.get(at) == Some(&u32::from(c));
        let mut is_valid = true;
        let mut literal = Vec::new();
        let mut at = 0;
        while at < segment.len() {
            let c = segment[at];
            at += 1;
            if matches!(char::from_u32(c), Some('*' | '?' | '[')) {
                self.keep_longest(std::mem::take(&mut literal));
            }
            match char::from_u32(c) {
                Some('\\') => {
                    let &escaped = segment.get(at).ok_or(Unusable::Invalid)?;
                    self.ops.push(only(escaped));
                    text::push_char(&mut literal, escaped);
                    at += 1;
                }
                Some('*') => self.repeat(not(SLASH), false),
                Some('?') => self.ops.push(not(SLASH)),
                Some('[') => {
                    let negated = is(at, '!') || is(at, '^');
                    at += usize::from(negated);
                    // A `]` that comes first is an ordinary character.
                    let from = (at + 1).min(segment.len());
                    let length = segment[from..].iter().position(|&c| c == u32::from(']'));
                    let end = from + length.ok_or(Unusable::Skip)?;
                    let ranges = ranges(&segment[at..end]);
                    is_valid &= ranges.is_some();
                    self.ops.push(Op::Char {
                        negated,
                        ranges: ranges.unwrap_or_default(),
                    });
                    at = end + 1;
                }
                _ => {
                    self.ops.push(only(c));
                    text::push_char(&mut literal, c);
                }
            }
        }
        self.keep_longest(literal);
        Ok(is_valid)
    }

    fn keep_longest(&mut self, literal: Vec<u8>) {
        if literal.len() > self.literal.len() {
            self.literal = literal;
        }
    }
}

/// The inside of a `[...]`. `None` if a range is in the wrong order.
fn ranges(mut text: &[u32]) -> Option<Vec<(u32, u32)>> {
    const DASH: u32 = b'-' as u32;
    let mut ranges = Vec::new();
    while let [first, rest @ ..] = text {
        let mut last = first;
        text = rest;
        if let [DASH, end, rest @ ..] = text {
            last = end;
            text = rest;
        }
        if first > last {
            return None;
        }
        ranges.push((*first, *last));
    }
    Some(ranges)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(patterns: &str, path: &str) -> bool {
        let lines = patterns.split('|').map(str::as_bytes);
        PathSpec::new(lines).unwrap().matches(path.as_bytes())
    }

    #[test]
    fn patterns() {
        for (patterns, yes, no) in [
            ("*.yaml", "a.yaml x/a.yaml .yaml a.yaml/b", "a.yml yaml"),
            ("/a", "a a/b /a ./a", "x/a ab"),
            ("a/b", "a/b a/b/c", "x/a/b a"),
            ("a/", "a/b x/a/b", "a x/a"),
            ("a/**", "a/b a/b/c", "a x/a/b"),
            ("**/a/b", "a/b x/y/a/b", "xa/b"),
            ("a/**/b", "a/b a/x/b a/x/y/b", "ab a/xb"),
            ("a/*", "a/b a/b/c", "a a/"),
            ("*", "a a/b", ""),
            ("*/", "a/b", "a"),
            ("**/", "a/b", "a"),
            ("a?c", "abc aéc", "ac a/c"),
            ("[a-c]x|[!d]y|[]-]z", "ax bx ey ]z -z", "dx dy az"),
            ("[^a]b", "bb ^b", "ab"),
            (r"\*a|\!b|\#c", "*a !b #c", "xa b"),
            ("a*b*c", "abc axbxc", "ab a/b/c"),
            ("*.yaml|!b.yaml", "a.yaml", "b.yaml x/b.yaml"),
            ("a/|!a/b", "a/c", "a/b"),
            ("a/|!b/", "x/a/c", "a/b/c"),
            ("a|!*.y", "a/b", "a/b.y"),
            ("#a|/||[a", "", "#a a / [a"),
            ("a  ", "a", ""),
        ] {
            for path in yes.split_whitespace() {
                assert!(matches(patterns, path), "{patterns:?} {path:?}");
            }
            for path in no.split_whitespace() {
                assert!(!matches(patterns, path), "{patterns:?} {path:?}");
            }
        }
        assert!(matches(r"a\ ", "a "));
        assert!(matches("a", "a\n") && !matches("a", "a\n\n"));
    }

    #[test]
    fn invalid() {
        for line in ["!", "a\\", "[z-a]", "[a-\\]", "//[b-a]"] {
            let lines = [&b"ok"[..], line.as_bytes()];
            assert_eq!(PathSpec::new(lines).unwrap_err(), line.as_bytes());
        }
        assert!(PathSpec::new([&b"[z-a]/[b"[..]]).is_ok());
    }

    #[test]
    fn many_stars() {
        let pattern = "*a".repeat(50);
        assert!(!matches(&pattern, &("a".repeat(200) + "b")));
    }
}
