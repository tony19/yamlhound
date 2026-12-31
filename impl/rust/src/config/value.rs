//! Reads a config file into values, as `yaml.safe_load` does.
//!
//! Python's objects can be shared: with an anchor and an alias, two rules can
//! have the same options, and what is changed for one is changed for both. So
//! values live in one list, and refer to each other by number.

use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use super::number;
use crate::parser::{Event, EventKind, Parser};
use crate::pathspec::PathSpec;
use crate::resolver::{self, Implicit};
use crate::scalar;
use crate::scanner::{ErrorKind, Scan, Source, SyntaxError, scan};
use crate::text;
use crate::token::Mark;

/// More collections than this inside each other are an error (D24).
const MAX_NESTED: usize = 491;
/// How many mappings can be merged into each other in a chain.
const MAX_MERGE_DEPTH: usize = 490;
const MAX_BASE60_PLACES: usize = 1000;

pub type Id = usize;

#[derive(Clone, Debug)]
pub enum Data {
    Null,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(Vec<u8>),
    List(Vec<Id>),
    Dict(Dict),
    Set,
    /// Something that no option takes, such as a date.
    Other,
    /// Put in by the config, not by the YAML.
    Spec(Rc<PathSpec>),
}

/// In insertion order. Keys that aren't strings are `None`, because having one is
/// an error or makes no difference.
#[derive(Clone, Debug, Default)]
pub struct Dict {
    pub entries: Vec<(Option<Vec<u8>>, Id)>,
    index: HashMap<Vec<u8>, usize>,
}

impl Dict {
    pub fn get(&self, key: &[u8]) -> Option<Id> {
        self.index.get(key).map(|&i| self.entries[i].1)
    }

    pub fn set(&mut self, key: Option<Vec<u8>>, value: Id) {
        if let Some(key) = &key {
            if let Some(&i) = self.index.get(key) {
                self.entries[i].1 = value;
                return;
            }
            self.index.insert(key.clone(), self.entries.len());
        }
        self.entries.push((key, value));
    }
}

#[derive(Debug, Default)]
pub struct Values {
    all: Vec<Data>,
}

impl Values {
    pub fn add(&mut self, data: Data) -> Id {
        self.all.push(data);
        self.all.len() - 1
    }

    pub fn get(&self, id: Id) -> &Data {
        &self.all[id]
    }

    pub fn dict(&self, id: Id) -> Option<&Dict> {
        match &self.all[id] {
            Data::Dict(dict) => Some(dict),
            _ => None,
        }
    }

    pub fn dict_mut(&mut self, id: Id) -> Option<&mut Dict> {
        match &mut self.all[id] {
            Data::Dict(dict) => Some(dict),
            _ => None,
        }
    }

    pub fn str(&self, id: Id) -> Option<&[u8]> {
        match &self.all[id] {
            Data::Str(text) => Some(text),
            _ => None,
        }
    }

    /// The strings of a list. `None` if it isn't a list of only strings.
    pub fn strings(&self, id: Id) -> Option<Vec<&[u8]>> {
        match &self.all[id] {
            Data::List(items) => items.iter().map(|&item| self.str(item)).collect(),
            _ => None,
        }
    }
}

/// Why a config can't be read, as the end of a message.
pub enum LoadError {
    Syntax(Box<SyntaxError>),
    /// A character that YAML forbids.
    Forbidden(u32),
    NestedTooDeeply,
    MergedTooDeeply,
    InvalidValue,
}

type Result<T> = std::result::Result<T, LoadError>;

impl From<Box<SyntaxError>> for LoadError {
    fn from(error: Box<SyntaxError>) -> Self {
        match error.kind {
            ErrorKind::HugeNumber => LoadError::InvalidValue,
            _ => LoadError::Syntax(error),
        }
    }
}

fn error<T>(mark: Mark, problem: impl Into<std::borrow::Cow<'static, str>>) -> Result<T> {
    Err(LoadError::Syntax(SyntaxError::new(mark, problem)))
}

fn error_about<T>(mark: Mark, problem: &'static str, text: &[u8]) -> Result<T> {
    let mut error = SyntaxError::new(mark, problem);
    error.problem.extend(text::repr(text));
    Err(LoadError::Syntax(error))
}

