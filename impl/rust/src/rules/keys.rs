//! `key-duplicates` and `key-ordering`.

use std::borrow::Cow;
use std::collections::HashSet;

use super::{Crash, Outcome, Report, TokenRule, View, with_value};
use crate::pattern::Pattern;
use crate::token::{Kind, Kinds, Token};

/// What a token does to the stack of open collections.
enum Step<'a> {
    OpenMapping,
    OpenSequence,
    Close,
    Key(&'a Token, Cow<'a, [u8]>),
    Nothing,
}

const KINDS: Kinds = Kinds::of(&[
    Kind::BlockMappingStart,
    Kind::FlowMappingStart,
    Kind::BlockSequenceStart,
    Kind::FlowSequenceStart,
    Kind::BlockEnd,
    Kind::FlowMappingEnd,
    Kind::FlowSequenceEnd,
    Kind::Key,
]);

fn step<'a>(view: &View<'a>) -> Step<'a> {
    match view.token.kind {
        Kind::BlockMappingStart | Kind::FlowMappingStart => Step::OpenMapping,
        Kind::BlockSequenceStart | Kind::FlowSequenceStart => Step::OpenSequence,
        Kind::BlockEnd | Kind::FlowMappingEnd | Kind::FlowSequenceEnd => Step::Close,
        Kind::Key => match view.next {
            Some(next) if next.kind == Kind::Scalar => Step::Key(next, view.value_of(next)),
            _ => Step::Nothing,
        },
        _ => Step::Nothing,
    }
}

#[derive(Clone, Debug)]
pub struct KeyDuplicates {
    pub forbid_duplicated_merge_keys: bool,
}

/// Mappings with more keys than this get a hash table.
const MAX_LISTED: usize = 16;

struct OpenCollection<'a> {
    is_mapping: bool,
    /// Where its keys start in the list of all keys.
    first_key: usize,
    /// All its keys, if there are too many to go through the list each time.
    table: Option<HashSet<Cow<'a, [u8]>>>,
}

pub struct KeyDuplicatesRule<'a> {
    options: &'a KeyDuplicates,
    stack: Vec<OpenCollection<'a>>,
    /// The different keys so far of all open mappings, those of the innermost last.
    keys: Vec<Cow<'a, [u8]>>,
}

impl<'a> KeyDuplicatesRule<'a> {
    pub fn new(options: &'a KeyDuplicates) -> Self {
        KeyDuplicatesRule {
            options,
            stack: Vec::new(),
            keys: Vec::new(),
        }
    }

    fn open(&mut self, is_mapping: bool) {
        self.stack.push(OpenCollection {
            is_mapping,
            first_key: self.keys.len(),
            table: None,
        });
    }

    /// Adds a key to the innermost mapping. Returns whether it was there already.
    #[expect(clippy::ptr_arg, reason = "a borrowed key is kept without copying it")]
    fn has_or_add(&mut self, key: &Cow<'a, [u8]>) -> bool {
        let Some(mapping) = self.stack.last_mut().filter(|c| c.is_mapping) else {
            return false;
        };
        if let Some(table) = &mut mapping.table {
            return !table.insert(key.clone());
        }
        let keys = &self.keys[mapping.first_key..];
        if keys.contains(key) {
            return true;
        }
        if keys.len() == MAX_LISTED {
            let mut table: HashSet<_> = self.keys.drain(mapping.first_key..).collect();
            table.insert(key.clone());
            mapping.table = Some(table);
        } else {
            self.keys.push(key.clone());
        }
        false
    }
}

impl<'a> TokenRule<'a> for KeyDuplicatesRule<'a> {
    fn kinds(&self) -> Kinds {
        KINDS
    }

    fn check(&mut self, view: &View<'a>, report: &mut Report) -> Outcome {
        match step(view) {
            Step::OpenMapping => self.open(true),
            Step::OpenSequence => self.open(false),
            Step::Close => {
                if let Some(closed) = self.stack.pop() {
                    self.keys.truncate(closed.first_key);
                }
            }
            Step::Key(token, key) => {
                if self.has_or_add(&key)
                    && (&*key != b"<<" || self.options.forbid_duplicated_merge_keys)
                {
                    let text = with_value("duplication of key ", &key, " in mapping");
                    report.add_at(token.start, text);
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

enum Open<'a> {
    Mapping { highest_key: Option<Cow<'a, [u8]>> },
    Sequence,
}

pub struct KeyOrderingRule<'a> {
    options: &'a KeyOrdering,
    stack: Vec<Open<'a>>,
}

impl<'a> KeyOrderingRule<'a> {
    pub fn new(options: &'a KeyOrdering) -> Self {
        KeyOrderingRule {
            options,
            stack: Vec::new(),
        }
    }
}

impl<'a> TokenRule<'a> for KeyOrderingRule<'a> {
    fn kinds(&self) -> Kinds {
        KINDS
    }

    fn check(&mut self, view: &View<'a>, report: &mut Report) -> Outcome {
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
                    if key < *highest {
                        let text = with_value("wrong ordering of key ", &key, " in mapping");
                        report.add_at(token.start, text);
                        return Ok(());
                    }
                }
                *highest_key = Some(key);
            }
            Step::Nothing => {}
        }
        Ok(())
    }
}
