//! PyYAML's parser: checks the grammar of the tokens. The linter only wants to
//! know whether there is an error, and config files are built from the events.

use std::collections::HashMap;

use crate::scanner::{Scan, SyntaxError};
use crate::text;
use crate::token::{self, Kind, Kinds, Mark, Style, Token};

type Result<T> = std::result::Result<T, Box<SyntaxError>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    StreamStart,
    StreamEnd,
    DocumentStart,
    DocumentEnd,
    Alias,
    Scalar,
    SequenceStart,
    SequenceEnd,
    MappingStart,
    MappingEnd,
}

#[derive(Clone, Copy, Debug)]
pub struct Event<'a> {
    pub kind: EventKind,
    pub start: Mark,
    pub anchor: Option<&'a Token>,
    pub tag: Option<&'a Token>,
    /// The scalar or alias. `None` for a scalar that isn't in the text.
    pub token: Option<&'a Token>,
}

impl Event<'_> {
    fn new(kind: EventKind, start: Mark) -> Self {
        Event {
            kind,
            start,
            anchor: None,
            tag: None,
            token: None,
        }
    }
}

/// What to parse next.
#[derive(Clone, Copy, Debug)]
enum State {
    StreamStart,
    ImplicitDocumentStart,
    DocumentStart,
    DocumentContent,
    DocumentEnd,
    BlockNode,
    BlockSequenceFirstEntry,
    BlockSequenceEntry,
    IndentlessSequenceEntry,
    BlockMappingFirstKey,
    BlockMappingKey,
    BlockMappingValue,
    FlowSequenceFirstEntry,
    FlowSequenceEntry,
    FlowSequencePairKey,
    FlowSequencePairValue,
    FlowSequencePairEnd,
    FlowMappingFirstKey,
    FlowMappingKey,
    FlowMappingValue,
    FlowMappingEmptyValue,
    End,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Context {
    Flow,
    Block,
    /// A block node that may be a sequence without extra indentation.
    BlockOrIndentless,
}

pub struct Parser<'a> {
    scan: &'a Scan<'a>,
    /// The number of the next token.
    next: usize,
    state: State,
    /// What to parse after each open collection.
    states: Vec<State>,
    /// From `%TAG` directives. The two that always exist aren't in here.
    tag_handles: HashMap<&'a [u8], &'a [u8]>,
    /// The line of the latest `...` (F11).
    ended_on: Option<u32>,
    /// The latest event. It is changed in place, because copying it takes longer than
    /// the rest of the work, and the syntax check doesn't even look at it.
    event: Event<'a>,
}

impl<'a> Parser<'a> {
    pub fn new(scan: &'a Scan<'a>) -> Self {
        Parser {
            scan,
            next: 0,
            state: State::StreamStart,
            states: Vec::new(),
            tag_handles: HashMap::new(),
            ended_on: None,
            event: Event::new(EventKind::StreamStart, Mark::START),
        }
    }

    /// Parses everything.
    pub fn check(mut self) -> Result<()> {
        while !matches!(self.state, State::End) {
            self.advance()?;
        }
        Ok(())
    }

    /// The full text of a tag, still with its `%` escapes. Only for a tag of
    /// the latest event.
    pub fn full_tag(&self, tag: &Token) -> Vec<u8> {
        let src = self.src();
        let prefix = tag.tag_handle(src).and_then(|h| self.tag_prefix(h));
        [prefix.unwrap_or(&[]), tag.tag_suffix(src)].concat()
    }

