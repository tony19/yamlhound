//! The options of every rule: names, types and defaults, as in yamllint's
//! `CONF` and `DEFAULT`.

use std::collections::HashMap;

use super::collections::{BRACES, BRACKETS, Forbid};
use super::indentation::IndentSequences;
use super::quoted_strings::{QuoteType, Required};
use super::values::TRUTHY;
use super::{
    CommentRule, Int, LineRule, RuleId, TokenRule, anchors, collections, comments, indentation,
    keys, lines, quoted_strings, simple, spaces, values,
};
use crate::pattern::Pattern;

/// An option's value in a config, as far as rules can use it.
#[derive(Clone, Debug)]
pub enum Value {
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(Vec<u8>),
    List(Vec<Value>),
    Other,
}

/// One of the things that a Python type tuple or list has.
enum Choice {
    BoolType,
    IntType,
    StrType,
    True,
    False,
    Text(&'static str),
}

enum Type {
    Bool,
    Int,
    OneOf(&'static [Choice]),
    ListOf(&'static [Choice]),
    /// A list of values that `truthy` knows.
    Truthy,
}

#[derive(Clone, Copy)]
enum Default {
    Bool(bool),
    Int(i128),
    Text(&'static str),
    List(&'static [&'static str]),
}

struct Spec {
    name: &'static str,
    of: Type,
    default: Default,
}

const fn flag(name: &'static str, default: bool) -> Spec {
    Spec {
        name,
        of: Type::Bool,
        default: Default::Bool(default),
    }
}

const fn number(name: &'static str, default: i128) -> Spec {
    Spec {
        name,
        of: Type::Int,
        default: Default::Int(default),
    }
}

const fn strings(name: &'static str) -> Spec {
    Spec {
        name,
        of: Type::ListOf(&[Choice::StrType]),
        default: Default::List(&[]),
    }
}

const COLLECTION: &[Spec] = &[
    Spec {
        name: "forbid",
        of: Type::OneOf(&[Choice::BoolType, Choice::Text("non-empty")]),
        default: Default::Bool(false),
    },
    number("min-spaces-inside", 0),
    number("max-spaces-inside", 0),
    number("min-spaces-inside-empty", -1),
    number("max-spaces-inside-empty", -1),
];

fn specs(rule: RuleId) -> &'static [Spec] {
    match rule {
        RuleId::Anchors => {
            const {
                &[
                    flag("forbid-undeclared-aliases", true),
                    flag("forbid-duplicated-anchors", false),
                    flag("forbid-unused-anchors", false),
                ]
            }
        }
        RuleId::Braces | RuleId::Brackets => COLLECTION,
        RuleId::Colons => {
            const {
                &[
                    number("max-spaces-before", 0),
                    number("max-spaces-after", 1),
                ]
            }
        }
        RuleId::Commas => {
            const {
                &[
                    number("max-spaces-before", 0),
                    number("min-spaces-after", 1),
                    number("max-spaces-after", 1),
                ]
            }
        }
        RuleId::Comments => {
            const {
                &[
                    flag("require-starting-space", true),
                    flag("ignore-shebangs", true),
                    number("min-spaces-from-content", 2),
                ]
            }
        }
        RuleId::DocumentEnd | RuleId::DocumentStart => const { &[flag("present", true)] },
        RuleId::EmptyLines => {
            const {
                &[
                    number("max", 2),
                    number("max-start", 0),
                    number("max-end", 0),
                ]
            }
        }
        RuleId::EmptyValues => {
            const {
                &[
                    flag("forbid-in-block-mappings", true),
                    flag("forbid-in-flow-mappings", true),
                    flag("forbid-in-block-sequences", true),
                ]
            }
        }
        RuleId::FloatValues => {
            const {
                &[
                    flag("require-numeral-before-decimal", false),
                    flag("forbid-scientific-notation", false),
                    flag("forbid-nan", false),
                    flag("forbid-inf", false),
                ]
            }
        }
        RuleId::Hyphens => const { &[number("max-spaces-after", 1)] },
        RuleId::Indentation => {
            const {
                &[
                    Spec {
                        name: "spaces",
                        of: Type::OneOf(&[Choice::IntType, Choice::Text("consistent")]),
                        default: Default::Text("consistent"),
                    },
                    Spec {
                        name: "indent-sequences",
                        of: Type::OneOf(&[
                            Choice::BoolType,
                            Choice::Text("whatever"),
                            Choice::Text("consistent"),
                        ]),
                        default: Default::Bool(true),
                    },
                    flag("check-multi-line-strings", false),
                ]
            }
        }
        RuleId::KeyDuplicates => const { &[flag("forbid-duplicated-merge-keys", false)] },
        RuleId::KeyOrdering => const { &[strings("ignored-keys")] },
        RuleId::LineLength => {
            const {
                &[
                    number("max", 80),
                    flag("allow-non-breakable-words", true),
                    flag("allow-non-breakable-inline-mappings", false),
                ]
            }
        }
        RuleId::NewLines => {
            const {
                &[Spec {
                    name: "type",
                    of: Type::OneOf(&[
                        Choice::Text("unix"),
                        Choice::Text("dos"),
                        Choice::Text("platform"),
                    ]),
                    default: Default::Text("unix"),
                }]
            }
        }
        RuleId::OctalValues => {
            const {
                &[
                    flag("forbid-implicit-octal", true),
                    flag("forbid-explicit-octal", true),
                ]
            }
        }
        RuleId::QuotedStrings => {
            const {
                &[
                    Spec {
                        name: "quote-type",
                        of: Type::OneOf(&[
                            Choice::Text("any"),
                            Choice::Text("single"),
                            Choice::Text("double"),
                            Choice::Text("consistent"),
                        ]),
                        default: Default::Text("any"),
                    },
                    Spec {
                        name: "required",
                        of: Type::OneOf(&[
                            Choice::True,
                            Choice::False,
                            Choice::Text("only-when-needed"),
                        ]),
                        default: Default::Bool(true),
                    },
                    strings("extra-required"),
                    strings("extra-allowed"),
                    flag("allow-quoted-quotes", false),
                    flag("check-keys", false),
                ]
            }
        }
        RuleId::Truthy => {
            const {
                &[
                    Spec {
                        name: "allowed-values",
                        of: Type::Truthy,
                        default: Default::List(&["true", "false"]),
                    },
                    flag("check-keys", true),
                ]
            }
        }
        RuleId::CommentsIndentation | RuleId::NewLineAtEndOfFile | RuleId::TrailingSpaces => &[],
    }
}

impl Default {
    fn value(self) -> Value {
        let text = |s: &str| Value::Str(s.as_bytes().to_vec());
        match self {
            Default::Bool(b) => Value::Bool(b),
            Default::Int(n) => Value::Int(n),
            Default::Text(s) => text(s),
            Default::List(all) => Value::List(all.iter().copied().map(text).collect()),
        }
    }
}

/// Names and default values of all options of a rule.
pub fn defaults(rule: RuleId) -> impl Iterator<Item = (&'static str, Value)> {
    specs(rule).iter().map(|s| (s.name, s.default.value()))
}

impl Choice {
    /// Compares as Python does, where `1 == True`.
    fn accepts(&self, value: &Value) -> bool {
        match (self, value) {
            (Choice::BoolType, Value::Bool(_))
            | (Choice::IntType, Value::Int(_))
            | (Choice::StrType, Value::Str(_)) => true,
            (Choice::Text(text), Value::Str(s)) => text.as_bytes() == s,
            (Choice::True | Choice::False, _) => {
                let number = match value {
                    Value::Bool(b) => f64::from(u8::from(*b)),
                    Value::Int(n) => *n as f64,
                    Value::Float(x) => *x,
                    _ => return false,
                };
                number
                    == if matches!(self, Choice::True) {
                        1.0
                    } else {
                        0.0
                    }
            }
            _ => false,
        }
    }

