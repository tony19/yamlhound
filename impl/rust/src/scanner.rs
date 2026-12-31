//! PyYAML's scanner: turns text into tokens. In fixed mode (`compat` is false)
//! it has the changes F1 to F15 of docs/specs/behaviour.md, section 3. D
//! numbers refer to reference/DECISIONS.md.
//!
//! The whole text is scanned at once, and the syntax check and the linter both
//! read the tokens. PyYAML scans them when they are needed, and holds back a
//! possible key until it is known whether a `:` follows. So an error hides the
//! tokens that would have been held back at that point.

use std::borrow::Cow;

use crate::search;
use crate::steps;
use crate::text::{self, BOM};
use crate::token::{Kind, Mark, Style, Token};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyntaxError {
    /// Both count from 0.
    pub line: u32,
    pub col: u32,
    pub problem: Vec<u8>,
    pub kind: ErrorKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Syntax,
    /// A character that is only allowed in quotes. The file gets no other checks.
    Forbidden,
    /// A `%YAML` number that Python refuses to read, in a config file (D23).
    HugeNumber,
}

type Result<T> = std::result::Result<T, Box<SyntaxError>>;

/// Python's limit for reading a number.
pub const MAX_DIGITS: usize = 4300;

/// The longest a key can be on one line, in code points.
const MAX_KEY_LENGTH: u32 = 1024;

/// `memchr` finds up to three different bytes, so it isn't for all that is scanned.
const USES_MEMCHR: bool = cfg!(feature = "memchr");

/// Bytes that end a fast loop.
type Stops = [bool; 256];

/// The bytes in `stops`, NUL, and all that aren't ASCII, because those need a
/// closer look: they don't all count as a column.
const fn stops(bytes: &[u8]) -> Stops {
    let mut table = [false; 256];
    table[0] = true;
    let mut i = 0;
    while i < bytes.len() {
        table[bytes[i] as usize] = true;
        i += 1;
    }
    let mut byte = 0x80;
    while byte < 0x100 {
        table[byte] = true;
        byte += 1;
    }
    table
}

static SINGLE_QUOTED_STOPS: Stops = stops(b"\r\n'");
static DOUBLE_QUOTED_STOPS: Stops = stops(b"\r\n\"\\");
static PLAIN_STOPS: Stops = stops(b" \t\r\n:#");
static FLOW_PLAIN_STOPS: Stops = stops(b" \t\r\n:#,[]{}?");

/// Text to scan. It ends with a NUL that isn't part of it, and has no other.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub bytes: &'a [u8],
    pub compat: bool,
    /// Limits numbers in directives as Python does for config files.
    pub config: bool,
    has_quoted_only: bool,
}

impl<'a> Source<'a> {
    pub fn new(bytes: &'a [u8], compat: bool) -> Self {
        debug_assert!(bytes.last() == Some(&0));
        Source {
            bytes,
            compat,
            config: false,
            has_quoted_only: !compat && text::has_quoted_only(bytes),
        }
    }

    pub fn with_mode(self, compat: bool) -> Self {
        Source::new(self.bytes, compat)
    }

    /// The text without the NUL.
    pub fn text(&self) -> &'a [u8] {
        &self.bytes[..self.bytes.len() - 1]
    }

    /// The byte at `at`, or NUL after the end.
    pub fn byte(&self, at: usize) -> u8 {
        self.bytes.get(at).copied().unwrap_or(0)
    }

    /// Length of the line break at `at`, or 0.
    pub fn line_break(&self, at: usize) -> usize {
        match self.byte(at) {
            b'\n' => 1,
            b'\r' => 1 + usize::from(self.byte(at + 1) == b'\n'),
            0xc2 if self.compat && self.byte(at + 1) == 0x85 => 2,
            0xe2 if self.compat
                && self.byte(at + 1) == 0x80
                && matches!(self.byte(at + 2), 0xa8 | 0xa9) =>
            {
                3
            }
            _ => 0,
        }
    }

    fn at_line_end(&self, at: usize) -> bool {
        match self.byte(at) {
            0 | b'\n' | b'\r' => true,
            0..0x80 => false,
            _ => self.line_break(at) > 0,
        }
    }

    /// At white space, a line break or the end.
    pub fn at_blank(&self, at: usize) -> bool {
        match self.byte(at) {
            b' ' | b'\t' | 0 | b'\n' | b'\r' => true,
            0..0x80 => false,
            _ => self.line_break(at) > 0,
        }
    }

    /// Like `at_blank`, but in compat a tab doesn't count.
    fn at_separator(&self, at: usize) -> bool {
        match self.byte(at) {
            b' ' => true,
            b'\t' => !self.compat,
            _ => self.at_line_end(at),
        }
    }

    /// At `---` or `...` with a blank after it.
    fn at_document_marker(&self, at: usize) -> bool {
        matches!(self.byte(at), b'-' | b'.')
            && matches!(self.bytes.get(at..at + 3), Some(b"---" | b"..."))
            && self.at_blank(at + 3)
    }

    /// The next byte from `at` on that is in `stops`.
    fn find(&self, at: usize, stops: &Stops) -> usize {
        let rest = &self.bytes[at..];
        at + rest
            .iter()
            .position(|&b| stops[usize::from(b)])
            .unwrap_or(rest.len())
    }

    /// Like `find`, but passes over characters that aren't ASCII or a line break. Also
    /// returns whether everything before the place is ASCII.
    #[inline(always)]
    fn find_stop(&self, at: usize, stops: &Stops) -> (usize, bool) {
        let end = self.find(at, stops);
        if self.byte(end) < 0x80 {
            (end, true)
        } else {
            (self.pass_characters(end, stops), false)
        }
    }

    /// Goes on byte by byte. Searching again after each one would take longer.
    #[inline(never)]
    fn pass_characters(&self, mut at: usize, stops: &Stops) -> usize {
        loop {
            let byte = self.byte(at);
            let is_stop = if byte < 0x80 {
                stops[usize::from(byte)]
            } else {
                self.line_break(at) > 0
            };
            if is_stop {
                return at;
            }
            at += 1;
        }
    }

    /// The next `wanted` or line end from `at` on, and whether everything before it is
    /// ASCII. Not for compat, where other characters end a line too.
    fn find_or_line_end(&self, at: usize, wanted: u8) -> (usize, bool) {
        let end = search::find_any(self.text(), at, [b'\n', b'\r', wanted]);
        (end, self.bytes[at..end].is_ascii())
    }

    pub fn starts_with_bom(&self, at: usize) -> bool {
        self.byte(at) == BOM[0] && self.bytes[at..].starts_with(BOM)
    }

    /// The character at `at` as `%r` prints it.
    fn repr(&self, at: usize) -> String {
        let at = at.min(self.bytes.len() - 1);
        let (_, len) = text::char_at(self.bytes, at);
        let end = (at + len).min(self.bytes.len());
        String::from_utf8_lossy(&text::repr(&self.bytes[at..end])).into_owned()
    }
}

