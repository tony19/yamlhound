//! The rules, and what they have in common.

mod anchors;
mod collections;
mod comments;
mod indentation;
mod keys;
mod lines;
mod options;
mod quoted_strings;
mod simple;
mod spaces;
mod values;

use std::borrow::Cow;
use std::fmt;

use crate::scalar;
use crate::scanner::Source;
use crate::text;
use crate::token::{Kind, Mark, Token};

pub use options::{
    Checker, Options, PATTERN_OPTIONS, Value, defaults, unsupported_pattern, validate,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Warning,
    Error,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Level::Warning => "warning",
            Level::Error => "error",
        }
    }
}

macro_rules! rule_ids {
    ($($id:ident $name:literal)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum RuleId { $($id),* }

        impl RuleId {
            pub const ALL: &[RuleId] = &[$(RuleId::$id),*];

            pub fn name(self) -> &'static str {
                match self { $(RuleId::$id => $name),* }
            }
        }
    };
}

rule_ids! {
    Anchors "anchors"
    Braces "braces"
    Brackets "brackets"
    Colons "colons"
    Commas "commas"
    Comments "comments"
    CommentsIndentation "comments-indentation"
    DocumentEnd "document-end"
    DocumentStart "document-start"
    EmptyLines "empty-lines"
    EmptyValues "empty-values"
    FloatValues "float-values"
    Hyphens "hyphens"
    Indentation "indentation"
    KeyDuplicates "key-duplicates"
    KeyOrdering "key-ordering"
    LineLength "line-length"
    NewLineAtEndOfFile "new-line-at-end-of-file"
    NewLines "new-lines"
    OctalValues "octal-values"
    QuotedStrings "quoted-strings"
    TrailingSpaces "trailing-spaces"
    Truthy "truthy"
}

impl RuleId {
    pub fn from_name(name: &[u8]) -> Option<Self> {
        let mut all = Self::ALL.iter().copied();
        all.find(|id| id.name().as_bytes() == name)
    }

    /// A set of rules is a number with one bit for each.
    pub fn bit(self) -> u32 {
        1 << self as u32
    }
}

/// An integer in a config. Python also takes `true` and `false` for one, and
/// prints them as such. Numbers with more than 36 digits are cut to that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Int {
    pub value: i128,
    pub is_bool: bool,
}

impl Int {
    pub const fn new(value: i128) -> Self {
        Int {
            value,
            is_bool: false,
        }
    }
}

impl fmt::Display for Int {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match (self.is_bool, self.value) {
            (true, 0) => f.write_str("False"),
            (true, _) => f.write_str("True"),
            (false, value) => value.fmt(f),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Problem {
    pub line: u32,
    pub column: i128,
    pub level: Level,
    pub text: Cow<'static, [u8]>,
    /// `None` for syntax errors.
    pub rule: Option<RuleId>,
}

/// Collects the problems that a rule finds.
pub struct Report<'p> {
    pub problems: &'p mut Vec<Problem>,
    pub rule: RuleId,
    pub level: Level,
}

impl Report<'_> {
    /// `line` and `column` count from 1.
    pub fn add(&mut self, line: u32, column: impl Into<i128>, text: impl Into<Text>) {
        self.problems.push(Problem {
            line,
            column: column.into(),
            level: self.level,
            text: text.into().0,
            rule: Some(self.rule),
        });
    }

    /// A problem at a mark, which counts from 0.
    pub fn add_at(&mut self, mark: Mark, text: impl Into<Text>) {
        self.add(mark.line + 1, mark.col + 1, text);
    }
}

pub struct Text(Cow<'static, [u8]>);

impl From<&'static str> for Text {
    fn from(text: &'static str) -> Self {
        Text(Cow::Borrowed(text.as_bytes()))
    }
}

impl From<String> for Text {
    fn from(text: String) -> Self {
        Text(Cow::Owned(text.into_bytes()))
    }
}

impl From<Vec<u8>> for Text {
    fn from(text: Vec<u8>) -> Self {
        Text(Cow::Owned(text))
    }
}

/// A message with a value from the file between double quotes.
fn with_value(before: &str, value: &[u8], after: &str) -> Vec<u8> {
    [before.as_bytes(), b"\"", value, b"\"", after.as_bytes()].concat()
}

/// yamllint crashes here. The rule reports nothing for this token or line, and
/// must not have changed its state for it yet (D21).
pub struct Crash;

pub type Outcome = Result<(), Crash>;

/// A token and its neighbours.
#[derive(Clone, Copy)]
pub struct View<'a> {
    pub src: &'a Source<'a>,
    pub token: Token,
    pub prev: Option<Token>,
    pub next: Option<Token>,
    pub next_next: Option<Token>,
}