    fn repr(&self) -> String {
        match self {
            Choice::BoolType => "<class 'bool'>".to_string(),
            Choice::IntType => "<class 'int'>".to_string(),
            Choice::StrType => "<class 'str'>".to_string(),
            Choice::True => "True".to_string(),
            Choice::False => "False".to_string(),
            Choice::Text(text) => format!("'{text}'"),
        }
    }
}

fn reprs(choices: &[Choice]) -> String {
    let all: Vec<String> = choices.iter().map(Choice::repr).collect();
    all.join(", ")
}

/// Checks one option, and returns what is wrong with it.
pub fn validate(rule: RuleId, option: &[u8], value: &Value) -> Result<(), Vec<u8>> {
    let id = rule.name();
    let quoted = [b"\"", option, b"\""].concat();
    let error =
        |before: &str, after: String| Err([before.as_bytes(), &quoted, after.as_bytes()].concat());
    let Some(spec) = specs(rule).iter().find(|s| s.name.as_bytes() == option) else {
        return error("unknown option ", format!(" for rule \"{id}\""));
    };
    let is_list_of = |accept: &dyn Fn(&Value) -> bool| match value {
        Value::List(items) => items.iter().all(accept),
        _ => false,
    };
    let any = |choices: &[Choice], value: &Value| choices.iter().any(|c| c.accepts(value));
    let expected = match spec.of {
        Type::Bool if !matches!(value, Value::Bool(_)) => "be bool".to_string(),
        Type::Int if !matches!(value, Value::Int(_) | Value::Bool(_)) => "be int".to_string(),
        Type::OneOf(choices) if !any(choices, value) => format!("be in ({})", reprs(choices)),
        Type::ListOf(choices) if !is_list_of(&|v| any(choices, v)) => {
            format!("only contain values in [{}]", reprs(choices))
        }
        Type::Truthy if !is_list_of(&is_truthy) => {
            // In yamllint's order.
            let [on, bools] = [&TRUTHY[..12], &TRUTHY[12..]];
            let all = [&on[..6], bools, &on[6..]].concat();
            format!("only contain values in ['{}']", all.join("', '"))
        }
        _ => return Ok(()),
    };
    error("option ", format!(" of \"{id}\" should {expected}"))
}

fn is_truthy(value: &Value) -> bool {
    matches!(value, Value::Str(s) if TRUTHY.iter().any(|t| t.as_bytes() == s))
}

/// The options that take regular expressions, in the order to check them.
pub const PATTERN_OPTIONS: [(RuleId, &str); 3] = [
    (RuleId::QuotedStrings, "extra-required"),
    (RuleId::QuotedStrings, "extra-allowed"),
    (RuleId::KeyOrdering, "ignored-keys"),
];

/// The options of an enabled rule, ready for use.
#[derive(Clone, Debug)]
pub enum Options {
    Anchors(anchors::Options),
    Braces(collections::Options),
    Brackets(collections::Options),
    Colons(spaces::Colons),
    Commas(spaces::Commas),
    Comments(comments::Comments),
    CommentsIndentation,
    DocumentEnd(simple::DocumentEnd),
    DocumentStart(simple::DocumentStart),
    EmptyLines(lines::EmptyLines),
    EmptyValues(simple::EmptyValues),
    FloatValues(values::FloatValues),
    Hyphens(spaces::Hyphens),
    Indentation(indentation::Options),
    KeyDuplicates(keys::KeyDuplicates),
    KeyOrdering(keys::KeyOrdering),
    LineLength(lines::LineLength),
    NewLineAtEndOfFile,
    NewLines(lines::NewLines),
    OctalValues(values::OctalValues),
    QuotedStrings(quoted_strings::Options),
    TrailingSpaces,
    Truthy(values::Truthy),
}

/// A checker for one file, by what it looks at.
pub enum Checker<'o> {
    Token(Box<dyn TokenRule<'o> + 'o>),
    Comment(Box<dyn CommentRule + 'o>),
    Line(Box<dyn LineRule + 'o>),
}

/// Reads validated options.
struct Reader<'p, F> {
    get: F,
    patterns: &'p HashMap<Vec<u8>, Pattern>,
}

impl<F: Fn(&str) -> Value> Reader<'_, F> {
    fn flag(&self, name: &str) -> bool {
        matches!((self.get)(name), Value::Bool(true))
    }