/// Where a key may have started, for which no `:` has been found yet.
#[derive(Clone, Copy)]
struct PossibleKey {
    level: i64,
    /// Where its `Key` token goes. A long key has a `MaybeKey` there already.
    token: usize,
    required: bool,
    mark: Mark,
    marks_before: u32,
}

/// Possible keys, at most one for each flow level, outermost first. That is
/// also the order of their positions, so the ones that become too old are
/// always at the front.
#[derive(Default)]
struct PossibleKeys {
    keys: Vec<PossibleKey>,
    /// How many keys at the front of `keys` don't count any more.
    dropped: usize,
}

impl PossibleKeys {
    fn first(&self) -> Option<&PossibleKey> {
        self.keys.get(self.dropped)
    }

    fn at_level(&self, level: i64) -> Option<PossibleKey> {
        self.keys.last().filter(|k| k.level == level).copied()
    }

    fn drop_first(&mut self) {
        self.dropped += 1;
        self.forget_dropped();
    }

    fn drop_last(&mut self) {
        self.keys.pop();
        self.forget_dropped();
    }

    fn forget_dropped(&mut self) {
        if self.dropped == self.keys.len() {
            self.keys.clear();
            self.dropped = 0;
        }
    }
}

/// All tokens of a text, or those before the first error.
pub struct Scan<'a> {
    pub src: Source<'a>,
    pub tokens: Vec<Token>,
    pub error: Option<Box<SyntaxError>>,
}

impl Scan<'_> {
    /// Token number `index`, or the error if it comes first. After the end, there
    /// are only more ends.
    pub fn token(&self, index: usize) -> Result<&Token> {
        static END: Token = Token::new(Kind::StreamEnd, Mark::START, Mark::START);
        match (self.tokens.get(index), &self.error) {
            (Some(token), _) => Ok(token),
            (None, Some(error)) => Err(error.clone()),
            (None, None) => Ok(&END),
        }
    }
}

pub fn scan(src: Source) -> Scan {
    let mut scanner = Scanner::new(src);
    let error = scanner.scan().err();
    let mut tokens = scanner.tokens;
    if error.is_some() {
        tokens.truncate(scanner.known);
    }
    if scanner.has_unused_marks {
        tokens.retain(|token| token.kind != Kind::MaybeKey);
    }
    Scan { src, tokens, error }
}

struct Scanner<'a> {
    src: Source<'a>,
    tokens: Vec<Token>,
    /// How many tokens can't change any more: those before the first possible key.
    known: usize,
    /// There may be a `MaybeKey` that is no key.
    has_unused_marks: bool,
    done: bool,

    pos: usize,
    line: u32,
    /// Where the line would start if every byte since then was one column. So it
    /// moves on for byte order marks, and for characters with several bytes.
    line_base: usize,
    /// Byte order marks so far on this line, which aren't counted as columns.
    marks: u32,

    flow_level: i64,
    indent: i64,
    indents: Vec<i64>,
    allow_simple_key: bool,
    /// Keys that must end on their line and within 1,024 characters.
    short_keys: PossibleKeys,
    /// Keys inside `{}` in fixed mode, which need not (F12).
    long_keys: PossibleKeys,

    // Only for fixed mode:
    in_quotes: bool,
    /// The kind of every open flow collection: is it `{`?
    flow_mappings: Vec<bool>,
    /// The last line in a flow collection that isn't indented more than the
    /// enclosing block, plus 1 (D9).
    low_line: u32,
    /// Answer of `bom_before_edge` for a run of lines: start, end, answer.
    edge: (usize, usize, bool),
}

impl<'a> Scanner<'a> {
    fn new(src: Source<'a>) -> Self {
        let start = Mark::START;
        // Enough for most files, so that the tokens don't have to move.
        let mut tokens = Vec::with_capacity(src.bytes.len() / 8 + 8);
        tokens.push(Token::new(Kind::StreamStart, start, start));
        Scanner {
            src,
            tokens,
            known: 0,
            has_unused_marks: false,
            done: false,
            pos: 0,
            line: 0,
            line_base: 0,
            marks: 0,
            flow_level: 0,
            indent: -1,
            indents: Vec::new(),
            allow_simple_key: true,
            short_keys: PossibleKeys::default(),
            long_keys: PossibleKeys::default(),
            in_quotes: false,
            flow_mappings: Vec::new(),
            low_line: 0,
            edge: (0, 0, false),
        }
    }

    fn scan(&mut self) -> Result<()> {
        while !self.done {
            let first = |keys: &PossibleKeys| keys.first().map_or(usize::MAX, |key| key.token);
            let first_key = first(&self.short_keys).min(first(&self.long_keys));
            self.known = first_key.min(self.tokens.len());
            self.fetch_more()?;
            self.drop_old_keys()?;
        }
        Ok(())
    }

    // Moving through the text

    fn peek(&self) -> u8 {
        self.src.byte(self.pos)
    }

    fn peek_at(&self, offset: usize) -> u8 {
        self.src.byte(self.pos + offset)
    }

    fn col(&self) -> u32 {
        (self.pos - self.line_base) as u32
    }

    fn mark(&self) -> Mark {
        Mark {
            pos: self.pos as u32,
            line: self.line,
            col: self.col(),
        }
    }

    /// Moves over ASCII characters that aren't line breaks.
    fn skip(&mut self, count: usize) {
        self.pos += count;
    }

    /// Moves to `end`, over anything but line breaks. `is_ascii` may only be true if
    /// all of it is.
    fn skip_to(&mut self, end: usize, is_ascii: bool) -> Result<()> {
        let bytes = self.src.bytes;
        if self.src.has_quoted_only && !self.in_quotes {
            let bad = (self.pos..end).find(|&i| text::is_quoted_only(&bytes[i..]));
            if let Some(at) = bad {
                self.count(at);
                let mut error = self.error(unacceptable(text::char_at(bytes, at).0));
                error.kind = ErrorKind::Forbidden;
                return Err(error);
            }
        }
        if is_ascii {
            self.pos = end;
        } else {
            self.count(end);
        }
        Ok(())
    }

    fn count(&mut self, end: usize) {
        let part = &self.src.bytes[self.pos..end];
        self.line_base += part.len() - text::char_count(part);
        if part.contains(&BOM[0]) {
            let marks = part.windows(3).filter(|w| *w == BOM).count();
            self.marks += marks as u32;
            self.line_base += marks;
        }
        self.pos = end;
    }

    fn skip_spaces(&mut self) {
        if self.peek() == b' ' {
            self.skip(text::count_spaces(&self.src.bytes[self.pos..]));
        }
    }