/// Reads text that ends with a NUL. An empty text gives `Null`.
pub fn load(bytes: &[u8], values: &mut Values) -> Result<Id> {
    let mut src = Source::new(bytes, true);
    src.config = true;
    if let Some((_, c)) = text::first_forbidden(src.text(), false) {
        return Err(LoadError::Forbidden(c));
    }
    let scan = scan(src);
    check_nesting(&scan)?;
    let mut composer = Composer {
        parser: Parser::new(&scan),
        src,
        nodes: Vec::new(),
        anchors: HashMap::new(),
    };
    let Some(root) = composer.single_document()? else {
        return Ok(values.add(Data::Null));
    };
    let mut constructor = Constructor {
        nodes: composer.nodes,
        values,
        later: VecDeque::new(),
    };
    let root = constructor.object(root)?;
    while let Some((node, id)) = constructor.later.pop_front() {
        constructor.fill(node, id)?;
    }
    Ok(root)
}

/// Syntax errors that come first are left for later.
fn check_nesting(scan: &Scan) -> Result<()> {
    let mut parser = Parser::new(scan);
    let mut depth = 0;
    loop {
        match parser.next_event() {
            Ok(Some(event)) => match event.kind {
                EventKind::SequenceStart | EventKind::MappingStart => {
                    depth += 1;
                    if depth > MAX_NESTED {
                        return Err(LoadError::NestedTooDeeply);
                    }
                }
                EventKind::SequenceEnd | EventKind::MappingEnd => depth -= 1,
                _ => {}
            },
            Ok(None) | Err(_) => return Ok(()),
        }
    }
}

type NodeId = usize;

