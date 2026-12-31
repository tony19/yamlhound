//! Tokens: small, and without text of their own. They point into the source.

/// A place in the source. Lines and columns count from 0, columns in code
/// points without byte order marks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mark {
    pub pos: u32,
    pub line: u32,
    pub col: u32,
}

impl Mark {
    pub fn at(self) -> usize {
        self.pos as usize
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    StreamStart,
    StreamEnd,
    Directive,
    DocumentStart,
    DocumentEnd,
    BlockSequenceStart,
    BlockMappingStart,
    BlockEnd,
    FlowSequenceStart,
    FlowMappingStart,
    FlowSequenceEnd,
    FlowMappingEnd,
    Key,
    Value,
    BlockEntry,
    FlowEntry,
    Alias,
    Anchor,
    Tag,
    Scalar,
    /// Marks where a key may start in the scanner. It is never handed out.
    MaybeKey,
}

impl Kind {
    /// PyYAML's name for it, as in its messages.
    pub fn name(self) -> &'static str {
        match self {
            Kind::StreamStart => "<stream start>",
            Kind::StreamEnd => "<stream end>",
            Kind::Directive => "<directive>",
            Kind::DocumentStart => "<document start>",
            Kind::DocumentEnd => "<document end>",
            Kind::BlockSequenceStart => "<block sequence start>",
            Kind::BlockMappingStart => "<block mapping start>",
            Kind::BlockEnd => "<block end>",
            Kind::FlowSequenceStart => "[",
            Kind::FlowMappingStart => "{",
            Kind::FlowSequenceEnd => "]",
            Kind::FlowMappingEnd => "}",
            Kind::Key => "?",
            Kind::Value => ":",
            Kind::BlockEntry => "-",
            Kind::FlowEntry => ",",
            Kind::Alias => "<alias>",
            Kind::Anchor => "<anchor>",
            Kind::Tag => "<tag>",
            Kind::Scalar => "<scalar>",
            Kind::MaybeKey => "",
        }
    }
}

/// How a scalar is written, or which directive it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// A plain scalar, or a token that isn't a scalar.
    Plain,
    Single,
    Double,
    Literal,
    Folded,
    YamlDirective,
    TagDirective,
}

impl Style {
    pub fn is_quoted(self) -> bool {
        matches!(self, Style::Single | Style::Double)
    }

    pub fn is_block(self) -> bool {
        matches!(self, Style::Literal | Style::Folded)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Token {
    pub kind: Kind,
    pub style: Style,
    /// The value is exactly the source text (inside the quotes).
    pub verbatim: bool,
    /// The value has no characters.
    pub empty: bool,
    /// A block scalar that starts in column 0 (F13).
    pub unindented: bool,
    pub start: Mark,
    pub end: Mark,
    /// Block scalars: the column where the content starts.
    pub indent: u32,
}

impl Token {
    pub fn new(kind: Kind, start: Mark, end: Mark) -> Self {
        Token {
            kind,
            style: Style::Plain,
            verbatim: false,
            empty: false,
            unindented: false,
            start,
            end,
            indent: 0,
        }
    }

    pub fn is_plain_scalar(&self) -> bool {
        self.kind == Kind::Scalar && self.style == Style::Plain
    }

    pub fn is_block_scalar(&self) -> bool {
        self.kind == Kind::Scalar && self.style.is_block()
    }

    /// The name of an anchor or alias.
    pub fn name<'a>(&self, src: &'a [u8]) -> &'a [u8] {
        &src[self.start.at() + 1..self.end.at()]
    }

    /// The handle of a tag. `None` for `!<...>` and for `!` alone.
    pub fn tag_handle<'a>(&self, src: &'a [u8]) -> Option<&'a [u8]> {
        let tag = &src[self.start.at()..self.end.at()];
        if tag.len() == 1 || tag[1] == b'<' {
            return None;
        }
        let end = tag[1..].iter().position(|&b| b == b'!');
        Some(&tag[..end.map_or(1, |i| i + 2)])
    }

    /// The part of a tag after the handle, still with its `%` escapes.
    pub fn tag_suffix<'a>(&self, src: &'a [u8]) -> &'a [u8] {
        let tag = &src[self.start.at()..self.end.at()];
        match self.tag_handle(src) {
            Some(handle) => &tag[handle.len()..],
            None if tag.len() == 1 => tag,
            None => &tag[2..tag.len() - 1],
        }
    }
}

/// The major and minor number of a `%YAML` directive, without leading zeros.
pub fn yaml_version<'a>(token: &Token, src: &'a [u8]) -> (&'a [u8], &'a [u8]) {
    let args = directive_args(token, src, "%YAML".len());
    let dot = args.iter().position(|&b| b == b'.').unwrap_or(args.len());
    let trim = |number: &'a [u8]| {
        let zeros = number.iter().take_while(|&&b| b == b'0').count();
        &number[zeros..]
    };
    (trim(&args[..dot]), trim(args.get(dot + 1..).unwrap_or(&[])))
}

/// The handle and the prefix of a `%TAG` directive. The prefix still has its
/// `%` escapes.
pub fn tag_definition<'a>(token: &Token, src: &'a [u8]) -> (&'a [u8], &'a [u8]) {
    let args = directive_args(token, src, "%TAG".len());
    let is_blank = |b: &u8| matches!(b, b' ' | b'\t');
    let end = args.iter().position(is_blank).unwrap_or(args.len());
    let (handle, rest) = args.split_at(end);
    let blanks = rest.iter().take_while(|b| is_blank(b)).count();
    (handle, &rest[blanks..])
}

fn directive_args<'a>(token: &Token, src: &'a [u8], name: usize) -> &'a [u8] {
    let args = &src[token.start.at() + name..token.end.at()];
    let blanks = args.iter().take_while(|b| matches!(b, b' ' | b'\t'));
    &args[blanks.count()..]
}