    fn int(&self, name: &str) -> Int {
        match (self.get)(name) {
            Value::Bool(b) => Int {
                value: i128::from(b),
                is_bool: true,
            },
            Value::Int(n) => Int::new(n),
            _ => Int::new(0),
        }
    }

    fn text(&self, name: &str) -> Vec<u8> {
        match (self.get)(name) {
            Value::Str(s) => s,
            _ => Vec::new(),
        }
    }

    fn strings(&self, name: &str) -> Vec<Vec<u8>> {
        let Value::List(items) = (self.get)(name) else {
            return Vec::new();
        };
        let strings = items.into_iter().filter_map(|item| match item {
            Value::Str(s) => Some(s),
            _ => None,
        });
        strings.collect()
    }

    fn patterns(&self, name: &str) -> Vec<Pattern> {
        let texts = self.strings(name).into_iter();
        let patterns = texts.filter_map(|text| self.patterns.get(&text));
        patterns.cloned().collect()
    }

    fn collection(&self) -> collections::Options {
        collections::Options {
            forbid: match (self.get)("forbid") {
                Value::Bool(true) => Forbid::Yes,
                Value::Str(_) => Forbid::NonEmpty,
                _ => Forbid::No,
            },
            min: self.int("min-spaces-inside"),
            max: self.int("max-spaces-inside"),
            min_empty: self.int("min-spaces-inside-empty"),
            max_empty: self.int("max-spaces-inside-empty"),
        }
    }
}

impl Options {
    /// Reads options that `validate` accepted, with the defaults filled in.
    /// `patterns` has all their regular expressions by text.
    pub fn new(
        rule: RuleId,
        get: impl Fn(&str) -> Value,
        patterns: &HashMap<Vec<u8>, Pattern>,
    ) -> Self {
        let conf = Reader { get, patterns };
        match rule {
            RuleId::Anchors => Options::Anchors(anchors::Options {
                forbid_undeclared: conf.flag("forbid-undeclared-aliases"),
                forbid_duplicated: conf.flag("forbid-duplicated-anchors"),
                forbid_unused: conf.flag("forbid-unused-anchors"),
            }),
            RuleId::Braces => Options::Braces(conf.collection()),
            RuleId::Brackets => Options::Brackets(conf.collection()),
            RuleId::Colons => Options::Colons(spaces::Colons {
                max_before: conf.int("max-spaces-before"),
                max_after: conf.int("max-spaces-after"),
            }),
            RuleId::Commas => Options::Commas(spaces::Commas {
                max_before: conf.int("max-spaces-before"),
                min_after: conf.int("min-spaces-after"),
                max_after: conf.int("max-spaces-after"),
            }),
            RuleId::Comments => Options::Comments(comments::Comments {
                require_starting_space: conf.flag("require-starting-space"),
                ignore_shebangs: conf.flag("ignore-shebangs"),
                min_spaces_from_content: conf.int("min-spaces-from-content"),
            }),
            RuleId::CommentsIndentation => Options::CommentsIndentation,
            RuleId::DocumentEnd => Options::DocumentEnd(simple::DocumentEnd {
                present: conf.flag("present"),
            }),
            RuleId::DocumentStart => Options::DocumentStart(simple::DocumentStart {
                present: conf.flag("present"),
            }),
            RuleId::EmptyLines => Options::EmptyLines(lines::EmptyLines {
                max: conf.int("max"),
                max_start: conf.int("max-start"),
                max_end: conf.int("max-end"),
            }),
            RuleId::EmptyValues => Options::EmptyValues(simple::EmptyValues {
                in_block_mappings: conf.flag("forbid-in-block-mappings"),
                in_flow_mappings: conf.flag("forbid-in-flow-mappings"),
                in_block_sequences: conf.flag("forbid-in-block-sequences"),
            }),
            RuleId::FloatValues => Options::FloatValues(values::FloatValues {
                require_numeral_before_decimal: conf.flag("require-numeral-before-decimal"),
                forbid_scientific_notation: conf.flag("forbid-scientific-notation"),
                forbid_nan: conf.flag("forbid-nan"),
                forbid_inf: conf.flag("forbid-inf"),
            }),
            RuleId::Hyphens => Options::Hyphens(spaces::Hyphens {
                max_after: conf.int("max-spaces-after"),
            }),
            RuleId::Indentation => Options::Indentation(indentation::Options {
                spaces: match (conf.get)("spaces") {
                    Value::Int(_) => Some(conf.int("spaces")),
                    _ => None,
                },
                indent_sequences: match (conf.get)("indent-sequences") {
                    Value::Bool(true) => IndentSequences::Yes,
                    Value::Str(s) if s == b"whatever" => IndentSequences::Whatever,
                    Value::Str(_) => IndentSequences::Consistent,
                    _ => IndentSequences::No,
                },
                check_multi_line_strings: conf.flag("check-multi-line-strings"),
            }),
            RuleId::KeyDuplicates => Options::KeyDuplicates(keys::KeyDuplicates {
                forbid_duplicated_merge_keys: conf.flag("forbid-duplicated-merge-keys"),
            }),
            RuleId::KeyOrdering => Options::KeyOrdering(keys::KeyOrdering {
                ignored_keys: conf.patterns("ignored-keys"),
            }),
            RuleId::LineLength => Options::LineLength(lines::LineLength {
                max: conf.int("max"),
                allow_non_breakable_words: conf.flag("allow-non-breakable-words"),
                allow_non_breakable_inline_mappings: conf
                    .flag("allow-non-breakable-inline-mappings"),
            }),
            RuleId::NewLineAtEndOfFile => Options::NewLineAtEndOfFile,
            RuleId::NewLines => Options::NewLines(lines::NewLines {
                dos: match conf.text("type").as_slice() {
                    b"dos" => true,
                    b"platform" => cfg!(windows),
                    _ => false,
                },
            }),
            RuleId::OctalValues => Options::OctalValues(values::OctalValues {
                forbid_implicit: conf.flag("forbid-implicit-octal"),
                forbid_explicit: conf.flag("forbid-explicit-octal"),
            }),
            RuleId::QuotedStrings => Options::QuotedStrings(quoted_strings::Options {
                quote_type: match conf.text("quote-type").as_slice() {
                    b"single" => QuoteType::Single,
                    b"double" => QuoteType::Double,
                    b"consistent" => QuoteType::Consistent,
                    _ => QuoteType::Any,
                },
                required: match (conf.get)("required") {
                    Value::Bool(true) => Required::Yes,
                    Value::Bool(false) => Required::No,
                    Value::Str(_) => Required::OnlyWhenNeeded,
                    _ => Required::Neither,
                },
                extra_required: conf.patterns("extra-required"),
                extra_allowed: conf.patterns("extra-allowed"),
                allow_quoted_quotes: conf.flag("allow-quoted-quotes"),
                check_keys: conf.flag("check-keys"),
            }),
            RuleId::TrailingSpaces => Options::TrailingSpaces,
            RuleId::Truthy => Options::Truthy(values::Truthy {
                allowed_values: {
                    let mut allowed = conf.strings("allowed-values");
                    allowed.sort();
                    allowed
                },
                check_keys: conf.flag("check-keys"),
            }),
        }
    }

