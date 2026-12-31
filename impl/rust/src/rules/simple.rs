//! `document-end`, `document-start` and `empty-values`.

use super::{Outcome, Report, TokenRule, View};
use crate::token::{Kind, Kinds};

#[derive(Clone, Debug)]
pub struct DocumentEnd {
    pub present: bool,
}

impl<'a> TokenRule<'a> for &DocumentEnd {
    fn kinds(&self) -> Kinds {
        Kinds::of(&[Kind::StreamEnd, Kind::DocumentStart, Kind::DocumentEnd])
    }

    fn check(&mut self, view: &View<'a>, report: &mut Report) -> Outcome {
        const MISSING: &str = "missing document end \"...\"";
        let token = view.token;
        if self.present {
            let after_end =
                view.prev_is(const { Kinds::of(&[Kind::DocumentEnd, Kind::StreamStart]) });
            if token.kind == Kind::StreamEnd && !after_end {
                // The line before, which counts from 1.
                report.add(token.start.line, 1, MISSING);
            } else if token.kind == Kind::DocumentStart
                && !after_end
                && !view.prev_is(const { Kinds::of(&[Kind::Directive]) })
            {
                report.add(token.start.line + 1, 1, MISSING);
            }
        } else if token.kind == Kind::DocumentEnd {
            report.add_at(token.start, "found forbidden document end \"...\"");
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct DocumentStart {
    pub present: bool,
}

impl<'a> TokenRule<'a> for &DocumentStart {
    fn kinds(&self) -> Kinds {
        if self.present {
            Kinds::NONE
        } else {
            Kinds::of(&[Kind::DocumentStart])
        }
    }

    fn kinds_before(&self) -> Kinds {
        if self.present {
            Kinds::of(&[Kind::StreamStart, Kind::DocumentEnd, Kind::Directive])
        } else {
            Kinds::NONE
        }
    }

    fn check(&mut self, view: &View<'a>, report: &mut Report) -> Outcome {
        let token = view.token;
        if !self.present {
            report.add_at(token.start, "found forbidden document start \"---\"");
        } else if !matches!(
            token.kind,
            Kind::DocumentStart | Kind::Directive | Kind::StreamEnd
        ) {
            report.add(token.start.line + 1, 1, "missing document start \"---\"");
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct EmptyValues {
    pub in_block_mappings: bool,
    pub in_flow_mappings: bool,
    pub in_block_sequences: bool,
}

impl<'a> TokenRule<'a> for &EmptyValues {
    fn kinds(&self) -> Kinds {
        Kinds::of(&[Kind::Value, Kind::BlockEntry])
    }

    fn check(&mut self, view: &View<'a>, report: &mut Report) -> Outcome {
        let Some(next) = view.next else {
            return Ok(());
        };
        let text = match (view.token.kind, next.kind) {
            (Kind::Value, Kind::Key | Kind::BlockEnd) if self.in_block_mappings => {
                "empty value in block mapping"
            }
            (Kind::Value, Kind::FlowEntry | Kind::FlowMappingEnd) if self.in_flow_mappings => {
                "empty value in flow mapping"
            }
            (Kind::BlockEntry, Kind::Key | Kind::BlockEnd | Kind::BlockEntry)
                if self.in_block_sequences =>
            {
                "empty value in block sequence"
            }
            _ => return Ok(()),
        };
        let token = view.token;
        report.add(token.start.line + 1, token.end.col + 1, text);
        Ok(())
    }
}