    /// Spaces, and in fixed mode also tabs.
    fn skip_separators(&mut self) {
        while self.peek() == b' ' || self.peek() == b'\t' && !self.src.compat {
            self.skip(1);
        }
    }

    fn skip_line(&mut self) -> Result<()> {
        if USES_MEMCHR && !self.src.compat {
            let (end, is_ascii) = self.src.find_or_line_end(self.pos, b'\n');
            return self.skip_to(end, is_ascii);
        }
        let find = |at| {
            let is_wanted = |b| (b == 0) | (b == b'\n') | (b == b'\r') | (b >= 0x80);
            search::find_byte(self.src.bytes, at, is_wanted)
        };
        let mut end = find(self.pos);
        let is_ascii = self.src.byte(end) < 0x80;
        while !self.src.at_line_end(end) {
            end += 1;
            if self.src.byte(end) < 0x80 {
                end = find(end);
            }
        }
        self.skip_to(end, is_ascii)
    }

    fn skip_line_break(&mut self) -> bool {
        let length = self.src.line_break(self.pos);
        if length > 0 {
            self.pos += length;
            self.line += 1;
            self.line_base = self.pos;
            self.marks = 0;
        }
        length > 0
    }

    // Errors

    fn error(&self, problem: impl Into<Cow<'static, str>>) -> Box<SyntaxError> {
        SyntaxError::new(self.mark(), problem)
    }

    fn error_at(&self, offset: usize, before: &str) -> Box<SyntaxError> {
        self.error(format!("{before}{}", self.src.repr(self.pos + offset)))
    }

    fn error_here(&self, before: &str) -> Box<SyntaxError> {
        self.error_at(0, before)
    }

    // Possible keys and indentation

    /// Whether a key at this level may span lines (F12).
    fn is_long_key_level(&self, level: i64) -> bool {
        let index = usize::try_from(level - 1).ok();
        !self.src.compat
            && index
                .and_then(|i| self.flow_mappings.get(i))
                .copied()
                .unwrap_or(false)
    }

    fn is_too_long(&self, key: &PossibleKey) -> bool {
        key.mark.line != self.line
            || self.col() + self.marks - (key.mark.col + key.marks_before) > MAX_KEY_LENGTH
    }

    #[inline]
    fn drop_old_keys(&mut self) -> Result<()> {
        while let Some(key) = self.short_keys.first()
            && self.is_too_long(key)
        {
            if key.required {
                return Err(self.error("could not find expected ':'"));
            }
            self.short_keys.drop_first();
        }
        Ok(())
    }

    /// Long keys can't have a line that isn't indented enough (D9).
    fn drop_unindented_keys(&mut self) {
        while let Some(key) = self.long_keys.first() {
            if self.low_line <= key.mark.line || !self.is_too_long(key) {
                break;
            }
            self.long_keys.drop_first();
            self.has_unused_marks = true;
        }
    }

    fn save_possible_key(&mut self) -> Result<()> {
        if self.allow_simple_key {
            self.remove_possible_key()?;
            let key = PossibleKey {
                level: self.flow_level,
                token: self.tokens.len(),
                required: self.flow_level == 0 && self.indent == i64::from(self.col()),
                mark: self.mark(),
                marks_before: self.marks,
            };
            if self.is_long_key_level(self.flow_level) {
                self.tokens
                    .push(Token::new(Kind::MaybeKey, key.mark, key.mark));
                self.long_keys.keys.push(key);
            } else {
                self.short_keys.keys.push(key);
            }
        }
        Ok(())
    }

    fn remove_possible_key(&mut self) -> Result<()> {
        if self.long_keys.at_level(self.flow_level).is_some() {
            self.long_keys.drop_last();
            self.has_unused_marks = true;
        } else if let Some(key) = self.short_keys.at_level(self.flow_level) {
            if key.required {
                return Err(self.error("could not find expected ':'"));
            }
            self.short_keys.drop_last();
        }
        Ok(())
    }

    /// Adds the tokens for the possible key before a `:`, if there is one.
    fn use_possible_key(&mut self) -> bool {
        if let Some(key) = self.long_keys.at_level(self.flow_level) {
            self.long_keys.drop_last();
            self.tokens[key.token].kind = Kind::Key;
            return true;
        }
        let Some(key) = self.short_keys.at_level(self.flow_level) else {
            return false;
        };
        self.short_keys.drop_last();
        // Not many tokens have to move, because a short key has few.
        steps::add(self.tokens.len() - key.token);
        let token = Token::new(Kind::Key, key.mark, key.mark);
        if self.flow_level == 0 && self.add_indent(key.mark.col) {
            let start = Token::new(Kind::BlockMappingStart, key.mark, key.mark);
            self.insert_tokens(key.token, [start, token]);
        } else {
            self.insert_tokens(key.token, [token]);
        }
        true
    }

    fn insert_tokens<const N: usize>(&mut self, at: usize, tokens: [Token; N]) {
        let end = self.tokens.len();
        self.tokens.extend(tokens);
        self.tokens.copy_within(at..end, at + N);
        self.tokens[at..at + N].copy_from_slice(&tokens);
    }

    fn unwind_indent(&mut self, column: i64) {
        if self.flow_level != 0 {
            return;
        }
        while self.indent > column {
            self.indent = self.indents.pop().unwrap_or(-1);
            let mark = self.mark();
            self.tokens.push(Token::new(Kind::BlockEnd, mark, mark));
        }
    }

    fn add_indent(&mut self, column: u32) -> bool {
        let column = i64::from(column);
        if self.indent < column {
            self.indents.push(self.indent);
            self.indent = column;
            return true;
        }
        false
    }

    // Choosing the next token

    fn fetch_more(&mut self) -> Result<()> {
        if self.src.compat {
            self.scan_to_next_token()?;
        } else {
            self.scan_to_next_token_fixed()?;
        }
        self.drop_old_keys()?;
        self.unwind_indent(i64::from(self.col()));
        let first_column = self.col() == 0;
        let in_flow = self.flow_level != 0;
        match self.peek() {
            0 => self.fetch_stream_end(),
            b'%' if first_column => self.fetch_directive(),
            b'-' if first_column && self.src.at_document_marker(self.pos) => {
                self.fetch_document_marker(Kind::DocumentStart)
            }
            b'.' if first_column && self.src.at_document_marker(self.pos) => {
                self.fetch_document_marker(Kind::DocumentEnd)
            }
            b'[' => self.fetch_flow_start(Kind::FlowSequenceStart),
            b'{' => self.fetch_flow_start(Kind::FlowMappingStart),
            b']' => self.fetch_flow_end(Kind::FlowSequenceEnd),
            b'}' => self.fetch_flow_end(Kind::FlowMappingEnd),
            b',' => {
                self.allow_simple_key = true;
                self.remove_possible_key()?;
                self.push_indicator(Kind::FlowEntry, 1);
                Ok(())
            }
            b'-' if self.src.at_blank(self.pos + 1) => self.fetch_block_entry(),
            b'?' if self.is_key() => self.fetch_key(),
            b':' if self.is_value() => self.fetch_value(),
            b'*' => self.fetch_anchor(Kind::Alias),
            b'&' => self.fetch_anchor(Kind::Anchor),
            b'!' => self.fetch_tag(),
            b'|' if !in_flow => self.fetch_block_scalar(Style::Literal),
            b'>' if !in_flow => self.fetch_block_scalar(Style::Folded),
            b'\'' => self.fetch_quoted(Style::Single),
            b'"' => self.fetch_quoted(Style::Double),
            _ if self.is_plain() => self.fetch_plain(),
            _ => {
                let char = self.src.repr(self.pos);
                Err(self.error(format!(
                    "found character {char} that cannot start any token"
                )))
            }
        }?;
        if !self.src.compat && self.flow_level != 0 {
            self.note_low_lines();
        }
        Ok(())
    }