    fn tag_prefix(&self, handle: &[u8]) -> Option<&'a [u8]> {
        self.tag_handles.get(handle).copied().or(match handle {
            b"!" => Some(b"!"),
            b"!!" => Some(b"tag:yaml.org,2002:"),
            _ => None,
        })
    }

    fn src(&self) -> &'a [u8] {
        self.scan.src.bytes
    }

    fn peek(&self) -> Result<&'a Token> {
        self.scan.token(self.next)
    }

    fn peek_kind(&self) -> Result<Kind> {
        Ok(self.peek()?.kind)
    }

    fn take(&mut self) -> Result<&'a Token> {
        let token = self.peek()?;
        self.next += 1;
        Ok(token)
    }

    fn take_if(&mut self, kind: Kind) -> Result<Option<&'a Token>> {
        let token = self.peek()?;
        if token.kind != kind {
            return Ok(None);
        }
        self.next += 1;
        Ok(Some(token))
    }

    /// The next event, or `None` after the end of the stream.
    pub fn next_event(&mut self) -> Result<Option<Event<'a>>> {
        if matches!(self.state, State::End) {
            return Ok(None);
        }
        self.advance()?;
        Ok(Some(self.event))
    }

    fn emit(&mut self, kind: EventKind, start: Mark) -> Result<()> {
        self.event = Event::new(kind, start);
        Ok(())
    }

    fn advance(&mut self) -> Result<()> {
        match self.state {
            State::StreamStart => {
                self.state = State::ImplicitDocumentStart;
                let start = self.take()?.start;
                self.emit(EventKind::StreamStart, start)
            }
            State::ImplicitDocumentStart => self.first_document_start(),
            State::DocumentStart => self.document_start(),
            State::DocumentContent => {
                let first = self.peek()?;
                let is_empty = matches!(
                    first.kind,
                    Kind::Directive | Kind::DocumentStart | Kind::DocumentEnd | Kind::StreamEnd
                );
                if is_empty {
                    self.state = State::DocumentEnd;
                    self.emit(EventKind::Scalar, first.start)
                } else {
                    self.node(Context::Block, State::DocumentEnd)
                }
            }
            State::DocumentEnd => self.document_end(),
            State::BlockNode => self.node(Context::Block, State::DocumentEnd),
            State::BlockSequenceFirstEntry => {
                self.take()?;
                self.block_sequence_entry()
            }
            State::BlockSequenceEntry => self.block_sequence_entry(),
            State::IndentlessSequenceEntry => self.indentless_sequence_entry(),
            State::BlockMappingFirstKey => {
                self.take()?;
                self.block_mapping_key()
            }
            State::BlockMappingKey => self.block_mapping_key(),
            State::BlockMappingValue => self.value(
                State::BlockMappingKey,
                Context::BlockOrIndentless,
                const { Kinds::of(&[Kind::Key, Kind::Value, Kind::BlockEnd]) },
            ),
            State::FlowSequenceFirstEntry => {
                self.take()?;
                self.flow_sequence_entry(true)
            }
            State::FlowSequenceEntry => self.flow_sequence_entry(false),
            State::FlowSequencePairKey => {
                let key = self.take()?;
                self.node_unless(
                    key.end,
                    State::FlowSequencePairValue,
                    Context::Flow,
                    const { Kinds::of(&[Kind::Value, Kind::FlowEntry, Kind::FlowSequenceEnd]) },
                )
            }
            State::FlowSequencePairValue => self.value(
                State::FlowSequencePairEnd,
                Context::Flow,
                const { Kinds::of(&[Kind::FlowEntry, Kind::FlowSequenceEnd]) },
            ),
            State::FlowSequencePairEnd => {
                self.state = State::FlowSequenceEntry;
                let start = self.peek()?.start;
                self.emit(EventKind::MappingEnd, start)
            }
            State::FlowMappingFirstKey => {
                self.take()?;
                self.flow_mapping_key(true)
            }
            State::FlowMappingKey => self.flow_mapping_key(false),
            State::FlowMappingValue => self.value(
                State::FlowMappingKey,
                Context::Flow,
                const { Kinds::of(&[Kind::FlowEntry, Kind::FlowMappingEnd]) },
            ),
            State::FlowMappingEmptyValue => {
                self.state = State::FlowMappingKey;
                let start = self.peek()?.start;
                self.emit(EventKind::Scalar, start)
            }
            State::End => Ok(()),
        }
    }

    // Documents

    fn first_document_start(&mut self) -> Result<()> {
        match self.peek_kind()? {
            Kind::Directive | Kind::DocumentStart | Kind::StreamEnd => self.document_start(),
            Kind::DocumentEnd if !self.scan.src.compat => self.document_start(),
            _ => self.implicit_document(),
        }
    }

    fn implicit_document(&mut self) -> Result<()> {
        // Not clear(): that takes time for all the space that was ever used.
        self.tag_handles = HashMap::new();
        self.state = State::BlockNode;
        let start = self.peek()?.start;
        self.emit(EventKind::DocumentStart, start)
    }

    fn document_start(&mut self) -> Result<()> {
        while let Some(end) = self.take_if(Kind::DocumentEnd)? {
            self.ended_on = Some(end.end.line);
        }
        let first = self.peek()?;
        match first.kind {
            Kind::StreamEnd => {
                self.next += 1;
                self.state = State::End;
                return self.emit(EventKind::StreamEnd, first.start);
            }
            Kind::Directive | Kind::DocumentStart => {}
            // F11
            _ if !self.scan.src.compat
                && self.ended_on.is_some_and(|line| line != first.start.line) =>
            {
                return self.implicit_document();
            }
            _ => {}
        }
        self.process_directives()?;
        let start = self.peek()?;
        if start.kind != Kind::DocumentStart {
            return Err(unexpected("expected '<document start>', but found", start));
        }
        self.next += 1;
        self.state = State::DocumentContent;
        self.emit(EventKind::DocumentStart, first.start)
    }

    fn document_end(&mut self) -> Result<()> {
        let start = self.peek()?.start;
        let end = self.take_if(Kind::DocumentEnd)?;
        self.ended_on = end.map(|token| token.end.line);
        self.state = State::DocumentStart;
        self.emit(EventKind::DocumentEnd, start)
    }

    fn process_directives(&mut self) -> Result<()> {
        let mut has_version = false;
        self.tag_handles = HashMap::new();
        while let Some(directive) = self.take_if(Kind::Directive)? {
            let error = |problem: &'static str| Err(SyntaxError::new(directive.start, problem));
            match directive.style {
                Style::YamlDirective => {
                    if has_version {
                        return error("found duplicate YAML directive");
                    }
                    if token::yaml_version(directive, self.src()).0 != b"1" {
                        return error("found incompatible YAML document (version 1.* is required)");
                    }
                    has_version = true;
                }
                Style::TagDirective => {
                    let (handle, prefix) = token::tag_definition(directive, self.src());
                    if self.tag_handles.insert(handle, prefix).is_some() {
                        return Err(about(directive.start, "duplicate tag handle ", handle));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    // Nodes

    /// An empty scalar if one of `stops` comes next, or else a node.
    fn node_unless(
        &mut self,
        mark: Mark,
        then: State,
        context: Context,
        stops: Kinds,
    ) -> Result<()> {
        if stops.contains(self.peek_kind()?) {
            self.state = then;
            self.emit(EventKind::Scalar, mark)
        } else {
            self.node(context, then)
        }
    }

    /// The value in a mapping, which may be missing together with its `:`.
    fn value(&mut self, then: State, context: Context, stops: Kinds) -> Result<()> {
        match self.take_if(Kind::Value)? {
            Some(value) => self.node_unless(value.end, then, context, stops),
            None => {
                self.state = then;
                let start = self.peek()?.start;
                self.emit(EventKind::Scalar, start)
            }
        }
    }

    /// A node, and what to parse after it.
    fn node(&mut self, context: Context, then: State) -> Result<()> {
        let first = self.peek()?;
        self.event = Event::new(EventKind::Scalar, first.start);
        if first.kind == Kind::Alias {
            self.next += 1;
            self.event.kind = EventKind::Alias;
            self.event.token = Some(first);
            self.state = then;
            return Ok(());
        }
        let has_properties = matches!(first.kind, Kind::Anchor | Kind::Tag);
        if has_properties {
            self.properties()?;
        }

        let token = self.peek()?;
        let in_block = context != Context::Flow;
        let (kind, state) = match token.kind {
            Kind::Scalar => {
                self.next += 1;
                self.event.token = Some(token);
                self.state = then;
                return Ok(());
            }
            Kind::BlockEntry if context == Context::BlockOrIndentless => {
                (EventKind::SequenceStart, State::IndentlessSequenceEntry)
            }
            Kind::FlowSequenceStart => (EventKind::SequenceStart, State::FlowSequenceFirstEntry),
            Kind::FlowMappingStart => (EventKind::MappingStart, State::FlowMappingFirstKey),
            Kind::BlockSequenceStart if in_block => {
                (EventKind::SequenceStart, State::BlockSequenceFirstEntry)
            }
            Kind::BlockMappingStart if in_block => {
                (EventKind::MappingStart, State::BlockMappingFirstKey)
            }
            _ if has_properties => {
                self.state = then;
                return Ok(());
            }
            _ => return Err(unexpected("expected the node content, but found", token)),
        };
        self.event.kind = kind;
        self.state = state;
        self.states.push(then);
        Ok(())
    }

    /// An anchor and a tag, in any order.
    fn properties(&mut self) -> Result<()> {
        let mut anchor = self.take_if(Kind::Anchor)?;
        let tag = self.take_if(Kind::Tag)?;
        if anchor.is_none() {
            anchor = self.take_if(Kind::Anchor)?;
        }
        if let Some(tag) = tag
            && let Some(handle) = tag.tag_handle(self.src())
            && self.tag_prefix(handle).is_none()
        {
            return Err(about(tag.start, "found undefined tag handle ", handle));
        }
        self.event.anchor = anchor;
        self.event.tag = tag;
        Ok(())
    }

    fn end(&mut self, kind: EventKind, token: &Token) -> Result<()> {
        self.state = self.states.pop().unwrap_or(State::End);
        self.emit(kind, token.start)
    }

    // Block collections

    fn block_sequence_entry(&mut self) -> Result<()> {
        let token = self.take()?;
        match token.kind {
            Kind::BlockEntry => self.node_unless(
                token.end,
                State::BlockSequenceEntry,
                Context::Block,
                const { Kinds::of(&[Kind::BlockEntry, Kind::BlockEnd]) },
            ),
            Kind::BlockEnd => self.end(EventKind::SequenceEnd, token),
            _ => Err(unexpected("expected <block end>, but found", token)),
        }
    }

    fn indentless_sequence_entry(&mut self) -> Result<()> {
        match self.take_if(Kind::BlockEntry)? {
            Some(entry) => self.node_unless(
                entry.end,
                State::IndentlessSequenceEntry,
                Context::Block,
                const { Kinds::of(&[Kind::BlockEntry, Kind::Key, Kind::Value, Kind::BlockEnd]) },
            ),
            None => {
                let token = self.peek()?;
                self.end(EventKind::SequenceEnd, token)
            }
        }
    }

    fn block_mapping_key(&mut self) -> Result<()> {
        let token = self.take()?;
        match token.kind {
            Kind::Key => self.node_unless(
                token.end,
                State::BlockMappingValue,
                Context::BlockOrIndentless,
                const { Kinds::of(&[Kind::Key, Kind::Value, Kind::BlockEnd]) },
            ),
            Kind::BlockEnd => self.end(EventKind::MappingEnd, token),
            _ => Err(unexpected("expected <block end>, but found", token)),
        }
    }

    // Flow collections

    fn flow_sequence_entry(&mut self, first: bool) -> Result<()> {
        let mut token = self.peek()?;
        if token.kind != Kind::FlowSequenceEnd {
            if !first {
                if token.kind != Kind::FlowEntry {
                    return Err(unexpected("expected ',' or ']', but got", token));
                }
                self.next += 1;
                token = self.peek()?;
            }
            if token.kind == Kind::Key {
                self.state = State::FlowSequencePairKey;
                return self.emit(EventKind::MappingStart, token.start);
            }
            if token.kind != Kind::FlowSequenceEnd {
                return self.node(Context::Flow, State::FlowSequenceEntry);
            }
        }
        self.next += 1;
        self.end(EventKind::SequenceEnd, token)
    }

    fn flow_mapping_key(&mut self, first: bool) -> Result<()> {
        let mut token = self.peek()?;
        if token.kind != Kind::FlowMappingEnd {
            if !first {
                if token.kind != Kind::FlowEntry {
                    return Err(unexpected("expected ',' or '}', but got", token));
                }
                self.next += 1;
                token = self.peek()?;
            }
            if token.kind == Kind::Key {
                self.next += 1;
                return self.node_unless(
                    token.end,
                    State::FlowMappingValue,
                    Context::Flow,
                    const { Kinds::of(&[Kind::Value, Kind::FlowEntry, Kind::FlowMappingEnd]) },
                );
            }
            if token.kind != Kind::FlowMappingEnd {
                return self.node(Context::Flow, State::FlowMappingEmptyValue);
            }
        }
        self.next += 1;
        self.end(EventKind::MappingEnd, token)
    }
}

/// An error that ends with the name of a token.
fn unexpected(problem: &str, token: &Token) -> Box<SyntaxError> {
    SyntaxError::new(token.start, format!("{problem} '{}'", token.kind.name()))
}

fn about(mark: Mark, problem: &'static str, text: &[u8]) -> Box<SyntaxError> {
    let mut error = SyntaxError::new(mark, problem);
    error.problem.extend(text::repr(text));
    error
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::{Source, scan};

    /// The syntax error as `line:column problem`, counted from 1.
    fn check(text: &str, compat: bool) -> Option<String> {
        let bytes = [text.as_bytes(), b"\0"].concat();
        let scan = scan(Source::new(&bytes, compat));
        let result = Parser::new(&scan).check();
        result.err().map(|e| {
            let problem = String::from_utf8_lossy(&e.problem);
            format!("{}:{} {problem}", e.line + 1, e.col + 1)
        })
    }

    #[test]
    fn accepted_only_in_fixed_mode() {
        for text in [
            "key:\tv", // F1
            "a: b\t# note",
            "a: |\t\n  x",     // F3
            "[http://x/?a=1]", // F5
            "[::1]",           // F6
            "&a.b x",          // F7
            "[!!str]",         // F8
            "[!a,!b]",
            "!a#b x",                     // F9
            "a\n---\n\u{feff}# x\n--- b", // F10
            "a: 1\n...\nb: 2",            // F11
            "...",
            "{a\n  b: c}", // F12
            "--- |\nfoo",  // F13
            "%A.B\n---",   // F15
        ] {
            if text != "..." && !text.contains('\u{feff}') {
                assert_ne!(check(text, true), None, "compat {text:?}");
            }
            assert_eq!(check(text, false), None, "fixed {text:?}");
        }
        let long_key = format!("{{{}: b}}", "a".repeat(1025));
        assert!(check(&long_key, true).is_some());
        assert_eq!(check(&long_key, false), None);
    }

    #[test]
    fn accepted_in_both_modes() {
        for text in [
            "",
            "a: 1\nb:\n- x\n- y: z\n  w: |\n    text\nc: {d: e, f, ? g : h}",
            "%YAML 1.1\n%TAG !e! tag:x,2000:\n---\n!e!a b\n...\n--- c",
            "{\"a\":1}",
            "[?]",
            "*a : b",
            "!If[x, y] z",
            "? a\n: b",
            "'it''s' : \"\\u00e9\\\n  x\"",
        ] {
            for compat in [true, false] {
                assert_eq!(check(text, compat), None, "{compat} {text:?}");
            }
        }
    }

    #[test]
    fn errors_in_both_modes() {
        for (text, error) in [
            ("a: b: c", "1:5 mapping values are not allowed here"),
            ("- a\n b: c", "2:3 mapping values are not allowed here"),
            (
                "a: 1\n\tb: 2",
                "2:1 found character '\\t' that cannot start any token",
            ),
            ("a: 'b", "1:6 found unexpected end of stream"),
            ("[a", "1:3 expected ',' or ']', but got '<stream end>'"),
            ("a: ]", "1:4 expected the node content, but found ']'"),
            (
                "a: @b",
                "1:4 found character '@' that cannot start any token",
            ),
            ("\"\\q\"", "1:3 found unknown escape character 'q'"),
            ("!x!y z", "1:1 found undefined tag handle '!x!'"),
            ("a: 1\nb", "2:2 could not find expected ':'"),
        ] {
            assert_eq!(check(text, true).as_deref(), Some(error), "{text:?}");
        }
        for text in ["a: 1\n\tb: 2", "-\t- a", "a: b: c", "{a: b", "a:\n\t- b"] {
            assert_ne!(check(text, false), None, "{text:?}");
        }
    }

    #[test]
    fn tag_handles_are_dropped() {
        let tags: String = (0..1000).map(|i| format!("%TAG !a{i}! t:x\n")).collect();
        let bytes = [tags.as_bytes(), b"---\n---\n\0"].concat();
        let scan = scan(Source::new(&bytes, true));
        let mut parser = Parser::new(&scan);
        while let Ok(Some(_)) = parser.next_event() {}
        assert!(parser.tag_handles.capacity() < 100);
    }

    #[test]
    fn deep_nesting() {
        for text in ["[", "{a: ", "- ", "? "] {
            check(&text.repeat(20_000), true);
            check(&text.repeat(20_000), false);
        }
    }
}
