//! The output formats.

use crate::rules::{Level, Problem, Problems};
use crate::text;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Parsable,
    Standard,
    Colored,
    Github,
}

/// Adds the problems of a file that are in `shown`. `name` is in Python's form.
pub fn write(
    out: &mut Vec<u8>,
    format: Format,
    name: &[u8],
    problems: &Problems,
    shown: &[&Problem],
) {
    if shown.is_empty() {
        return;
    }
    let mut writer = Writer {
        out,
        name: Vec::new(),
    };
    text::push_output(&mut writer.name, name);
    match format {
        Format::Parsable => {}
        Format::Standard => writer.heading("", ""),
        Format::Colored => writer.heading("\x1b[4m", "\x1b[0m"),
        Format::Github => writer.heading("::group::", ""),
    }
    for problem in shown {
        writer.problem(format, problem, problems.text(problem));
        writer.push("\n");
    }
    match format {
        Format::Parsable => {}
        Format::Github => writer.push("::endgroup::\n\n"),
        _ => writer.push("\n"),
    }
}

struct Writer<'o> {
    out: &'o mut Vec<u8>,
    /// The name of the file as it is printed.
    name: Vec<u8>,
}

impl Writer<'_> {
    fn push(&mut self, text: &str) {
        self.out.extend(text.as_bytes());
    }

    fn name(&mut self) {
        self.out.extend(&self.name);
    }

    fn number(&mut self, number: i128) {
        // Much faster than the general way.
        if let Ok(mut rest) = u64::try_from(number) {
            let start = self.out.len();
            loop {
                self.out.push(b'0' + (rest % 10) as u8);
                rest /= 10;
                if rest == 0 {
                    break;
                }
            }
            self.out[start..].reverse();
        } else {
            self.push(&number.to_string());
        }
    }

    /// `line:column`
    fn place(&mut self, problem: &Problem) {
        self.number(problem.line.into());
        self.push(":");
        self.number(problem.column);
    }

    /// The name of the rule, if there is one.
    fn rule(&mut self, before: &str, problem: &Problem, after: &str) {
        if let Some(rule) = problem.rule {
            self.push(before);
            self.push(rule.name());
            self.push(after);
        }
    }

    fn pad(&mut self, length: usize) {
        self.out.resize(self.out.len().max(length), b' ');
    }

    fn heading(&mut self, before: &str, after: &str) {
        self.push(before);
        self.name();
        self.push(after);
        self.push("\n");
    }

    fn problem(&mut self, format: Format, problem: &Problem, text: &[u8]) {
        let level = problem.level.name();
        let start = self.out.len();
        match format {
            Format::Parsable => {
                self.name();
                self.push(":");
                self.place(problem);
                self.push(": [");
                self.push(level);
                self.push("] ");
                text::push_output(self.out, text);
                self.rule(" (", problem, ")");
            }
            Format::Standard => {
                self.push("  ");
                self.place(problem);
                self.pad(start + 12);
                self.push(level);
                self.pad(start + 21);
                text::push_output(self.out, text);
                self.rule("  (", problem, ")");
            }
            Format::Colored => {
                self.push("  \x1b[2m");
                self.place(problem);
                self.push("\x1b[0m");
                self.pad(start + 20);
                self.push(match problem.level {
                    Level::Warning => "\x1b[33m",
                    Level::Error => "\x1b[31m",
                });
                self.push(level);
                self.push("\x1b[0m");
                self.pad(start + 38);
                text::push_output(self.out, text);
                self.rule("  \x1b[2m(", problem, ")\x1b[0m");
            }
            Format::Github => {
                self.push("::");
                self.push(level);
                self.push(" file=");
                self.name();
                self.push(",line=");
                self.number(problem.line.into());
                self.push(",col=");
                self.number(problem.column);
                self.push("::");
                self.place(problem);
                self.push(" ");
                self.rule("[", problem, "] ");
                text::push_output(self.out, text);
            }
        }
    }
}