    fn is_flow_indicator(byte: u8) -> bool {
        matches!(byte, b',' | b'[' | b']' | b'{' | b'}')
    }

    fn is_key(&self) -> bool {
        if self.flow_level == 0 {
            return self.src.at_blank(self.pos + 1);
        }
        self.src.compat
            || self.src.at_blank(self.pos + 1)
            || Self::is_flow_indicator(self.peek_at(1))
    }

    fn is_value(&self) -> bool {
        if self.flow_level == 0 {
            return self.src.at_blank(self.pos + 1);
        }
        self.src.compat
            || self.src.at_blank(self.pos + 1)
            || Self::is_flow_indicator(self.peek_at(1))
            || self.last().is_some_and(|t| match t.kind {
                Kind::Alias | Kind::FlowSequenceEnd | Kind::FlowMappingEnd => true,
                Kind::Scalar => t.style.is_quoted(),
                _ => false,
            })
    }

    fn is_plain(&self) -> bool {
        match self.peek() {
            0 | b' ' | b'\t' | b'\r' | b'\n' | b',' | b'[' | b']' | b'{' | b'}' | b'#' | b'&'
            | b'*' | b'!' | b'|' | b'>' | b'\'' | b'"' | b'%' | b'@' | b'`' => false,
            b'-' => !self.src.at_blank(self.pos + 1),
            b'?' | b':' => {
                !self.src.at_blank(self.pos + 1) && (self.flow_level == 0 || !self.src.compat)
            }
            _ => self.src.line_break(self.pos) == 0,
        }
    }

    /// The newest token, or `None` if there is only the stream start.
    fn last(&self) -> Option<&Token> {
        self.tokens[1..].last()
    }

    // White space and comments between tokens

    fn scan_to_next_token(&mut self) -> Result<()> {
        if self.pos == 0 && self.src.starts_with_bom(0) {
            self.count(BOM.len());
        }
        loop {
            self.skip_spaces();
            if self.peek() == b'#' {
                self.skip_line()?;
            }
            if !self.skip_line_break() {
                return Ok(());
            }
            if self.flow_level == 0 {
                self.allow_simple_key = true;
            }
        }
    }

    /// F1 and F10.
    fn scan_to_next_token_fixed(&mut self) -> Result<()> {
        if self.pos == 0 && self.src.starts_with_bom(0) {
            self.count(BOM.len());
        }
        let mut after_block_scalar = self.last().is_some_and(Token::is_block_scalar);
        loop {
            let mut tab: Option<Mark> = None;
            loop {
                match self.peek() {
                    b' ' => self.skip_spaces(),
                    b'\t' => {
                        if tab.is_none() && self.only_spaces_before() {
                            tab = Some(self.mark());
                        }
                        if self.flow_level == 0 {
                            self.allow_simple_key = false;
                        }
                        self.skip(1);
                    }
                    _ if self.is_skippable_bom() => self.count(self.pos + BOM.len()),
                    _ => break,
                }
            }
            if let Some(tab) = tab {
                let is_content = self.peek() != b'#' && !self.src.at_line_end(self.pos);
                if after_block_scalar || is_content && i64::from(tab.col) <= self.indent {
                    return Err(SyntaxError::new(
                        tab,
                        "found character '\\t' that cannot start any token",
                    ));
                }
            }
            if self.peek() == b'#' {
                after_block_scalar = false;
                self.skip_line()?;
            }
            if !self.skip_line_break() {
                if self.flow_level != 0 && i64::from(self.col()) <= self.indent {
                    self.low_line = self.line + 1;
                }
                self.drop_unindented_keys();
                return Ok(());
            }
            if self.flow_level == 0 {
                self.allow_simple_key = true;
            }
        }
    }

    fn only_spaces_before(&self) -> bool {
        let before = &self.src.bytes[..self.pos];
        let spaces = before.iter().rev().take_while(|&&b| b == b' ').count();
        let line = &before[..before.len() - spaces];
        matches!(line.last(), None | Some(b'\r' | b'\n')) || line.ends_with(BOM)
    }

    fn is_skippable_bom(&mut self) -> bool {
        if self.col() != 0 || !self.src.starts_with_bom(self.pos) {
            return false;
        }
        match self.last().map(|t| t.kind) {
            None | Some(Kind::DocumentEnd) => true,
            Some(Kind::Directive) => false,
            Some(_) => self.at_document_edge(),
        }
    }

    /// At `---` or `...`, or a byte order mark that belongs to one or to the end.
    #[inline]
    fn at_document_edge(&mut self) -> bool {
        matches!(self.peek(), b'-' | b'.' | 0xef)
            && self.col() == 0
            && (self.src.at_document_marker(self.pos)
                || self.flow_level == 0 && self.bom_before_edge())
    }

    /// Looks ahead over byte order marks, blank lines and comments. All lines
    /// passed have the same answer, so it is kept to avoid quadratic time (D7).
    fn bom_before_edge(&mut self) -> bool {
        if !self.src.starts_with_bom(self.pos) {
            return false;
        }
        let (start, end, answer) = self.edge;
        if (start..end).contains(&self.pos) {
            return answer;
        }
        let mut at = self.pos;
        let answer = loop {
            while self.src.starts_with_bom(at) {
                at += BOM.len();
            }
            if self.src.at_document_marker(at) {
                break true;
            }
            while matches!(self.src.byte(at), b' ' | b'\t') {
                at += 1;
            }
            if self.src.byte(at) == b'#' {
                while !self.src.at_line_end(at) {
                    at += 1;
                }
            }
            match self.src.line_break(at) {
                0 => break self.src.byte(at) == 0,
                length => at += length,
            }
        };
        self.edge = (self.pos, at, answer);
        answer
    }