impl<'a> View<'a> {
    fn value_of(&self, token: &Token) -> Cow<'a, [u8]> {
        scalar::value(token, self.src)
    }

    fn prev_is(&self, kinds: &[Kind]) -> bool {
        self.prev.is_some_and(|t| kinds.contains(&t.kind))
    }

    fn next_is(&self, kinds: &[Kind]) -> bool {
        self.next.is_some_and(|t| kinds.contains(&t.kind))
    }

    /// A plain scalar without a tag.
    fn untagged_plain_scalar(&self) -> Option<Cow<'a, [u8]>> {
        (self.token.is_plain_scalar() && !self.prev_is(&[Kind::Tag]))
            .then(|| self.value_of(&self.token))
    }
}

#[derive(Clone, Copy)]
pub struct Comment<'a> {
    pub src: &'a Source<'a>,
    /// Both count from 1.
    pub line: u32,
    pub column: u32,
    pub pos: usize,
    pub before: Token,
    pub after: Token,
    /// Column of the previous comment between the same tokens, and whether it
    /// was inline.
    pub previous: Option<(u32, bool)>,
    /// How far the line with `before` is indented. Only set for a comment on a
    /// later line.
    pub indent_before: u32,
}

impl<'a> Comment<'a> {
    /// The rest of the file. The comment ends at `\n`, but searching for that here
    /// would take quadratic time in a file with only `\r`.
    pub fn rest(&self) -> &'a [u8] {
        &self.src.text()[self.pos..]
    }

    /// Whether there is a token before it on the line.
    pub fn is_inline(&self) -> bool {
        self.before.kind != Kind::StreamStart
            && self.line == self.before.end.line + 1
            && !ends_after_newline(self.src, self.before.end)
    }
}

/// Some tokens end at the start of the next line.
fn ends_after_newline(src: &Source, end: Mark) -> bool {
    end.pos > 0 && src.byte(end.at() - 1) == b'\n'
}

/// A line up to `\n` or `\r\n`.
#[derive(Clone, Copy)]
pub struct Line<'a> {
    pub src: &'a Source<'a>,
    pub number: u32,
    pub start: usize,
    pub end: usize,
}

impl<'a> Line<'a> {
    pub fn content(&self) -> &'a [u8] {
        &self.src.bytes[self.start..self.end]
    }
}

pub trait TokenRule {
    fn check(&mut self, view: &View, report: &mut Report) -> Outcome;
}

pub trait CommentRule {
    fn check(&self, comment: &Comment, report: &mut Report);
}

pub trait LineRule {
    fn check(&self, line: &Line, report: &mut Report) -> Outcome;
}

/// The code points from one place to another.
fn distance(src: &Source, from: Mark, to: Mark) -> i128 {
    let count = |from: Mark, to: Mark| text::char_count(&src.bytes[from.at()..to.at()]) as i128;
    if from.pos <= to.pos {
        count(from, to)
    } else {
        -count(to, from)
    }
}

/// How many spaces there may be. -1 is for no limit.
#[derive(Clone, Copy)]
struct Limit {
    min: Int,
    max: Int,
    too_few: &'static str,
    too_many: &'static str,
}

impl Limit {
    fn max(max: Int, too_many: &'static str) -> Self {
        Limit {
            min: Int::new(-1),
            max,
            too_few: "",
            too_many,
        }
    }

    fn check(&self, spaces: i128, line: u32, column: u32, report: &mut Report) {
        if self.max.value != -1 && spaces > self.max.value {
            report.add(line + 1, column, self.too_many);
        } else if self.min.value != -1 && spaces < self.min.value {
            report.add(line + 1, column + 1, self.too_few);
        }
    }
}

fn spaces_after(view: &View, limit: Limit, report: &mut Report) {
    let token = &view.token;
    if let Some(next) = view.next
        && token.end.line == next.start.line
    {
        let spaces = distance(view.src, token.end, next.start);
        limit.check(spaces, token.start.line, next.start.col, report);
    }
}

fn spaces_before(view: &View, limit: Limit, report: &mut Report) {
    let start = view.token.start;
    if let Some(prev) = view.prev
        && prev.end.line == start.line
        && !ends_after_newline(view.src, prev.end)
    {
        let spaces = distance(view.src, prev.end, start);
        limit.check(spaces, start.line, start.col, report);
    }
}

/// Whether a key token is a `?`.
fn is_explicit_key(view: &View) -> bool {
    view.token.start.pos < view.token.end.pos && view.src.byte(view.token.start.at()) == b'?'
}