    pub fn checker(&self) -> Checker<'_> {
        match self {
            Options::Anchors(o) => Checker::Token(Box::new(anchors::Rule::new(o))),
            Options::Braces(options) => Checker::Token(Box::new(collections::Rule {
                options,
                of: &BRACES,
            })),
            Options::Brackets(options) => Checker::Token(Box::new(collections::Rule {
                options,
                of: &BRACKETS,
            })),
            Options::Colons(o) => Checker::Token(Box::new(o)),
            Options::Commas(o) => Checker::Token(Box::new(o)),
            Options::Comments(o) => Checker::Comment(Box::new(o)),
            Options::CommentsIndentation => {
                Checker::Comment(Box::new(comments::CommentsIndentation))
            }
            Options::DocumentEnd(o) => Checker::Token(Box::new(o)),
            Options::DocumentStart(o) => Checker::Token(Box::new(o)),
            Options::EmptyLines(o) => Checker::Line(Box::new(o)),
            Options::EmptyValues(o) => Checker::Token(Box::new(o)),
            Options::FloatValues(o) => Checker::Token(Box::new(o)),
            Options::Hyphens(o) => Checker::Token(Box::new(o)),
            Options::Indentation(o) => Checker::Token(Box::new(indentation::Rule::new(o))),
            Options::KeyDuplicates(o) => Checker::Token(Box::new(keys::KeyDuplicatesRule::new(o))),
            Options::KeyOrdering(o) => Checker::Token(Box::new(keys::KeyOrderingRule::new(o))),
            Options::LineLength(o) => Checker::Line(Box::new(o)),
            Options::NewLineAtEndOfFile => Checker::Line(Box::new(lines::NewLineAtEndOfFile)),
            Options::NewLines(o) => Checker::Line(Box::new(o)),
            Options::OctalValues(o) => Checker::Token(Box::new(o)),
            Options::QuotedStrings(o) => Checker::Token(Box::new(quoted_strings::Rule::new(o))),
            Options::TrailingSpaces => Checker::Line(Box::new(lines::TrailingSpaces)),
            Options::Truthy(o) => Checker::Token(Box::new(values::TruthyRule::new(o))),
        }
    }
}

/// A message about a pattern outside the supported subset.
pub fn unsupported_pattern(rule: RuleId, option: &str, pattern: &[u8]) -> Vec<u8> {
    let mut message = format!(
        "option \"{option}\" of \"{}\": unsupported regular expression \"",
        rule.name()
    )
    .into_bytes();
    message.extend(pattern);
    message.push(b'"');
    message
}
