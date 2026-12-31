//! PyYAML's parser: checks the grammar of the tokens. The linter only wants to
//! know whether there is an error, and config files are built from the events.

use std::collections::HashMap;

use crate::scanner::{Scanner, SyntaxError};
use crate::text;
use crate::token::{self, Kind, Mark, Style, Token};

type Result<T> = std::result::Result<T, SyntaxError>;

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
pub struct Event {
    pub kind: EventKind,
    pub start: Mark,
    pub anchor: Option<Token>,
    pub tag: Option<Token>,
    /// The scalar or alias. `None` for a scalar that isn't in the text.
    pub token: Option<Token>,
}

impl Event {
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
    scanner: Scanner<'a>,
    /// The number of the next token.
    next: usize,
    state: State,
    states: Vec<State>,
    tag_handles: HashMap<&'a [u8], &'a [u8]>,
    /// The line of the latest `...` (F11).
    ended_on: Option<u32>,
}

impl<'a> Parser<'a> {
    pub fn new(scanner: Scanner<'a>) -> Self {
        Parser {
            scanner,
            next: 0,
            state: State::StreamStart,
            states: Vec::new(),
            tag_handles: HashMap::new(),
            ended_on: None,
        }
    }

    /// Parses everything. The scanner keeps the tokens.
    pub fn check(mut self) -> (Scanner<'a>, Option<SyntaxError>) {
        loop {
            match self.next_event() {
                Ok(Some(_)) => {}
                Ok(None) => return (self.scanner, None),
                Err(e) => return (self.scanner, Some(e)),
            }
        }
    }

    /// The full text of a tag, still with its `%` escapes. Only for a tag of
    /// the latest event.
    pub fn full_tag(&self, tag: &Token) -> Vec<u8> {
        let src = self.src();
        let prefix = tag.tag_handle(src).and_then(|h| self.tag_handles.get(h));
        [prefix.copied().unwrap_or(&[]), tag.tag_suffix(src)].concat()
    }

