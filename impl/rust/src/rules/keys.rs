//! `key-duplicates` and `key-ordering`.

use std::borrow::Cow;
use std::collections::HashSet;

use super::{Crash, Outcome, Report, TokenRule, View, with_value};
use crate::pattern::Pattern;
use crate::token::{Kind, Token};

/// What a token does to the stack of open collections.
enum Step<'a> {
    OpenMapping,
    OpenSequence,
    Close,
    Key(Token, Cow<'a, [u8]>),
    Nothing,
}

fn step<'a>(view: &View<'a>) -> Step<'a> {
    match view.token.kind {
        Kind::BlockMappingStart | Kind::FlowMappingStart => Step::OpenMapping,
        Kind::BlockSequenceStart | Kind::FlowSequenceStart => Step::OpenSequence,
        Kind::BlockEnd | Kind::FlowMappingEnd | Kind::FlowSequenceEnd => Step::Close,
        Kind::Key => match view.next {
            Some(next) if next.kind == Kind::Scalar => Step::Key(next, view.value_of(&next)),
            _ => Step::Nothing,
        },
        _ => Step::Nothing,
    }
}

#[derive(Clone, Debug)]
pub struct KeyDuplicates {
    pub forbid_duplicated_merge_keys: bool,
}

pub struct KeyDuplicatesRule<'o> {
    options: &'o KeyDuplicates,
    /// The keys so far of every open mapping, and `None` for sequences.
    stack: Vec<Option<HashSet<Vec<u8>>>>,
}

impl<'o> KeyDuplicatesRule<'o> {
    pub fn new(options: &'o KeyDuplicates) -> Self {
        KeyDuplicatesRule {
            options,
            stack: Vec::new(),
        }
    }
}

impl TokenRule for KeyDuplicatesRule<'_> {
    fn check(&mut self, view: &View, report: &mut Report) -> Outcome {
        match step(view) {
            Step::OpenMapping => self.stack.push(Some(HashSet::new())),
            Step::OpenSequence => self.stack.push(None),
            Step::Close => {
                self.stack.pop();
            }
            Step::Key(token, key) => {
                if let Some(Some(keys)) = self.stack.last_mut() {
                    if !keys.contains(&*key) {
                        keys.insert(key.into_owned());
                    } else if &*key != b"<<" || self.options.forbid_duplicated_merge_keys {
                        let text = with_value("duplication of key ", &key, " in mapping");
                        report.add_at(token.start, text);
                    }
                }
            }
            Step::Nothing => {}
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct KeyOrdering {
    pub ignored_keys: Vec<Pattern>,
}

enum Open {
    Mapping { highest_key: Option<Vec<u8>> },
    Sequence,
}

pub struct KeyOrderingRule<'o> {
    options: &'o KeyOrdering,
    stack: Vec<Open>,
}

impl<'o> KeyOrderingRule<'o> {
    pub fn new(options: &'o KeyOrdering) -> Self {
        KeyOrderingRule {
            options,
            stack: Vec::new(),
        }
    }
}

impl TokenRule for KeyOrderingRule<'_> {
    fn check(&mut self, view: &View, report: &mut Report) -> Outcome {
        match step(view) {
            Step::OpenMapping => self.stack.push(Open::Mapping { highest_key: None }),
            Step::OpenSequence => self.stack.push(Open::Sequence),
            Step::Close => {
                self.stack.pop();
            }
            Step::Key(token, key) => {
                let Some(Open::Mapping { highest_key }) = self.stack.last_mut() else {
                    return Ok(());
                };
                if self.options.ignored_keys.iter().any(|p| p.is_match(&key)) {
                    return Ok(());
                }
                if let Some(highest) = highest_key {
                    // Python's strcoll() doesn't take NUL characters.
                    if highest.contains(&0) || key.contains(&0) {
                        return Err(Crash);
                    }
                    if *key < **highest {
                        let text = with_value("wrong ordering of key ", &key, " in mapping");
                        report.add_at(token.start, text);
                        return Ok(());
                    }
                }
                *highest_key = Some(key.into_owned());
            }
            Step::Nothing => {}
        }
        Ok(())
    }
}
