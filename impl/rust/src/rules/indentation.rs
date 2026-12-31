//! The `indentation` rule, step by step as in yamllint, because its results
//! depend on the exact state that it keeps.

use super::{Int, Outcome, Report, TokenRule, View, is_explicit_key};
use crate::scanner::Source;
use crate::search;
use crate::text::{self, BOM};
use crate::token::{Kind, Kinds, Style, Token};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndentSequences {
    Yes,
    No,
    Whatever,
    Consistent,
}

#[derive(Clone, Debug)]
pub struct Options {
    /// `None` for `consistent`.
    pub spaces: Option<Int>,
    pub indent_sequences: IndentSequences,
    pub check_multi_line_strings: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Type {
    Root,
    BlockMapping,
    FlowMapping,
    BlockSequence,
    FlowSequence,
    BlockEntry,
    Key,
    Value,
}

#[derive(Clone, Copy, Debug)]
struct Parent {
    kind: Type,
    indent: i128,
    line_indent: Option<u32>,
    explicit_key: bool,
    implicit_block_seq: bool,
}

/// Why yamllint gives up on a token.
enum Stop {
    /// An assertion fails, which is reported.
    Assertion,
    /// Any other exception, which isn't.
    Crash,
}

type Step<T> = Result<T, Stop>;

pub struct Rule<'o> {
    options: &'o Options,
    spaces: Option<i128>,
    indent_sequences: IndentSequences,
    stack: Vec<Parent>,
    /// Number of the last line with a visible token so far, from 1.
    current_line: u32,
    current_line_indent: Option<u32>,
}

impl<'o> Rule<'o> {
    pub fn new(options: &'o Options) -> Self {
        let mut rule = Rule {
            options,
            spaces: options.spaces.map(|s| s.value),
            indent_sequences: options.indent_sequences,
            stack: Vec::new(),
            current_line: 0,
            current_line_indent: None,
        };
        rule.push(Type::Root, 0, None);
        rule
    }

    fn push(&mut self, kind: Type, indent: i128, line_indent: Option<u32>) {
        self.stack.push(Parent {
            kind,
            indent,
            line_indent,
            explicit_key: false,
            implicit_block_seq: false,
        });
    }

    /// Entry number `depth` of the stack, counted from 1 at the top.
    #[inline]
    fn parent(&self, depth: usize) -> Step<&Parent> {
        let index = self.stack.len().wrapping_sub(depth);
        self.stack.get(index).ok_or(Stop::Crash)
    }

    /// The indentation inside something that is indented by `base`. The first
    /// time, it is learned from what is found.
    fn detect_indent(&mut self, base: i128, src: &Source, next: &Token) -> i128 {
        let found = i128::from(next.start.col);
        if self.spaces.is_none() && is_tab_indented(src, next) {
            return found;
        }
        self.learn_indent(base, found)
    }

    fn learn_indent(&mut self, base: i128, found: i128) -> i128 {
        base.saturating_add(*self.spaces.get_or_insert(found - base))
    }

    fn step(&mut self, view: &View, report: &mut Report) -> Step<()> {
        let token = view.token;
        let is_visible = !matches!(
            token.kind,
            Kind::StreamStart | Kind::StreamEnd | Kind::BlockEnd
        ) && !(token.kind == Kind::Scalar && token.empty);
        let first_in_line = is_visible && token.start.line + 1 > self.current_line;
        let found = i128::from(token.start.col);

        if first_in_line {
            self.check_first_in_line(view, found, report)?;
        }
        if token.kind == Kind::Scalar && self.options.check_multi_line_strings {
            self.check_scalar(view, report)?;
        }
        if is_visible {
            self.current_line = real_end_line(view.src, token);
            if first_in_line {
                self.current_line_indent = Some(token.start.col);
            }
        }
        let mut view = *view;
        self.enter(&mut view)?;
        self.leave(&view)
    }

    fn check_first_in_line(&mut self, view: &View, found: i128, report: &mut Report) -> Step<()> {
        let token = view.token;
        let parent = self.parent(1)?;
        let mut expected = parent.indent;
        if matches!(token.kind, Kind::FlowMappingEnd | Kind::FlowSequenceEnd) {
            expected = parent.line_indent.ok_or(Stop::Crash)?.into();
        } else if parent.kind == Type::Key && parent.explicit_key && token.kind != Kind::Value {
            expected = self.detect_indent(expected, view.src, token);
        }
        if found != expected {
            if expected < 0 {
                let least = Int::new(found + 1);
                let text = format_args!("wrong indentation: expected at least {least}");
                report.add_at(token.start, text);
            } else {
                add_wrong(report, token.start.line + 1, found, expected);
            }
        }
        Ok(())
    }

