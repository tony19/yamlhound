//! `braces` and `brackets`.

use super::{Int, Limit, Outcome, Report, TokenRule, View, spaces_after, spaces_before};
use crate::token::{Kind, Kinds};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Forbid {
    No,
    Yes,
    NonEmpty,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub forbid: Forbid,
    pub min: Int,
    pub max: Int,
    pub min_empty: Int,
    pub max_empty: Int,
}

/// What differs between the two rules.
pub struct Type {
    start: Kind,
    end: Kind,
    forbidden: &'static str,
    messages: [&'static str; 4],
}

pub const BRACES: Type = Type {
    start: Kind::FlowMappingStart,
    end: Kind::FlowMappingEnd,
    forbidden: "forbidden flow mapping",
    messages: [
        "too few spaces inside braces",
        "too many spaces inside braces",
        "too few spaces inside empty braces",
        "too many spaces inside empty braces",
    ],
};

pub const BRACKETS: Type = Type {
    start: Kind::FlowSequenceStart,
    end: Kind::FlowSequenceEnd,
    forbidden: "forbidden flow sequence",
    messages: [
        "too few spaces inside brackets",
        "too many spaces inside brackets",
        "too few spaces inside empty brackets",
        "too many spaces inside empty brackets",
    ],
};

pub struct Rule<'o> {
    pub options: &'o Options,
    pub of: &'static Type,
}

impl<'a> TokenRule<'a> for Rule<'_> {
    fn kinds(&self) -> Kinds {
        Kinds::of(&[self.of.start, self.of.end])
    }

    fn check(&mut self, view: &View<'a>, report: &mut Report) -> Outcome {
        let options = self.options;
        let [too_few, too_many, too_few_empty, too_many_empty] = self.of.messages;
        let limit = Limit {
            min: options.min,
            max: options.max,
            too_few,
            too_many,
        };
        if view.token.kind == self.of.start {
            let is_empty = view.next_is(Kinds::of(&[self.of.end]));
            let is_forbidden = match options.forbid {
                Forbid::Yes => true,
                Forbid::NonEmpty => !is_empty,
                Forbid::No => false,
            };
            if is_forbidden {
                let token = view.token;
                report.add(token.start.line + 1, token.end.col + 1, self.of.forbidden);
            } else if is_empty {
                let or = |empty: Int, general: Int| if empty.value == -1 { general } else { empty };
                let limit = Limit {
                    min: or(options.min_empty, options.min),
                    max: or(options.max_empty, options.max),
                    too_few: too_few_empty,
                    too_many: too_many_empty,
                };
                spaces_after(view, limit, report);
            } else {
                spaces_after(view, limit, report);
            }
        } else if view.token.kind == self.of.end && !view.prev_is(Kinds::of(&[self.of.start])) {
            spaces_before(view, limit, report);
        }
        Ok(())
    }
}
