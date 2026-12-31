use std::collections::HashMap;

use super::{Outcome, Report, TokenRule, View, with_value};
use crate::token::{Kind, Kinds, Mark};

#[derive(Clone, Debug)]
pub struct Options {
    pub forbid_undeclared: bool,
    pub forbid_duplicated: bool,
    pub forbid_unused: bool,
}

struct Anchor {
    name: Vec<u8>,
    place: Mark,
    used: bool,
}

pub struct Rule<'o> {
    options: &'o Options,
    /// In the order in which the names first appeared.
    anchors: Vec<Anchor>,
    index: HashMap<Vec<u8>, usize>,
}

impl<'o> Rule<'o> {
    pub fn new(options: &'o Options) -> Self {
        Rule {
            options,
            anchors: Vec::new(),
            index: HashMap::new(),
        }
    }
}

const DOCUMENT_EDGES: Kinds = Kinds::of(&[Kind::StreamEnd, Kind::DocumentStart, Kind::DocumentEnd]);

impl<'a> TokenRule<'a> for Rule<'_> {
    fn kinds(&self) -> Kinds {
        let options = self.options;
        if options.forbid_unused {
            // It looks for the last token of a document.
            Kinds::ALL
        } else if options.forbid_undeclared || options.forbid_duplicated {
            const {
                Kinds::of(&[
                    Kind::StreamStart,
                    Kind::DocumentStart,
                    Kind::DocumentEnd,
                    Kind::Alias,
                    Kind::Anchor,
                ])
            }
        } else {
            Kinds::NONE
        }
    }

    fn check(&mut self, view: &View<'a>, report: &mut Report) -> Outcome {
        let token = view.token;
        let options = self.options;
        if matches!(
            token.kind,
            Kind::StreamStart | Kind::DocumentStart | Kind::DocumentEnd
        ) {
            self.anchors.clear();
            // Not clear(): that takes time for all the space that was ever used.
            self.index = HashMap::new();
        }

        let known = match token.kind {
            Kind::Alias | Kind::Anchor => self.index.get(token.name(view.src.bytes)).copied(),
            _ => None,
        };
        if options.forbid_undeclared && token.kind == Kind::Alias && known.is_none() {
            let name = token.name(view.src.bytes);
            report.add_at(token.start, with_value("found undeclared alias ", name, ""));
        }
        if options.forbid_duplicated && token.kind == Kind::Anchor && known.is_some() {
            let name = token.name(view.src.bytes);
            report.add_at(
                token.start,
                with_value("found duplicated anchor ", name, ""),
            );
        }

        if options.forbid_unused {
            if view.next_is(DOCUMENT_EDGES) {
                // An alias that comes last isn't counted, as in yamllint.
                for anchor in self.anchors.iter().filter(|a| !a.used) {
                    let text = with_value("found unused anchor ", &anchor.name, "");
                    report.add_at(anchor.place, text);
                }
            } else if token.kind == Kind::Alias
                && let Some(index) = known
            {
                self.anchors[index].used = true;
            }
        }

        if token.kind == Kind::Anchor {
            let anchor = Anchor {
                name: token.name(view.src.bytes).to_vec(),
                place: token.start,
                used: false,
            };
            if let Some(index) = known {
                self.anchors[index] = anchor;
            } else {
                self.index.insert(anchor.name.clone(), self.anchors.len());
                self.anchors.push(anchor);
            }
        }
        Ok(())
    }
}
