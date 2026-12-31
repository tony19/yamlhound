//! The output formats.

use std::fmt::Display;
use std::io::Write;

use crate::rules::{Level, Problem};
use crate::text;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Parsable,
    Standard,
    Colored,
    Github,
}

/// Adds the problems of a file. `name` is in Python's form.
pub fn write(out: &mut Vec<u8>, format: Format, name: &[u8], problems: &[&Problem]) {
    if problems.is_empty() {
        return;
    }
    match format {
        Format::Parsable => {}
        Format::Standard => push_line(out, "", name, ""),
        Format::Colored => push_line(out, "\x1b[4m", name, "\x1b[0m"),
        Format::Github => push_line(out, "::group::", name, ""),
    }
    for problem in problems {
        write_problem(out, format, name, problem);
        out.push(b'\n');
    }
    match format {
        Format::Parsable => {}
        Format::Github => push(out, "::endgroup::\n\n"),
        _ => out.push(b'\n'),
    }
}

fn push(out: &mut Vec<u8>, text: impl Display) {
    // Writing to a vector can't fail.
    let _ = write!(out, "{text}");
}

fn push_line(out: &mut Vec<u8>, before: &str, name: &[u8], after: &str) {
    push(out, before);
    text::push_output(out, name);
    push(out, after);
    out.push(b'\n');
}

fn write_problem(out: &mut Vec<u8>, format: Format, name: &[u8], problem: &Problem) {
    let (line, column) = (problem.line, problem.column);
    let level = problem.level.name();
    let rule = problem.rule.map(|rule| rule.name());
    let start = out.len();
    match format {
        Format::Parsable => {
            text::push_output(out, name);
            push(out, format_args!(":{line}:{column}: [{level}] "));
            text::push_output(out, &problem.text);
            if let Some(rule) = rule {
                push(out, format_args!(" ({rule})"));
            }
        }
        Format::Standard => {
            push(out, format_args!("  {line}:{column}"));
            pad(out, start + 12);
            push(out, level);
            pad(out, start + 21);
            text::push_output(out, &problem.text);
            if let Some(rule) = rule {
                push(out, format_args!("  ({rule})"));
            }
        }
        Format::Colored => {
            let color = match problem.level {
                Level::Warning => 33,
                Level::Error => 31,
            };
            push(out, format_args!("  \x1b[2m{line}:{column}\x1b[0m"));
            pad(out, start + 20);
            push(out, format_args!("\x1b[{color}m{level}\x1b[0m"));
            pad(out, start + 38);
            text::push_output(out, &problem.text);
            if let Some(rule) = rule {
                push(out, format_args!("  \x1b[2m({rule})\x1b[0m"));
            }
        }
        Format::Github => {
            push(out, format_args!("::{level} file="));
            text::push_output(out, name);
            push(
                out,
                format_args!(",line={line},col={column}::{line}:{column} "),
            );
            if let Some(rule) = rule {
                push(out, format_args!("[{rule}] "));
            }
            text::push_output(out, &problem.text);
        }
    }
}

fn pad(out: &mut Vec<u8>, length: usize) {
    out.resize(out.len().max(length), b' ');
}
