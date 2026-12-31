//! `colons`, `commas` and `hyphens`.

use super::{
    Int, Limit, Outcome, Report, TokenRule, View, distance, is_explicit_key, spaces_after,
    spaces_before,
};
use crate::token::{Kind, Kinds};

#[derive(Clone, Debug)]
pub struct Colons {
    pub max_before: Int,
    pub max_after: Int,
}

impl<'a> TokenRule<'a> for &Colons {
    fn kinds(&self) -> Kinds {
        Kinds::of(&[Kind::Value, Kind::Key])
    }

    fn check(&mut self, view: &View<'a>, report: &mut Report) -> Outcome {
        let token = view.token;
        if token.kind == Kind::Value {
            // `*alias :` needs its space.
            let follows_alias = view.prev.is_some_and(|prev| {
                prev.kind == Kind::Alias && distance(view.src, prev.end, token.start) == 1
            });
            if !follows_alias {
                let before = Limit::max(self.max_before, "too many spaces before colon");
                spaces_before(view, before, report);
                let after = Limit::max(self.max_after, "too many spaces after colon");
                spaces_after(view, after, report);
            }
        }
        if token.kind == Kind::Key && is_explicit_key(view) {
            let after = Limit::max(self.max_after, "too many spaces after question mark");
            spaces_after(view, after, report);
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct Commas {
    pub max_before: Int,
    pub min_after: Int,
    pub max_after: Int,
}

impl<'a> TokenRule<'a> for &Commas {
    fn kinds(&self) -> Kinds {
        Kinds::of(&[Kind::FlowEntry])
    }

    fn check(&mut self, view: &View<'a>, report: &mut Report) -> Outcome {
        const BEFORE: &str = "too many spaces before comma";
        let start = view.token.start;
        let is_on_next_line = view.prev.is_some_and(|prev| prev.end.line < start.line);
        if is_on_next_line && self.max_before.value != -1 {
            report.add(start.line + 1, start.col.max(1), BEFORE);
        } else {
            spaces_before(view, Limit::max(self.max_before, BEFORE), report);
        }
        let after = Limit {
            min: self.min_after,
            max: self.max_after,
            too_few: "too few spaces after comma",
            too_many: "too many spaces after comma",
        };
        spaces_after(view, after, report);
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct Hyphens {
    pub max_after: Int,
}

impl<'a> TokenRule<'a> for &Hyphens {
    fn kinds(&self) -> Kinds {
        Kinds::of(&[Kind::BlockEntry])
    }

    fn check(&mut self, view: &View<'a>, report: &mut Report) -> Outcome {
        let after = Limit::max(self.max_after, "too many spaces after hyphen");
        spaces_after(view, after, report);
        Ok(())
    }
}