    fn src(&self) -> &'a [u8] {
        self.scanner.src.bytes
    }

    fn peek(&mut self) -> Result<Token> {
        let token = self.scanner.token(self.next)?;
        let end = Mark::default();
        Ok(token.unwrap_or(Token::new(Kind::StreamEnd, end, end)))
    }

    fn peek_kind(&mut self) -> Result<Kind> {
        Ok(self.peek()?.kind)
    }

    fn take(&mut self) -> Result<Token> {
        let token = self.peek()?;
        self.next += 1;
        Ok(token)
    }

    fn take_if(&mut self, kind: Kind) -> Result<Option<Token>> {
        let token = self.peek()?;
        if token.kind != kind {
            return Ok(None);
        }
        self.next += 1;
        Ok(Some(token))
    }

    fn pop_state(&mut self) {
        self.state = self.states.pop().unwrap_or(State::End);
    }

    /// The next event, or `None` after the end of the stream.
    pub fn next_event(&mut self) -> Result<Option<Event>> {
        let event = match self.state {
            State::StreamStart => {
                self.state = State::ImplicitDocumentStart;
                Event::new(EventKind::StreamStart, self.take()?.start)
            }
            State::ImplicitDocumentStart => self.first_document_start()?,
            State::DocumentStart => self.document_start()?,
            State::DocumentContent => match self.peek()? {
                Token {
                    kind:
                        Kind::Directive | Kind::DocumentStart | Kind::DocumentEnd | Kind::StreamEnd,
                    start,
                    ..
                } => {
                    self.pop_state();
                    Event::new(EventKind::Scalar, start)
                }
                _ => self.node(Context::Block)?,
            },
            State::DocumentEnd => self.document_end()?,
            State::BlockNode => self.node(Context::Block)?,
            State::BlockSequenceFirstEntry => {
                self.take()?;
                self.block_sequence_entry()?
            }
            State::BlockSequenceEntry => self.block_sequence_entry()?,
            State::IndentlessSequenceEntry => self.indentless_sequence_entry()?,
            State::BlockMappingFirstKey => {
                self.take()?;
                self.block_mapping_key()?
            }
            State::BlockMappingKey => self.block_mapping_key()?,
            State::BlockMappingValue => self.value(
                State::BlockMappingKey,
                Context::BlockOrIndentless,
                &[Kind::Key, Kind::Value, Kind::BlockEnd],
            )?,
            State::FlowSequenceFirstEntry => {
                self.take()?;
                self.flow_sequence_entry(true)?
            }
            State::FlowSequenceEntry => self.flow_sequence_entry(false)?,
            State::FlowSequencePairKey => {
                let key = self.take()?;
                self.node_unless(
                    key.end,
                    State::FlowSequencePairValue,
                    Context::Flow,
                    &[Kind::Value, Kind::FlowEntry, Kind::FlowSequenceEnd],
                )?
            }
            State::FlowSequencePairValue => self.value(
                State::FlowSequencePairEnd,
                Context::Flow,
                &[Kind::FlowEntry, Kind::FlowSequenceEnd],
            )?,
            State::FlowSequencePairEnd => {
                self.state = State::FlowSequenceEntry;
                Event::new(EventKind::MappingEnd, self.peek()?.start)
            }
            State::FlowMappingFirstKey => {
                self.take()?;
                self.flow_mapping_key(true)?
            }
            State::FlowMappingKey => self.flow_mapping_key(false)?,
            State::FlowMappingValue => self.value(
                State::FlowMappingKey,
                Context::Flow,
                &[Kind::FlowEntry, Kind::FlowMappingEnd],
            )?,
            State::FlowMappingEmptyValue => {
                self.state = State::FlowMappingKey;
                Event::new(EventKind::Scalar, self.peek()?.start)
            }
            State::End => return Ok(None),
        };
        Ok(Some(event))
    }

    // Documents

    fn first_document_start(&mut self) -> Result<Event> {
        match self.peek_kind()? {
            Kind::Directive | Kind::DocumentStart | Kind::StreamEnd => self.document_start(),
            Kind::DocumentEnd if !self.scanner.src.compat => self.document_start(),
            _ => self.implicit_document(),
        }
    }

    fn implicit_document(&mut self) -> Result<Event> {
        // Not clear(): that takes time for all the space that was ever used.
        self.tag_handles = HashMap::new();
        self.add_default_tags();
        self.states.push(State::DocumentEnd);
        self.state = State::BlockNode;
        Ok(Event::new(EventKind::DocumentStart, self.peek()?.start))
    }

    fn document_start(&mut self) -> Result<Event> {
        while let Some(end) = self.take_if(Kind::DocumentEnd)? {
            self.ended_on = Some(end.end.line);
        }
        let first = self.peek()?;
        match first.kind {
            Kind::StreamEnd => {
                self.next += 1;
                self.state = State::End;
                return Ok(Event::new(EventKind::StreamEnd, first.start));
            }
            Kind::Directive | Kind::DocumentStart => {}
            // F11
            _ if !self.scanner.src.compat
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
        self.states.push(State::DocumentEnd);
        self.state = State::DocumentContent;
        Ok(Event::new(EventKind::DocumentStart, first.start))
    }

    fn document_end(&mut self) -> Result<Event> {
        let start = self.peek()?.start;
        let end = self.take_if(Kind::DocumentEnd)?;
        self.ended_on = end.map(|token| token.end.line);
        self.state = State::DocumentStart;
        Ok(Event::new(EventKind::DocumentEnd, start))
    }

    fn add_default_tags(&mut self) {
        for (handle, prefix) in [("!", "!"), ("!!", "tag:yaml.org,2002:")] {
            self.tag_handles
                .entry(handle.as_bytes())
                .or_insert(prefix.as_bytes());
        }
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
                    if token::yaml_version(&directive, self.src()).0 != b"1" {
                        return error("found incompatible YAML document (version 1.* is required)");
                    }
                    has_version = true;
                }
                Style::TagDirective => {
                    let (handle, prefix) = token::tag_definition(&directive, self.src());
                    if self.tag_handles.insert(handle, prefix).is_some() {
                        return Err(about(directive.start, "duplicate tag handle ", handle));
                    }
                }
                _ => {}
            }
        }
        self.add_default_tags();
        Ok(())
    }

    // Nodes

    /// An empty scalar if one of `stops` comes next, or else a node.
    fn node_unless(
        &mut self,
        mark: Mark,
        then: State,
        context: Context,
        stops: &[Kind],
    ) -> Result<Event> {
        if stops.contains(&self.peek_kind()?) {
            self.state = then;
            Ok(Event::new(EventKind::Scalar, mark))
        } else {
            self.states.push(then);
            self.node(context)
        }
    }

    /// The value in a mapping, which may be missing together with its `:`.
    fn value(&mut self, then: State, context: Context, stops: &[Kind]) -> Result<Event> {
        match self.take_if(Kind::Value)? {
            Some(value) => self.node_unless(value.end, then, context, stops),
            None => {
                self.state = then;
                Ok(Event::new(EventKind::Scalar, self.peek()?.start))
            }
        }
    }

    fn node(&mut self, context: Context) -> Result<Event> {
        let first = self.peek()?;
        if first.kind == Kind::Alias {
            self.next += 1;
            self.pop_state();
            let mut event = Event::new(EventKind::Alias, first.start);
            event.token = Some(first);
            return Ok(event);
        }
        let mut anchor = self.take_if(Kind::Anchor)?;
        let tag = self.take_if(Kind::Tag)?;
        if anchor.is_none() && tag.is_some() {
            anchor = self.take_if(Kind::Anchor)?;
        }
        if let Some(tag) = tag
            && let Some(handle) = tag.tag_handle(self.src())
            && !self.tag_handles.contains_key(handle)
        {
            return Err(about(tag.start, "found undefined tag handle ", handle));
        }

        let token = self.peek()?;
        let in_block = context != Context::Flow;
        let mut event = Event {
            kind: EventKind::Scalar,
            start: first.start,
            anchor,
            tag,
            token: None,
        };
        (event.kind, self.state) = match token.kind {
            Kind::BlockEntry if context == Context::BlockOrIndentless => {
                (EventKind::SequenceStart, State::IndentlessSequenceEntry)
            }
            Kind::Scalar => {
                self.next += 1;
                event.token = Some(token);
                self.pop_state();
                return Ok(event);
            }
            Kind::FlowSequenceStart => (EventKind::SequenceStart, State::FlowSequenceFirstEntry),
            Kind::FlowMappingStart => (EventKind::MappingStart, State::FlowMappingFirstKey),
            Kind::BlockSequenceStart if in_block => {
                (EventKind::SequenceStart, State::BlockSequenceFirstEntry)
            }
            Kind::BlockMappingStart if in_block => {
                (EventKind::MappingStart, State::BlockMappingFirstKey)
            }
            _ if anchor.is_some() || tag.is_some() => {
                self.pop_state();
                return Ok(event);
            }
            _ => return Err(unexpected("expected the node content, but found", token)),
        };
        Ok(event)
    }

    fn end(&mut self, kind: EventKind, token: Token) -> Event {
        self.pop_state();
        Event::new(kind, token.start)
    }

    // Block collections

    fn block_sequence_entry(&mut self) -> Result<Event> {
        let token = self.take()?;
        match token.kind {
            Kind::BlockEntry => self.node_unless(
                token.end,
                State::BlockSequenceEntry,
                Context::Block,
                &[Kind::BlockEntry, Kind::BlockEnd],
            ),
            Kind::BlockEnd => Ok(self.end(EventKind::SequenceEnd, token)),
            _ => Err(unexpected("expected <block end>, but found", token)),
        }
    }

    fn indentless_sequence_entry(&mut self) -> Result<Event> {
        match self.take_if(Kind::BlockEntry)? {
            Some(entry) => self.node_unless(
                entry.end,
                State::IndentlessSequenceEntry,
                Context::Block,
                &[Kind::BlockEntry, Kind::Key, Kind::Value, Kind::BlockEnd],
            ),
            None => {
                let token = self.peek()?;
                Ok(self.end(EventKind::SequenceEnd, token))
            }
        }
    }

    fn block_mapping_key(&mut self) -> Result<Event> {
        let token = self.take()?;
        match token.kind {
            Kind::Key => self.node_unless(
                token.end,
                State::BlockMappingValue,
                Context::BlockOrIndentless,
                &[Kind::Key, Kind::Value, Kind::BlockEnd],
            ),
            Kind::BlockEnd => Ok(self.end(EventKind::MappingEnd, token)),
            _ => Err(unexpected("expected <block end>, but found", token)),
        }
    }

    // Flow collections

    fn flow_sequence_entry(&mut self, first: bool) -> Result<Event> {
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
                return Ok(Event::new(EventKind::MappingStart, token.start));
            }
            if token.kind != Kind::FlowSequenceEnd {
                self.states.push(State::FlowSequenceEntry);
                return self.node(Context::Flow);
            }
        }
        self.next += 1;
        Ok(self.end(EventKind::SequenceEnd, token))
    }

    fn flow_mapping_key(&mut self, first: bool) -> Result<Event> {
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
                    &[Kind::Value, Kind::FlowEntry, Kind::FlowMappingEnd],
                );
            }
            if token.kind != Kind::FlowMappingEnd {
                self.states.push(State::FlowMappingEmptyValue);
                return self.node(Context::Flow);
            }
        }
        self.next += 1;
        Ok(self.end(EventKind::MappingEnd, token))
    }
}

/// An error that ends with the name of a token.
fn unexpected(problem: &str, token: Token) -> SyntaxError {
    SyntaxError::new(token.start, format!("{problem} '{}'", token.kind.name()))
}

fn about(mark: Mark, problem: &'static str, text: &[u8]) -> SyntaxError {
    let mut error = SyntaxError::new(mark, problem);
    error.problem.extend(text::repr(text));
    error
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::Source;

    /// The syntax error as `line:column problem`, counted from 1.
    fn check(text: &str, compat: bool) -> Option<String> {
        let bytes = [text.as_bytes(), b"\0"].concat();
        let scanner = Scanner::new(Source::new(&bytes, compat));
        let (_, error) = Parser::new(scanner).check();
        error.map(|e| {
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
        let mut parser = Parser::new(Scanner::new(Source::new(&bytes, true)));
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