#[derive(Clone, Debug)]
enum Content {
    Scalar(Vec<u8>),
    Sequence(Vec<NodeId>),
    Mapping(Vec<(NodeId, NodeId)>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Depth {
    Unknown,
    /// Being worked out.
    Open,
    Known(usize),
}

#[derive(Debug)]
struct Node {
    tag: Tag,
    content: Content,
    start: Mark,
    is_flattened: bool,
    merge_depth: Depth,
    /// The value made from it.
    value: Option<Id>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tag {
    Implicit(Implicit),
    Binary,
    Omap,
    Pairs,
    Set,
    Seq,
    Map,
    Unknown(Vec<u8>),
}

const TAG_PREFIX: &[u8] = b"tag:yaml.org,2002:";

impl Tag {
    fn from_text(text: Vec<u8>) -> Self {
        let Some(name) = text.strip_prefix(TAG_PREFIX) else {
            return Tag::Unknown(text);
        };
        match name {
            b"null" => Tag::Implicit(Implicit::Null),
            b"bool" => Tag::Implicit(Implicit::Bool),
            b"int" => Tag::Implicit(Implicit::Int),
            b"float" => Tag::Implicit(Implicit::Float),
            b"timestamp" => Tag::Implicit(Implicit::Timestamp),
            b"str" => Tag::Implicit(Implicit::Str),
            b"merge" => Tag::Implicit(Implicit::Merge),
            b"value" => Tag::Implicit(Implicit::Value),
            b"binary" => Tag::Binary,
            b"omap" => Tag::Omap,
            b"pairs" => Tag::Pairs,
            b"set" => Tag::Set,
            b"seq" => Tag::Seq,
            b"map" => Tag::Map,
            _ => Tag::Unknown(text),
        }
    }
}

struct Composer<'a> {
    parser: Parser<'a>,
    src: Source<'a>,
    nodes: Vec<Node>,
    anchors: HashMap<&'a [u8], NodeId>,
}

impl<'a> Composer<'a> {
    fn next(&mut self) -> Result<Event<'a>> {
        let end = Event {
            kind: EventKind::StreamEnd,
            start: Mark::default(),
            anchor: None,
            tag: None,
            token: None,
        };
        Ok(self.parser.next_event()?.unwrap_or(end))
    }

    fn single_document(&mut self) -> Result<Option<NodeId>> {
        self.next()?; // The start of the stream.
        if self.next()?.kind == EventKind::StreamEnd {
            return Ok(None);
        }
        let event = self.next()?;
        let root = self.node(event)?;
        self.next()?; // The end of the document.
        let event = self.next()?;
        if event.kind != EventKind::StreamEnd {
            return error(event.start, "but found another document");
        }
        Ok(Some(root))
    }

    /// The nesting is limited, so this can call itself.
    fn node(&mut self, event: Event<'a>) -> Result<NodeId> {
        let bytes = self.src.bytes;
        if event.kind == EventKind::Alias {
            let name = event.token.map_or(&b""[..], |token| token.name(bytes));
            return match self.anchors.get(name) {
                Some(&node) => Ok(node),
                None => error_about(event.start, "found undefined alias ", name),
            };
        }
        let anchor = event.anchor.map(|token| token.name(bytes));
        if anchor.is_some_and(|name| self.anchors.contains_key(name)) {
            return error(event.start, "second occurrence");
        }

        let tag = event
            .tag
            .map(|tag| scalar::unescape_uri(&self.parser.full_tag(tag)));
        let explicit = tag.filter(|tag| tag != b"!").map(Tag::from_text);
        let (default, content) = match event.kind {
            EventKind::SequenceStart => (Tag::Seq, Content::Sequence(Vec::new())),
            EventKind::MappingStart => (Tag::Map, Content::Mapping(Vec::new())),
            _ => {
                let value = event.token.map_or(Vec::new(), |token| {
                    scalar::value(token, &self.src).into_owned()
                });
                let is_plain = event.token.is_none_or(|token| token.is_plain_scalar());
                let implicit = if is_plain || event.tag.is_some() {
                    resolver::resolve(&value)
                } else {
                    Implicit::Str
                };
                (Tag::Implicit(implicit), Content::Scalar(value))
            }
        };
        let id = self.nodes.len();
        self.nodes.push(Node {
            tag: explicit.unwrap_or(default),
            content,
            start: event.start,
            is_flattened: false,
            merge_depth: Depth::Unknown,
            value: None,
        });
        if let Some(name) = anchor {
            self.anchors.insert(name, id);
        }

        match event.kind {
            EventKind::SequenceStart => {
                let mut items = Vec::new();
                loop {
                    let event = self.next()?;
                    if event.kind == EventKind::SequenceEnd {
                        break;
                    }
                    items.push(self.node(event)?);
                }
                self.nodes[id].content = Content::Sequence(items);
            }
            EventKind::MappingStart => {
                let mut items = Vec::new();
                loop {
                    let event = self.next()?;
                    if event.kind == EventKind::MappingEnd {
                        break;
                    }
                    let key = self.node(event)?;
                    let event = self.next()?;
                    items.push((key, self.node(event)?));
                }
                self.nodes[id].content = Content::Mapping(items);
            }
            _ => {}
        }
        Ok(id)
    }
}

struct Constructor<'v> {
    nodes: Vec<Node>,
    values: &'v mut Values,
    /// Collections that are still empty. PyYAML fills them level by level, so
    /// that decides which error comes first.
    later: VecDeque<(NodeId, Id)>,
}

