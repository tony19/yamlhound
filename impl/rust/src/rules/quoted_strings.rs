use std::borrow::Cow;

use super::{Outcome, Report, TokenRule, View};
use crate::pattern::Pattern;
use crate::resolver::{Implicit, resolve};
use crate::scalar;
use crate::scanner::{Source, scan};
use crate::search;
use crate::text;
use crate::token::{Kind, Kinds, Style, Token};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuoteType {
    Any,
    Single,
    Double,
    Consistent,
}

impl QuoteType {
    fn name(self) -> &'static str {
        match self {
            QuoteType::Any => "any",
            QuoteType::Single => "single",
            QuoteType::Double => "double",
            QuoteType::Consistent => "consistent",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Required {
    Yes,
    No,
    OnlyWhenNeeded,
    /// `0`, `1` and the like: yamllint takes them, but then checks nothing.
    Neither,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub quote_type: QuoteType,
    pub required: Required,
    pub extra_required: Vec<Pattern>,
    pub extra_allowed: Vec<Pattern>,
    pub allow_quoted_quotes: bool,
    pub check_keys: bool,
}

pub struct Rule<'o> {
    options: &'o Options,
    /// Below 0 after a stray `]` or `}`.
    flow_level: i64,
    /// The style that `consistent` asks for: the first one that it is asked about.
    style: Option<Style>,
}

impl<'o> Rule<'o> {
    pub fn new(options: &'o Options) -> Self {
        Rule {
            options,
            flow_level: 0,
            style: None,
        }
    }

    fn has_right_quotes(&mut self, token: &Token, value: &[u8]) -> bool {
        let matches_type = match self.options.quote_type {
            QuoteType::Any => true,
            QuoteType::Single => token.style == Style::Single,
            QuoteType::Double => token.style == Style::Double,
            QuoteType::Consistent => *self.style.get_or_insert(token.style) == token.style,
        };
        let other_quote = if token.style == Style::Single {
            b'"'
        } else {
            b'\''
        };
        matches_type || self.options.allow_quoted_quotes && value.contains(&other_quote)
    }
}

impl<'a> TokenRule<'a> for Rule<'_> {
    fn kinds(&self) -> Kinds {
        Kinds::of(&[
            Kind::FlowMappingStart,
            Kind::FlowSequenceStart,
            Kind::FlowMappingEnd,
            Kind::FlowSequenceEnd,
            Kind::Scalar,
        ])
    }

    fn check(&mut self, view: &View<'a>, report: &mut Report) -> Outcome {
        let token = view.token;
        match token.kind {
            Kind::FlowMappingStart | Kind::FlowSequenceStart => self.flow_level += 1,
            Kind::FlowMappingEnd | Kind::FlowSequenceEnd => self.flow_level -= 1,
            _ => {}
        }
        let Some(prev) = view.prev else {
            return Ok(());
        };
        let is_checked = token.kind == Kind::Scalar
            && !token.style.is_block()
            && match prev.kind {
                Kind::BlockEntry | Kind::FlowEntry | Kind::FlowSequenceStart | Kind::Value => true,
                Kind::Tag => prev.tag_handle(view.src.bytes) != Some(b"!!"),
                Kind::Key => self.options.check_keys,
                _ => false,
            };
        if !is_checked {
            return Ok(());
        }
        let value = view.value_of(token);
        let is_quoted = token.style.is_quoted();
        let is_string = resolve(&value) == Implicit::Str;
        if !is_quoted && !is_string {
            return Ok(());
        }

        let options = self.options;
        let matches = |patterns: &[Pattern]| patterns.iter().any(|p| p.is_match(&value));
        let wrong = match (options.required, is_quoted) {
            (Required::Neither, _) => None,
            (Required::Yes, false) => Some("not quoted with"),
            (Required::No | Required::OnlyWhenNeeded, false) => {
                matches(&options.extra_required).then_some("not quoted")
            }
            (Required::OnlyWhenNeeded, true)
                if is_string && !value.is_empty() && !self.needs_quotes(view, &value) =>
            {
                let is_extra = matches(&options.extra_required) || matches(&options.extra_allowed);
                (!is_extra).then_some("redundantly quoted with")
            }
            (_, true) => (!self.has_right_quotes(token, &value)).then_some("not quoted with"),
        };
        if let Some(wrong) = wrong {
            let node = match prev.kind {
                Kind::Key => "key",
                _ => "value",
            };
            let (kind, end) = if wrong.ends_with("with") {
                (options.quote_type.name(), " quotes")
            } else {
                ("", "")
            };
            let space = if kind.is_empty() { "" } else { " " };
            let text = format_args!("string {node} is {wrong}{space}{kind}{end}");
            report.add_at(token.start, text);
        }
        Ok(())
    }
}

impl Rule<'_> {
    fn needs_quotes(&self, view: &View, value: &[u8]) -> bool {
        let token = view.token;
        if !view.src.compat && has_special_space(value) {
            return true;
        }
        if self.flow_level > 0 && value.iter().any(|b| b",[]{}".contains(b)) {
            return true;
        }
        // Special characters are assumed to come from an escape.
        if token.style == Style::Double
            && (text::first_forbidden(value, false).is_some() || has_escaped_line_break(view))
        {
            return true;
        }
        !is_plain(value, view.src.compat)
    }
}

/// Characters that fixed mode takes literally, so that they are easy to miss
/// without quotes.
fn has_special_space(value: &[u8]) -> bool {
    text::chars(value).any(|c| matches!(c, 0x09 | 0x85 | 0x2028 | 0x2029 | 0xfeff))
}

fn has_escaped_line_break(view: &View) -> bool {
    let token = view.token;
    if token.start.line == token.end.line {
        return false;
    }
    let text = &view.src.bytes[token.start.at() + 1..token.end.at() - 1];
    search::find(text, b"\\\n").is_some() || search::find(text, b"\\\r\n").is_some()
}

/// Whether the value would be the same without quotes.
fn is_plain(value: &[u8], compat: bool) -> bool {
    let bytes = [b"key: ", value, b"\0"].concat();
    let scan = scan(Source::new(&bytes, compat));
    // Before the value: stream start, mapping start, key, scalar, colon.
    let [_, _, _, _, _, first, second, ..] = scan.tokens.as_slice() else {
        return false;
    };
    first.is_plain_scalar()
        && second.kind == Kind::BlockEnd
        && match scalar::value(first, &scan.src) {
            Cow::Borrowed(text) => text == value,
            Cow::Owned(text) => text == value,
        }
}