    fn check_scalar(&mut self, view: &View, report: &mut Report) -> Step<()> {
        let token = view.token;
        if token.start.line == token.end.line {
            return Ok(());
        }
        let bytes = view.src.bytes;
        let mut expected = None;
        let mut line = token.start.line + 1;
        let mut at = token.start.at();
        while let Some(next) = bytes
            .get(at..token.end.at() - 1)
            .and_then(|rest| search::position(rest, b'\n'))
        {
            at += next + 1;
            line += 1;
            let spaces = text::count_spaces(&bytes[at..]);
            if bytes[at + spaces] == b'\n' {
                continue;
            }
            let found = spaces as i128;
            let expected = match expected {
                Some(expected) => expected,
                None => *expected.insert(self.expected_in_scalar(token, found)?),
            };
            if found != expected {
                add_wrong(report, line, found, expected);
            }
        }
        Ok(())
    }

    fn expected_in_scalar(&mut self, token: &Token, found: i128) -> Step<i128> {
        let column = i128::from(token.start.col);
        if token.is_unindented() {
            return Ok(0);
        }
        match token.style {
            Style::Single | Style::Double => return Ok(column + 1),
            Style::Literal | Style::Folded => {}
            _ => return Ok(column),
        }
        let parent = self.parent(1)?;
        let base = match parent.kind {
            Type::BlockEntry => column,
            Type::Key if !parent.explicit_key => return Err(Stop::Assertion),
            Type::Key => column,
            Type::Value if token.start.line + 1 > self.current_line => parent.indent,
            Type::Value => {
                let key = self.parent(2)?;
                if key.explicit_key { column } else { key.indent }
            }
            _ => parent.indent,
        };
        Ok(self.learn_indent(base, found))
    }

    /// Adds what the token opens.
    fn enter(&mut self, view: &mut View) -> Step<()> {
        let token = view.token;
        let column = i128::from(token.start.col);
        match token.kind {
            Kind::BlockMappingStart | Kind::BlockSequenceStart => {
                let (first, kind) = if token.kind == Kind::BlockMappingStart {
                    (Kind::Key, Type::BlockMapping)
                } else {
                    (Kind::BlockEntry, Type::BlockSequence)
                };
                match view.next {
                    Some(next) if next.kind == first && next.start.line == token.start.line => {
                        self.push(kind, column, None);
                    }
                    _ => return Err(Stop::Assertion),
                }
            }
            Kind::FlowMappingStart | Kind::FlowSequenceStart => {
                let next = view.next.ok_or(Stop::Crash)?;
                let line_indent = self.current_line_indent.ok_or(Stop::Crash)?;
                let indent = if next.start.line == token.start.line {
                    i128::from(next.start.col)
                } else {
                    self.detect_indent(line_indent.into(), view.src, next)
                };
                let kind = if token.kind == Kind::FlowMappingStart {
                    Type::FlowMapping
                } else {
                    Type::FlowSequence
                };
                self.push(kind, indent, Some(line_indent));
            }
            Kind::BlockEntry
                if !view.next_is(const { Kinds::of(&[Kind::BlockEntry, Kind::BlockEnd]) }) =>
            {
                // There is no start token for a sequence that isn't indented.
                if self.parent(1)?.kind != Type::BlockSequence {
                    self.push(Type::BlockSequence, column, None);
                    if let Some(parent) = self.stack.last_mut() {
                        parent.implicit_block_seq = true;
                    }
                }
                let next = view.next.ok_or(Stop::Crash)?;
                let next_column = i128::from(next.start.col);
                let indent = if next.start.line == token.end.line || next_column == column {
                    next_column
                } else {
                    self.detect_indent(column, view.src, next)
                };
                self.push(Type::BlockEntry, indent, None);
            }
            Kind::Key => {
                let indent = self.parent(1)?.indent;
                self.push(Type::Key, indent, None);
                if let Some(parent) = self.stack.last_mut() {
                    parent.explicit_key = is_explicit_key(view);
                }
            }
            Kind::Value => self.enter_value(view)?,
            _ => {}
        }
        Ok(())
    }