impl Constructor<'_> {
    fn object(&mut self, id: NodeId) -> Result<Id> {
        if let Some(value) = self.nodes[id].value {
            return Ok(value);
        }
        let start = self.nodes[id].start;
        let (data, is_filled_later) = match &self.nodes[id].tag {
            Tag::Omap | Tag::Pairs | Tag::Seq => (Data::List(Vec::new()), true),
            Tag::Map => (Data::Dict(Dict::default()), true),
            Tag::Set => (Data::Set, true),
            Tag::Unknown(tag) => return self.no_constructor(start, &tag.clone()),
            Tag::Binary => {
                if !number::is_base64(self.scalar(id)?) {
                    return Err(LoadError::InvalidValue);
                }
                (Data::Other, false)
            }
            &Tag::Implicit(tag) => (self.scalar_object(id, tag)?, false),
        };
        let value = self.values.add(data);
        self.nodes[id].value = Some(value);
        if is_filled_later {
            self.later.push_back((id, value));
        }
        Ok(value)
    }

    fn no_constructor<T>(&self, start: Mark, tag: &[u8]) -> Result<T> {
        error_about(start, "could not determine a constructor for the tag ", tag)
    }

    fn scalar_object(&self, id: NodeId, tag: Implicit) -> Result<Data> {
        let start = self.nodes[id].start;
        let unknown: &[u8] = match tag {
            Implicit::Merge => b"merge",
            Implicit::Value => b"value",
            Implicit::Yaml => b"yaml",
            _ => {
                let text = self.scalar(id)?;
                return scalar_data(text, tag, start);
            }
        };
        self.no_constructor(start, &[TAG_PREFIX, unknown].concat())
    }

    /// The text of a scalar, or of the value for the key `=` in a mapping.
    fn scalar(&self, mut id: NodeId) -> Result<&[u8]> {
        for _ in 0..=self.nodes.len() {
            let node = &self.nodes[id];
            let kind = match &node.content {
                Content::Scalar(text) => return Ok(text),
                Content::Sequence(_) => "sequence",
                Content::Mapping(items) => {
                    let is_value =
                        |key: NodeId| self.nodes[key].tag == Tag::Implicit(Implicit::Value);
                    if let Some(item) = items.iter().find(|item| is_value(item.0)) {
                        id = item.1;
                        continue;
                    }
                    "mapping"
                }
            };
            return error(
                node.start,
                format!("expected a scalar node, but found {kind}"),
            );
        }
        // It contains itself.
        Err(LoadError::InvalidValue)
    }

    fn fill(&mut self, id: NodeId, value: Id) -> Result<()> {
        match self.nodes[id].tag {
            Tag::Omap | Tag::Pairs => self.fill_pairs(id, value),
            Tag::Seq => {
                let Content::Sequence(items) = self.nodes[id].content.clone() else {
                    return self.wrong_kind(id, "a sequence node");
                };
                let items = items.into_iter().map(|item| self.object(item));
                let items = items.collect::<Result<_>>()?;
                self.values.all[value] = Data::List(items);
                Ok(())
            }
            _ => self.fill_mapping(id, value),
        }
    }

    fn kind(&self, id: NodeId) -> &'static str {
        match self.nodes[id].content {
            Content::Scalar(_) => "scalar",
            Content::Sequence(_) => "sequence",
            Content::Mapping(_) => "mapping",
        }
    }

    fn wrong_kind<T>(&self, id: NodeId, expected: &str) -> Result<T> {
        let kind = self.kind(id);
        error(
            self.nodes[id].start,
            format!("expected {expected}, but found {kind}"),
        )
    }

    /// `!!omap` and `!!pairs`: a list of mappings with one key each.
    fn fill_pairs(&mut self, id: NodeId, value: Id) -> Result<()> {
        let Content::Sequence(items) = self.nodes[id].content.clone() else {
            return self.wrong_kind(id, "a sequence");
        };
        let mut pairs = Vec::new();
        for item in items {
            let Content::Mapping(entries) = &self.nodes[item].content else {
                return self.wrong_kind(item, "a mapping of length 1");
            };
            let &[(key, item_value)] = entries.as_slice() else {
                let count = entries.len();
                let start = self.nodes[item].start;
                return error(
                    start,
                    format!("expected a single mapping item, but found {count} items"),
                );
            };
            self.object(key)?;
            self.object(item_value)?;
            pairs.push(self.values.add(Data::Other));
        }
        self.values.all[value] = Data::List(pairs);
        Ok(())
    }

    fn fill_mapping(&mut self, id: NodeId, value: Id) -> Result<()> {
        if matches!(self.nodes[id].content, Content::Mapping(_)) {
            self.flatten(id)?;
        }
        let Content::Mapping(items) = self.nodes[id].content.clone() else {
            return self.wrong_kind(id, "a mapping node");
        };
        let mut dict = Dict::default();
        for (key_node, value_node) in items {
            let key = self.object(key_node)?;
            let key = match self.values.get(key) {
                Data::List(_) | Data::Dict(_) | Data::Set => {
                    return error(self.nodes[key_node].start, "found unhashable key");
                }
                Data::Str(text) => Some(text.clone()),
                _ => None,
            };
            dict.set(key, self.object(value_node)?);
        }
        if let Data::Dict(data) = &mut self.values.all[value] {
            *data = dict;
        }
        Ok(())
    }

    /// Replaces the merge keys `<<` of a mapping, and makes `=` an ordinary key.
    /// The merge depth is limited, so this can call itself.
    fn flatten(&mut self, id: NodeId) -> Result<()> {
        if self.merge_depth(id) > MAX_MERGE_DEPTH {
            return Err(LoadError::MergedTooDeeply);
        }
        let Content::Mapping(mut items) = self.nodes[id].content.clone() else {
            return Ok(());
        };
        if std::mem::replace(&mut self.nodes[id].is_flattened, true) {
            return Ok(());
        }
        for &(key, _) in &items {
            if self.nodes[key].tag == Tag::Implicit(Implicit::Value) {
                self.nodes[key].tag = Tag::Implicit(Implicit::Str);
            }
        }
        let is_merge = |node: &Node| node.tag == Tag::Implicit(Implicit::Merge);
        let has_complex_key = items.iter().any(|&(key, _)| {
            let key = &self.nodes[key];
            is_merge(key) && !matches!(key.content, Content::Scalar(_))
        });
        if has_complex_key {
            return Err(LoadError::InvalidValue);
        }
        let merges = self.merge_values(&items);
        if merges.is_empty() {
            return Ok(());
        }
        items.retain(|&(key, _)| !is_merge(&self.nodes[key]));
        self.nodes[id].content = Content::Mapping(items.clone());

        let mut merged = Vec::new();
        let mut seen = HashSet::new();
        for value in merges {
            let sources = match &self.nodes[value].content {
                Content::Mapping(_) => vec![value],
                Content::Sequence(sources) => sources.iter().rev().copied().collect(),
                Content::Scalar(_) => {
                    return self.wrong_kind(value, "a mapping or list of mappings for merging");
                }
            };
            for source in sources {
                if !matches!(self.nodes[source].content, Content::Mapping(_)) {
                    return self.wrong_kind(source, "a mapping for merging");
                }
                self.flatten(source)?;
                if let Content::Mapping(entries) = &self.nodes[source].content {
                    merged.extend(entries.iter().filter(|entry| seen.insert(entry.0)));
                }
            }
        }
        merged.extend(items);
        self.nodes[id].content = Content::Mapping(merged);
        Ok(())
    }

    /// The values of the merge keys. Of keys with the same text, only the last one
    /// counts.
    fn merge_values(&self, items: &[(NodeId, NodeId)]) -> Vec<NodeId> {
        let mut values = Vec::new();
        let mut places: HashMap<&[u8], usize> = HashMap::new();
        for &(key, value) in items {
            let key = &self.nodes[key];
            if key.tag != Tag::Implicit(Implicit::Merge) {
                continue;
            }
            if let Content::Scalar(text) = &key.content {
                if let Some(&place) = places.get(text.as_slice()) {
                    values[place] = value;
                    continue;
                }
                places.insert(text, values.len());
            }
            values.push(value);
        }
        values
    }

    /// 0 without merge keys, or else 1 more than that of the deepest mapping that
    /// is merged, before any merging (D32). `usize::MAX` if a mapping merges
    /// itself. A chain can be long, so this doesn't call itself.
    fn merge_depth(&mut self, id: NodeId) -> usize {
        let mut open = vec![id];
        while let Some(&current) = open.last() {
            match self.nodes[current].merge_depth {
                Depth::Known(_) => {
                    open.pop();
                }
                Depth::Unknown => {
                    self.nodes[current].merge_depth = Depth::Open;
                    let inner = self.merged_mappings(current).unwrap_or_default();
                    let is_new = |id: &NodeId| self.nodes[*id].merge_depth == Depth::Unknown;
                    open.extend(inner.into_iter().filter(is_new));
                }
                Depth::Open => {
                    let depth = self.merged_mappings(current).map_or(0, |inner| {
                        let depths = inner
                            .into_iter()
                            .map(|id| match self.nodes[id].merge_depth {
                                Depth::Known(depth) => depth,
                                // It is still waiting for this one.
                                _ => usize::MAX,
                            });
                        depths.max().unwrap_or(0).saturating_add(1)
                    });
                    self.nodes[current].merge_depth = Depth::Known(depth);
                    open.pop();
                }
            }
        }
        match self.nodes[id].merge_depth {
            Depth::Known(depth) => depth,
            _ => 0,
        }
    }

    /// The mappings that are merged into this one. `None` without a merge key.
    fn merged_mappings(&self, id: NodeId) -> Option<Vec<NodeId>> {
        let Content::Mapping(items) = &self.nodes[id].content else {
            return None;
        };
        let values = self.merge_values(items);
        if values.is_empty() {
            return None;
        }
        let mut found = Vec::new();
        for value in values {
            match &self.nodes[value].content {
                Content::Sequence(items) => found.extend(items),
                _ => found.push(value),
            }
        }
        found.retain(|&id| matches!(self.nodes[id].content, Content::Mapping(_)));
        Some(found)
    }
}