    /// D9, for lines inside a scalar.
    fn note_low_lines(&mut self) {
        let Some(&token) = self.tokens.last() else {
            return;
        };
        if token.kind != Kind::Scalar || token.start.line == token.end.line {
            return;
        }
        let mut at = token.start.at();
        let mut line = token.start.line;
        while at < token.end.at() {
            let length = self.src.line_break(at);
            if length == 0 {
                at += 1;
                continue;
            }
            at += length;
            line += 1;
            let rest = &self.src.bytes[at..token.end.at()];
            let spaces = rest.iter().take_while(|&&b| b == b' ').count();
            let blanks = rest.iter().take_while(|&&b| b == b' ' || b == b'\t');
            let content = at + blanks.count();
            let is_blank = content >= token.end.at() || self.src.line_break(content) > 0;
            if !is_blank && spaces as i64 <= self.indent {
                self.low_line = line + 1;
            }
        }
    }

    // Tokens without text

    fn push_indicator(&mut self, kind: Kind, length: usize) {
        let start = self.mark();
        self.skip(length);
        self.tokens.push(Token::new(kind, start, self.mark()));
    }

    fn push_block_start(&mut self, kind: Kind) {
        if self.add_indent(self.col()) {
            let mark = self.mark();
            self.tokens.push(Token::new(kind, mark, mark));
        }
    }

    fn fetch_stream_end(&mut self) -> Result<()> {
        self.unwind_indent(-1);
        self.remove_possible_key()?;
        self.allow_simple_key = false;
        self.has_unused_marks |= self.long_keys.first().is_some();
        self.short_keys = PossibleKeys::default();
        self.long_keys = PossibleKeys::default();
        self.push_indicator(Kind::StreamEnd, 0);
        self.done = true;
        Ok(())
    }

    fn fetch_document_marker(&mut self, kind: Kind) -> Result<()> {
        self.unwind_indent(-1);
        self.remove_possible_key()?;
        self.allow_simple_key = false;
        self.push_indicator(kind, 3);
        Ok(())
    }

    fn fetch_flow_start(&mut self, kind: Kind) -> Result<()> {
        self.save_possible_key()?;
        self.flow_level += 1;
        self.flow_mappings.push(kind == Kind::FlowMappingStart);
        self.allow_simple_key = true;
        self.push_indicator(kind, 1);
        Ok(())
    }

    /// The level goes below 0 after a stray `]` or `}`, as in PyYAML.
    fn fetch_flow_end(&mut self, kind: Kind) -> Result<()> {
        self.remove_possible_key()?;
        self.flow_level -= 1;
        self.flow_mappings.pop();
        self.allow_simple_key = false;
        self.push_indicator(kind, 1);
        Ok(())
    }

    fn fetch_block_entry(&mut self) -> Result<()> {
        if self.flow_level == 0 {
            if !self.allow_simple_key {
                return Err(self.error("sequence entries are not allowed here"));
            }
            self.push_block_start(Kind::BlockSequenceStart);
        }
        self.allow_simple_key = true;
        self.remove_possible_key()?;
        self.push_indicator(Kind::BlockEntry, 1);
        Ok(())
    }

    fn fetch_key(&mut self) -> Result<()> {
        if self.flow_level == 0 {
            if !self.allow_simple_key {
                return Err(self.error("mapping keys are not allowed here"));
            }
            self.push_block_start(Kind::BlockMappingStart);
        }
        self.allow_simple_key = self.flow_level == 0;
        self.remove_possible_key()?;
        self.push_indicator(Kind::Key, 1);
        Ok(())
    }

    fn fetch_value(&mut self) -> Result<()> {
        if self.use_possible_key() {
            self.allow_simple_key = false;
        } else {
            if self.flow_level == 0 {
                if !self.allow_simple_key {
                    return Err(self.error("mapping values are not allowed here"));
                }
                self.push_block_start(Kind::BlockMappingStart);
            }
            self.allow_simple_key = self.flow_level == 0;
            self.remove_possible_key()?;
        }
        self.push_indicator(Kind::Value, 1);
        Ok(())
    }

    // Directives

    fn fetch_directive(&mut self) -> Result<()> {
        self.unwind_indent(-1);
        self.remove_possible_key()?;
        self.allow_simple_key = false;

        let start = self.mark();
        self.skip(1);
        let name = self.pos;
        self.scan_directive_name()?;
        let mut token = Token::new(Kind::Directive, start, start);
        match &self.src.bytes[name..self.pos] {
            b"YAML" => {
                token.style = Style::YamlDirective;
                self.scan_yaml_directive()?;
                token.end = self.mark();
            }
            b"TAG" => {
                token.style = Style::TagDirective;
                self.scan_tag_directive()?;
                token.end = self.mark();
            }
            _ => {
                token.end = self.mark();
                self.skip_line()?;
            }
        }
        self.skip_rest_of_line()?;
        self.tokens.push(token);
        Ok(())
    }

    fn scan_directive_name(&mut self) -> Result<()> {
        const PROBLEM: &str = "expected alphabetic or numeric character, but found ";
        let mut end = self.pos;
        if self.src.compat {
            while is_word(self.src.byte(end)) {
                end += 1;
            }
        } else {
            while !self.src.at_blank(end) && !self.src.starts_with_bom(end) {
                end += 1;
            }
        }
        if end == self.pos {
            return Err(self.error_here(PROBLEM));
        }
        self.skip_to(end, false)?;
        if self.src.at_separator(self.pos) {
            Ok(())
        } else {
            Err(self.error_here(PROBLEM))
        }
    }

    fn scan_yaml_directive(&mut self) -> Result<()> {
        self.skip_separators();
        self.scan_directive_number()?;
        if self.peek() != b'.' {
            return Err(self.error_here("expected a digit or '.', but found "));
        }
        self.skip(1);
        self.scan_directive_number()?;
        if self.src.at_separator(self.pos) {
            Ok(())
        } else {
            Err(self.error_here("expected a digit or ' ', but found "))
        }
    }