    /// May change `view.next`, which matters for `leave` too.
    fn enter_value(&mut self, view: &mut View) -> Step<()> {
        let key = *self.parent(1)?;
        if key.kind != Type::Key {
            return Err(Stop::Assertion);
        }
        let prev = view.prev.ok_or(Stop::Crash)?;
        let mut next = view.next.ok_or(Stop::Crash)?;
        // An anchor or tag may be on the line before the value.
        if matches!(next.kind, Kind::Anchor | Kind::Tag) && next.start.line == prev.start.line {
            let next_next = view.next_next.ok_or(Stop::Crash)?;
            if next.start.line < next_next.start.line {
                next = next_next;
                view.next = Some(next);
            }
        }
        if matches!(
            next.kind,
            Kind::BlockEnd | Kind::FlowMappingEnd | Kind::FlowSequenceEnd | Kind::Key
        ) {
            return Ok(());
        }
        let next_column = i128::from(next.start.col);
        let is_sequence = matches!(next.kind, Kind::BlockSequenceStart | Kind::BlockEntry);
        let indent = if key.explicit_key {
            self.detect_indent(key.indent, view.src, next)
        } else if next.start.line == prev.start.line {
            next_column
        } else if is_sequence {
            let is_indented = next_column != key.indent;
            if self.indent_sequences == IndentSequences::Consistent {
                self.indent_sequences = if is_indented {
                    IndentSequences::Yes
                } else {
                    IndentSequences::No
                };
                if is_indented {
                    self.detect_indent(key.indent, view.src, next)
                } else {
                    key.indent
                }
            } else {
                match self.indent_sequences {
                    IndentSequences::No => key.indent,
                    IndentSequences::Whatever if !is_indented => key.indent,
                    // It should be indented, but nothing tells by how much yet.
                    IndentSequences::Yes if !is_indented && self.spaces.is_none() => -1,
                    _ => self.detect_indent(key.indent, view.src, next),
                }
            }
        } else {
            self.detect_indent(key.indent, view.src, next)
        };
        self.push(Type::Value, indent, None);
        Ok(())
    }

    /// Removes what ends with the token.
    fn leave(&mut self, view: &View) -> Step<()> {
        let kind = view.token.kind;
        let is_property = matches!(kind, Kind::Anchor | Kind::Tag);
        let mut consumed = false;
        loop {
            let parent = self.parent(1)?;
            let ends_collection = match parent.kind {
                Type::FlowSequence => kind == Kind::FlowSequenceEnd,
                Type::FlowMapping => kind == Kind::FlowMappingEnd,
                Type::BlockMapping | Type::BlockSequence => {
                    kind == Kind::BlockEnd && !parent.implicit_block_seq
                }
                _ => false,
            };
            if ends_collection && !consumed {
                self.stack.pop();
                consumed = true;
            } else if parent.kind == Type::BlockEntry
                && kind != Kind::BlockEntry
                && self.parent(2)?.implicit_block_seq
                && !is_property
                && !view.next_is(const { Kinds::of(&[Kind::BlockEntry]) })
            {
                self.stack.pop();
                self.stack.pop();
            } else if parent.kind == Type::BlockEntry
                && view.next_is(const { Kinds::of(&[Kind::BlockEntry, Kind::BlockEnd]) })
            {
                self.stack.pop();
            } else if parent.kind == Type::Value && kind != Kind::Value && !is_property {
                if self.parent(2)?.kind != Type::Key {
                    return Err(Stop::Assertion);
                }
                self.stack.pop();
                self.stack.pop();
            } else if parent.kind == Type::Key
                && view.next_is(
                    const {
                        Kinds::of(&[
                            Kind::BlockEnd,
                            Kind::FlowMappingEnd,
                            Kind::FlowSequenceEnd,
                            Kind::Key,
                        ])
                    },
                )
            {
                // A key without a value.
                self.stack.pop();
            } else {
                return Ok(());
            }
        }
    }
}

impl<'a> TokenRule<'a> for Rule<'_> {
    fn kinds(&self) -> Kinds {
        Kinds::ALL
    }

    fn check(&mut self, view: &View<'a>, report: &mut Report) -> Outcome {
        match self.step(view, report) {
            Ok(()) => Ok(()),
            Err(Stop::Crash) => Err(super::Crash),
            Err(Stop::Assertion) => {
                let text = "cannot infer indentation: unexpected token";
                report.add_at(view.token.start, text);
                Ok(())
            }
        }
    }
}

fn add_wrong(report: &mut Report, line: u32, found: i128, expected: i128) {
    let (expected, actual) = (Int::new(expected), Int::new(found));
    let text = format_args!("wrong indentation: expected {expected} but found {actual}");
    report.add(line, found + 1, text);
}

/// The line of the last character of a token that isn't white space, from 1.
fn real_end_line(src: &Source, token: &Token) -> u32 {
    let mut line = token.end.line + 1;
    if token.kind != Kind::Scalar {
        return line;
    }
    let from = token.start.at().saturating_sub(1);
    for &b in src.bytes[from..token.end.at()].iter().rev() {
        match b {
            b'\n' => line -= 1,
            b' ' | b'\t'..=b'\r' => {}
            _ => break,
        }
    }
    line
}

/// Whether the token comes first on its line, after white space with a tab.
fn is_tab_indented(src: &Source, token: &Token) -> bool {
    let before = &src.bytes[..token.start.at()];
    let blanks = before
        .iter()
        .rev()
        .take_while(|&&b| b == b' ' || b == b'\t')
        .count();
    let (line, blanks) = before.split_at(before.len() - blanks);
    blanks.contains(&b'\t')
        && (matches!(line.last(), None | Some(b'\r' | b'\n')) || line.ends_with(BOM))
}