fn scalar_data(text: &[u8], tag: Implicit, start: Mark) -> Result<Data> {
    let without_underscores = || -> Vec<u8> {
        let kept = text.iter().copied().filter(|&b| b != b'_');
        kept.collect()
    };
    let data = match tag {
        Implicit::Null => Some(Data::Null),
        Implicit::Bool => match text.to_ascii_lowercase().as_slice() {
            b"yes" | b"true" | b"on" => Some(Data::Bool(true)),
            b"no" | b"false" | b"off" => Some(Data::Bool(false)),
            _ => None,
        },
        Implicit::Int => {
            let text = without_underscores();
            let digits = resolver::strip_sign(&text);
            if digits.starts_with(b"0") || !digits.contains(&b':') {
                int(digits)
            } else {
                let parts: Vec<&[u8]> = digits.split(|&b| b == b':').collect();
                if parts.len() > MAX_BASE60_PLACES {
                    return error(
                        start,
                        format!("exceeded maximum ({MAX_BASE60_PLACES}) places"),
                    );
                }
                let parts = parts.into_iter().map(|part| number::parse_int(part, 10));
                let parts: Option<Vec<i128>> = parts.collect();
                parts.map(|parts| number::base60(&parts))
            }
            .map(|n| Data::Int(if text[0] == b'-' { -n } else { n }))
        }
        Implicit::Float => {
            let text = without_underscores().to_ascii_lowercase();
            let sign = if text.first() == Some(&b'-') {
                -1.0
            } else {
                1.0
            };
            let digits = resolver::strip_sign(&text);
            float(digits).map(|x| Data::Float(sign * x))
        }
        Implicit::Timestamp => is_valid_timestamp(text).then_some(Data::Other),
        _ => Some(Data::Str(text.to_vec())),
    };
    data.ok_or(LoadError::InvalidValue)
}