    fn scan_directive_number(&mut self) -> Result<()> {
        let digits = self.src.bytes[self.pos..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if digits == 0 {
            return Err(self.error_here("expected a digit, but found "));
        }
        if self.src.config && digits > MAX_DIGITS {
            let mut error = self.error("number is too long");
            error.kind = ErrorKind::HugeNumber;
            return Err(error);
        }
        self.skip(digits);
        Ok(())
    }

    fn scan_tag_directive(&mut self) -> Result<()> {
        self.skip_separators();
        self.scan_tag_handle()?;
        if self.peek() != b' ' && (self.src.compat || self.peek() != b'\t') {
            return Err(self.error_here("expected ' ', but found "));
        }
        self.skip_separators();
        self.scan_tag_uri(true)?;
        if self.src.at_separator(self.pos) {
            Ok(())
        } else {
            Err(self.error_here("expected ' ', but found "))
        }
    }

    /// After a directive or a block scalar header: a comment at most.
    fn skip_rest_of_line(&mut self) -> Result<()> {
        self.skip_separators();
        if self.peek() == b'#' {
            self.skip_line()?;
        }
        if !self.src.at_line_end(self.pos) {
            return Err(self.error_here("expected a comment or a line break, but found "));
        }
        self.skip_line_break();
        Ok(())
    }

    // Anchors, aliases and tags

    fn fetch_anchor(&mut self, kind: Kind) -> Result<()> {
        self.save_possible_key()?;
        self.allow_simple_key = false;
        let start = self.mark();
        self.skip(1);
        let mut end = self.pos;
        if self.src.compat {
            while is_word(self.src.byte(end)) {
                end += 1;
            }
        } else {
            end = self.fixed_anchor_end(kind);
        }
        if end == self.pos {
            return Err(self.error_here("expected alphabetic or numeric character, but found "));
        }
        self.skip_to(end, false)?;
        let ends_well = self.src.at_blank(self.pos)
            || matches!(
                self.peek(),
                b'?' | b':' | b',' | b']' | b'}' | b'%' | b'@' | b'`'
            );
        if !ends_well {
            return Err(self.error_here("expected alphabetic or numeric character, but found "));
        }
        self.tokens.push(Token::new(kind, start, self.mark()));
        Ok(())
    }

    /// F7.
    fn fixed_anchor_end(&self, kind: Kind) -> usize {
        let in_flow_alias = kind == Kind::Alias && self.flow_level != 0;
        let mut end = self.pos;
        while !self.src.at_blank(end)
            && !Self::is_flow_indicator(self.src.byte(end))
            && !self.src.starts_with_bom(end)
            && !(in_flow_alias && self.src.byte(end) == b':')
        {
            end += 1;
        }
        if end > self.pos && self.src.byte(end - 1) == b':' {
            end -= 1;
        }
        end
    }

    fn fetch_tag(&mut self) -> Result<()> {
        self.save_possible_key()?;
        self.allow_simple_key = false;
        let start = self.mark();
        if self.peek_at(1) == b'<' {
            self.skip(2);
            self.scan_tag_uri(true)?;
            if self.peek() != b'>' {
                return Err(self.error_here("expected '>', but found "));
            }
            self.skip(1);
        } else if self.src.at_blank(self.pos + 1) || self.ends_flow_tag(self.pos + 1) {
            self.skip(1);
        } else {
            let mut at = self.pos + 1;
            while !self.src.at_separator(at) && !self.ends_flow_tag(at) && self.src.byte(at) != b'!'
            {
                at += 1;
            }
            if self.src.byte(at) == b'!' {
                self.scan_tag_handle()?;
            } else {
                self.skip(1);
            }
            self.scan_tag_uri(false)?;
        }
        let ends_well = self.src.at_separator(self.pos)
            || self.ends_flow_tag(self.pos) && !matches!(self.peek(), b'[' | b'{');
        if !ends_well {
            return Err(self.error_here("expected ' ', but found "));
        }
        self.tokens.push(Token::new(Kind::Tag, start, self.mark()));
        Ok(())
    }

    /// F8: at a flow indicator inside `[]` or `{}`.
    fn ends_flow_tag(&self, at: usize) -> bool {
        !self.src.compat && self.flow_level != 0 && Self::is_flow_indicator(self.src.byte(at))
    }

    fn scan_tag_handle(&mut self) -> Result<()> {
        if self.peek() != b'!' {
            return Err(self.error_here("expected '!', but found "));
        }
        let mut length = 1;
        let next = self.peek_at(1);
        if next != b' ' && (self.src.compat || next != b'\t') {
            while is_word(self.peek_at(length)) {
                length += 1;
            }
            if self.peek_at(length) != b'!' {
                self.skip(length);
                return Err(self.error_here("expected '!', but found "));
            }
            length += 1;
        }
        self.skip(length);
        Ok(())
    }

    /// F8 and F9. `any` is false for a shorthand tag, which can't have flow
    /// indicators inside `[]` and `{}`.
    fn scan_tag_uri(&mut self, any: bool) -> Result<()> {
        let start = self.pos;
        loop {
            match self.peek() {
                b'%' => self.scan_uri_escapes()?,
                b',' | b'[' | b']' if !any && self.ends_flow_tag(self.pos) => break,
                b'#' if !self.src.compat => self.skip(1),
                b'-' | b';' | b'/' | b'?' | b':' | b'@' | b'&' | b'=' | b'+' | b'$' | b','
                | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')' | b'[' | b']' => {
                    self.skip(1);
                }
                b if b.is_ascii_alphanumeric() => self.skip(1),
                _ => break,
            }
        }
        if self.pos == start {
            return Err(self.error_here("expected URI, but found "));
        }
        Ok(())
    }

    fn scan_uri_escapes(&mut self) -> Result<()> {
        let mark = self.mark();
        let mut codes = Vec::new();
        while self.peek() == b'%' {
            self.skip(1);
            for k in 0..2 {
                if !self.peek_at(k).is_ascii_hexdigit() {
                    return Err(self.error_at(
                        k,
                        "expected URI escape sequence of 2 hexadecimal numbers, but found ",
                    ));
                }
            }
            codes.push(hex(self.peek()) << 4 | hex(self.peek_at(1)));
            self.skip(2);
        }
        let codes: Vec<u8> = codes.into_iter().map(|c| c as u8).collect();
        match std::str::from_utf8(&codes) {
            Ok(_) => Ok(()),
            Err(e) => Err(SyntaxError::new(mark, utf8_problem(&codes, e))),
        }
    }

    // Scalars

    fn fetch_quoted(&mut self, style: Style) -> Result<()> {
        self.save_possible_key()?;
        self.allow_simple_key = false;
        self.in_quotes = true;
        let token = self.scan_quoted(style);
        self.in_quotes = false;
        self.tokens.push(token?);
        Ok(())
    }

    fn scan_quoted(&mut self, style: Style) -> Result<Token> {
        let double = style == Style::Double;
        let stops = if double {
            &DOUBLE_QUOTED_STOPS
        } else {
            &SINGLE_QUOTED_STOPS
        };
        let mut token = Token::new(Kind::Scalar, self.mark(), self.mark());
        token.style = style;
        token.verbatim = true;
        token.empty = true;
        self.skip(1);
        loop {
            let (end, is_ascii) = if USES_MEMCHR && !double && !self.src.compat {
                self.src.find_or_line_end(self.pos, b'\'')
            } else {
                self.src.find_stop(self.pos, stops)
            };
            if end > self.pos {
                self.skip_to(end, is_ascii)?;
                token.empty = false;
            }
            match self.peek() {
                b'\'' if !double => {
                    if self.peek_at(1) != b'\'' {
                        break;
                    }
                    self.skip(2);
                    token.empty = false;
                    token.verbatim = false;
                }
                b'"' if double => break,
                b'\\' if double => {
                    token.verbatim = false;
                    token.empty &= !self.scan_escape()?;
                }
                0 => return Err(self.error("found unexpected end of stream")),
                _ => {
                    self.skip_line_break();
                    token.empty = false;
                    token.verbatim = false;
                    self.scan_quoted_breaks()?;
                }
            }
        }
        self.skip(1);
        token.end = self.mark();
        Ok(token)
    }

    /// Moves past an escape. Returns whether it stands for any characters.
    fn scan_escape(&mut self) -> Result<bool> {
        self.skip(1);
        let length = match self.peek() {
            b'0' | b'a' | b'b' | b't' | b'\t' | b'n' | b'v' | b'f' | b'r' | b'e' | b' ' | b'"'
            | b'\\' | b'/' | b'N' | b'_' | b'L' | b'P' => {
                self.skip(1);
                return Ok(true);
            }
            b'x' => 2,
            b'u' => 4,
            b'U' => 8,
            _ if self.skip_line_break() => return self.scan_quoted_breaks(),
            _ => return Err(self.error_here("found unknown escape character ")),
        };
        self.skip(1);
        let mut code = 0u32;
        for k in 0..length {
            let digit = self.peek_at(k);
            if !digit.is_ascii_hexdigit() {
                let problem =
                    format!("expected escape sequence of {length} hexadecimal numbers, but found ");
                return Err(self.error_at(k, &problem));
            }
            code = code << 4 | hex(digit);
        }
        if code > 0x10_ffff {
            return Err(self.error("found escape sequence for a character above U+10FFFF"));
        }
        self.skip(length);
        Ok(true)
    }

    /// Blank lines inside quotes. Returns whether there were any.
    fn scan_quoted_breaks(&mut self) -> Result<bool> {
        let mut found = false;
        loop {
            if self.src.at_document_marker(self.pos) {
                return Err(self.error("found unexpected document separator"));
            }
            while matches!(self.peek(), b' ' | b'\t') {
                self.skip(1);
            }
            if !self.skip_line_break() {
                return Ok(found);
            }
            found = true;
        }
    }

    fn fetch_plain(&mut self) -> Result<()> {
        self.save_possible_key()?;
        self.allow_simple_key = false;
        let mut token = Token::new(Kind::Scalar, self.mark(), self.mark());
        let indent = self.indent + 1;
        let in_flow = self.flow_level != 0;
        loop {
            if self.peek() == b'#' {
                break;
            }
            let (end, is_ascii) = self.plain_run_end(in_flow);
            if end == self.pos {
                break;
            }
            self.allow_simple_key = false;
            self.skip_to(end, is_ascii)?;
            token.end = self.mark();
            let more = if self.src.compat {
                self.scan_plain_spaces()
            } else {
                self.scan_plain_spaces_fixed(indent)
            };
            if !more || !in_flow && i64::from(self.col()) < indent {
                break;
            }
        }
        token.verbatim = token.start.line == token.end.line;
        self.tokens.push(token);
        Ok(())
    }

    /// Where a part of a plain scalar ends, and whether it is all ASCII. It may have
    /// single spaces, because most scalars with spaces only have those.
    fn plain_run_end(&self, in_flow: bool) -> (usize, bool) {
        let stops = if in_flow {
            &FLOW_PLAIN_STOPS
        } else {
            &PLAIN_STOPS
        };
        let mut is_ascii = true;
        let mut end = self.pos;
        loop {
            let part_is_ascii;
            (end, part_is_ascii) = self.src.find_stop(end, stops);
            is_ascii &= part_is_ascii;
            match self.src.byte(end) {
                b' ' if !stops[usize::from(self.src.byte(end + 1))] => {}
                b':' => {
                    let next = end + 1;
                    if self.src.at_blank(next)
                        || in_flow && Self::is_flow_indicator(self.src.byte(next))
                    {
                        break;
                    }
                }
                b'#' => {}
                b'?' if !self.src.compat => {}
                _ => break,
            }
            end += 1;
        }
        (end, is_ascii)
    }

    /// Moves past the space after a part of a plain scalar. Returns whether the
    /// scalar may continue.
    fn scan_plain_spaces(&mut self) -> bool {
        let start = self.pos;
        self.skip_spaces();
        if !self.skip_line_break() {
            return self.pos > start;
        }
        self.allow_simple_key = true;
        loop {
            // Always at the start of a line here.
            if self.src.at_document_marker(self.pos) {
                return false;
            }
            self.skip_spaces();
            if !self.skip_line_break() {
                return true;
            }
        }
    }

    /// F2 and F10.
    fn scan_plain_spaces_fixed(&mut self, indent: i64) -> bool {
        let start = self.pos;
        self.skip_separators();
        if !self.skip_line_break() {
            return self.pos > start;
        }
        self.allow_simple_key = true;
        while !self.at_document_edge() {
            match self.peek() {
                b' ' => self.skip_spaces(),
                b'\t' => {
                    let mut end = self.pos;
                    while matches!(self.src.byte(end), b' ' | b'\t') {
                        end += 1;
                    }
                    if !self.src.at_line_end(end)
                        && i64::from(self.col()) < indent
                        && self.only_spaces_before()
                    {
                        // Not indented enough. scan_to_next_token_fixed reports it.
                        return true;
                    }
                    self.skip(end - self.pos);
                    self.allow_simple_key = false;
                }
                _ => {
                    if !self.skip_line_break() {
                        return true;
                    }
                    self.allow_simple_key = true;
                }
            }
        }
        false
    }

    fn fetch_block_scalar(&mut self, style: Style) -> Result<()> {
        self.allow_simple_key = true;
        self.remove_possible_key()?;
        let mut token = Token::new(Kind::Scalar, self.mark(), self.mark());
        token.style = style;
        self.skip(1);
        let (keep, increment) = self.scan_block_header()?;
        self.skip_rest_of_line()?;

        let min_indent = (self.indent + 1).max(1);
        let has_breaks;
        let indent;
        if let Some(increment) = increment {
            indent = min_indent + i64::from(increment) - 1;
            (has_breaks, token.end) = self.scan_block_breaks(indent);
        } else {
            let max_indent;
            (has_breaks, max_indent, token.end) = self.scan_block_indentation();
            let is_unindented = !self.src.compat && self.indent == -1 && max_indent == 0;
            indent = if is_unindented {
                0
            } else {
                min_indent.max(i64::from(max_indent))
            };
        }
        token.empty = !(keep && has_breaks);
        while i64::from(self.col()) == indent && !self.block_scalar_ends(indent) {
            token.empty = false;
            self.skip_line()?;
            self.skip_line_break();
            token.end = self.scan_block_breaks(indent).1;
        }
        token.indent = u32::try_from(indent).unwrap_or(u32::MAX);
        self.tokens.push(token);
        Ok(())
    }

    fn block_scalar_ends(&mut self, indent: i64) -> bool {
        self.peek() == 0 || !self.src.compat && indent == 0 && self.at_document_edge()
    }

    /// Returns whether the header has a `+`, and its indentation number.
    fn scan_block_header(&mut self) -> Result<(bool, Option<u8>)> {
        let mut keep = false;
        let mut increment = None;
        let chomping_first = matches!(self.peek(), b'+' | b'-');
        for part in 0..2 {
            let byte = self.peek();
            if chomping_first == (part == 0) {
                if !matches!(byte, b'+' | b'-') {
                    continue;
                }
                keep = byte == b'+';
            } else {
                if byte == b'0' {
                    return Err(
                        self.error("expected indentation indicator in the range 1-9, but found 0")
                    );
                }
                if !byte.is_ascii_digit() {
                    break;
                }
                increment = Some(byte - b'0');
            }
            self.skip(1);
        }
        if self.src.at_separator(self.pos) {
            Ok((keep, increment))
        } else {
            Err(self.error_here("expected chomping or indentation indicators, but found "))
        }
    }

    /// Leading blank lines. Returns whether there were any, the most spaces on a
    /// line, and the position after the last line break.
    fn scan_block_indentation(&mut self) -> (bool, u32, Mark) {
        let mut found = false;
        let mut max_indent = 0;
        let mut end = self.mark();
        loop {
            self.skip_spaces();
            max_indent = max_indent.max(self.col());
            if !self.skip_line_break() {
                return (found, max_indent, end);
            }
            found = true;
            end = self.mark();
        }
    }

    fn scan_block_breaks(&mut self, indent: i64) -> (bool, Mark) {
        let mut found = false;
        let mut end = self.mark();
        loop {
            let missing = usize::try_from(indent - i64::from(self.col())).unwrap_or(0);
            let rest = &self.src.bytes[self.pos..];
            self.skip(text::count_spaces(&rest[..missing.min(rest.len())]));
            if !self.skip_line_break() {
                return (found, end);
            }
            found = true;
            end = self.mark();
        }
    }
}

impl SyntaxError {
    pub fn new(mark: Mark, problem: impl Into<Cow<'static, str>>) -> Box<Self> {
        Box::new(SyntaxError {
            line: mark.line,
            col: mark.col,
            problem: problem.into().into_owned().into_bytes(),
            kind: ErrorKind::Syntax,
        })
    }
}

pub fn unacceptable(c: u32) -> String {
    format!("unacceptable character #x{c:04x}: special characters are not allowed")
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'
}

pub fn hex(digit: u8) -> u32 {
    char::from(digit).to_digit(16).unwrap_or(0)
}

/// Python's description of a UTF-8 error.
fn utf8_problem(codes: &[u8], error: std::str::Utf8Error) -> String {
    let start = error.valid_up_to();
    let first = codes[start];
    let (length, reason) = match error.error_len() {
        None => (codes.len() - start, "unexpected end of data"),
        Some(1) if !(0xc2..0xf5).contains(&first) => (1, "invalid start byte"),
        Some(length) => (length, "invalid continuation byte"),
    };
    let place = if length == 1 {
        format!("byte 0x{first:02x} in position {start}")
    } else {
        format!("bytes in position {start}-{}", start + length - 1)
    };
    format!("'utf-8' codec can't decode {place}: {reason}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tokens as `name line:column-line:column`, and whether an error follows.
    fn scan(text: &str, compat: bool) -> (Vec<String>, bool) {
        let bytes = [text.as_bytes(), b"\0"].concat();
        let scan = super::scan(Source::new(&bytes, compat));
        let describe = |t: &Token| {
            let (from, to) = (t.start, t.end);
            let place = format!("{}:{}-{}:{}", from.line, from.col, to.line, to.col);
            format!("{:?} {place}", t.kind)
        };
        (
            scan.tokens.iter().map(describe).collect(),
            scan.error.is_some(),
        )
    }

    #[test]
    fn positions_count_characters() {
        let (tokens, _) = scan("\u{feff}é: \"😀\"\n- x", true);
        assert_eq!(
            tokens[..5],
            [
                "StreamStart 0:0-0:0",
                "BlockMappingStart 0:0-0:0",
                "Key 0:0-0:0",
                "Scalar 0:0-0:1",
                "Value 0:1-0:2",
            ]
        );
        assert_eq!(tokens[5], "Scalar 0:3-0:6");
    }

    #[test]
    fn line_separators() {
        let text = "\"a\u{2028}b\" ";
        assert!(scan(text, true).0.contains(&"Scalar 0:0-1:2".to_string()));
        assert!(scan(text, false).0.contains(&"Scalar 0:0-0:5".to_string()));
        assert!(
            scan("'a\rb' ", false)
                .0
                .contains(&"Scalar 0:0-1:2".to_string())
        );
    }

    #[test]
    fn possible_keys_are_held_back() {
        // `[` might be a key, so the error in it comes before it.
        let (tokens, failed) = scan("- [\n\tfoo]", true);
        assert_eq!(tokens.len(), 3);
        assert!(failed);
    }

    #[test]
    fn key_length() {
        for (length, is_key) in [(1024, true), (1025, false)] {
            let text = format!("{}: b", "é".repeat(length));
            assert_eq!(!scan(&text, false).1, is_key, "{length}");
            assert_eq!(!scan(&text, true).1, is_key, "{length}");
        }
    }

    #[test]
    fn long_keys_move_no_tokens() {
        let n = 5000;
        let text = format!("{}a{}}}", "{".repeat(n), "}: b".repeat(n - 1));
        let mut tokens = Vec::new();
        assert_eq!(steps::count(|| tokens = scan(&text, false).0), 0);
        // Stream start and end, a scalar in the middle, and 5 for each level.
        assert_eq!(tokens.len(), 3 + 5 * n - 3);
        let keys = tokens.iter().filter(|t| t.starts_with("Key")).count();
        assert_eq!(keys, n - 1);
        assert!(!tokens.iter().any(|t| t.starts_with("MaybeKey")));
    }

    #[test]
    fn short_keys_move_few_tokens() {
        let text = "- [[[a, b]: c, d]: e, f]: g\n".repeat(1000);
        for compat in [true, false] {
            let steps = steps::count(|| assert!(!scan(&text, compat).1));
            assert!(steps < 100_000, "{steps}");
        }
    }

    #[test]
    fn size_of_token() {
        assert!(size_of::<Token>() <= 32, "{}", size_of::<Token>());
    }
}