/// A number without a sign or colons.
fn int(digits: &[u8]) -> Option<i128> {
    match digits {
        b"0" => Some(0),
        [b'0', b'b', rest @ ..] => number::parse_int(rest, 2),
        [b'0', b'x', rest @ ..] => number::parse_int(rest, 16),
        [b'0', ..] => number::parse_int(digits, 8),
        _ => number::parse_int(digits, 10),
    }
}

fn float(digits: &[u8]) -> Option<f64> {
    /// From 60 to this power, Python can't convert the factor.
    const MAX_PLACES: usize = 174;
    match digits {
        b".inf" => Some(f64::INFINITY),
        b".nan" => Some(f64::NAN),
        _ if digits.contains(&b':') => {
            let parts: Vec<&[u8]> = digits.split(|&b| b == b':').collect();
            if parts.len() > MAX_PLACES {
                return None;
            }
            let parts = parts.into_iter().map(number::parse_float);
            parts.rev().enumerate().try_fold(0.0, |sum, (place, part)| {
                Some(sum + part? * 60f64.powi(i32::try_from(place).ok()?))
            })
        }
        _ => number::parse_float(digits),
    }
}

fn is_valid_timestamp(text: &[u8]) -> bool {
    let text = text.strip_suffix(b"\n").unwrap_or(text);
    let Some(t) = resolver::parse_timestamp(text) else {
        return false;
    };
    let is_leap_year = t.year % 4 == 0 && (t.year % 100 != 0 || t.year % 400 == 0);
    let days = match t.month {
        2 if is_leap_year => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    t.year > 0
        && (1..=days).contains(&t.day)
        && t.time.is_none_or(|(h, m, s)| h < 24 && m < 60 && s < 60)
        && t.offset.is_none_or(|(h, m)| h * 60 + m < 24 * 60)
}
