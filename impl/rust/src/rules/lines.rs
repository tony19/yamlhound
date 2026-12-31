//! Rules that look at lines: `empty-lines`, `line-length`,
//! `new-line-at-end-of-file`, `new-lines` and `trailing-spaces`.

use super::{Crash, Int, Line, LineRule, Outcome, Report};
use crate::scanner::{Source, scan};
use crate::search;
use crate::text;
use crate::token::Kind;

#[derive(Clone, Debug)]
pub struct EmptyLines {
    pub max: Int,
    pub max_start: Int,
    pub max_end: Int,
}

impl LineRule for &EmptyLines {
    fn check(&self, line: &Line, report: &mut Report) -> Outcome {
        let buffer = line.src.text();
        let rest = &buffer[line.end..];
        // Only the last blank line of a series counts.
        if line.start != line.end
            || rest.is_empty()
            || rest.starts_with(b"\n\n")
            || rest.starts_with(b"\r\n\r\n")
        {
            return Ok(());
        }
        let mut before = &buffer[..line.start];
        let mut blank_lines = 0i64;
        for line_break in [&b"\r\n"[..], b"\n"] {
            while let Some(shorter) = before.strip_suffix(line_break) {
                blank_lines += 1;
                before = shorter;
            }
        }
        let mut max = self.max;
        if before.is_empty() {
            blank_lines += 1;
            max = self.max_start;
        }
        if rest == b"\n" || rest == b"\r\n" {
            if line.end == 0 {
                return Ok(());
            }
            max = self.max_end;
        }
        if i128::from(blank_lines) > max.value {
            let text = format_args!("too many blank lines ({blank_lines} > {max})");
            report.add(line.number, 1, text);
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct LineLength {
    pub max: Int,
    pub allow_non_breakable_words: bool,
    pub allow_non_breakable_inline_mappings: bool,
}

impl LineRule for &LineLength {
    fn checks_all_lines(&self) -> bool {
        true
    }

    fn check(&self, line: &Line, report: &mut Report) -> Outcome {
        let content = line.content();
        let max = self.max;
        if content.len() as i128 <= max.value {
            return Ok(());
        }
        let length = text::char_count(content);
        if length as i128 <= max.value {
            return Ok(());
        }
        if (self.allow_non_breakable_words || self.allow_non_breakable_inline_mappings)
            && self.is_allowed(line)?
        {
            return Ok(());
        }
        let text = format_args!("line too long ({length} > {max} characters)");
        report.add(line.number, max.value + 1, text);
        Ok(())
    }
}

impl LineLength {
    fn is_allowed(&self, line: &Line) -> Result<bool, Crash> {
        let content = line.content();
        let mut start = content.iter().take_while(|&&b| b == b' ').count();
        match content.get(start) {
            None => return Ok(false),
            Some(b'#') => {
                start += content[start..].iter().take_while(|&&b| b == b'#').count();
                if line.start + start == line.src.text().len() {
                    return Err(Crash);
                }
                start += text::char_at(line.src.bytes, line.start + start).1;
            }
            Some(b'-') => {
                start += 1 + text::char_at(line.src.bytes, line.start + start + 1).1;
            }
            Some(_) => {}
        }
        let is_one_word = !search::contains(content.get(start..).unwrap_or(&[]), b' ');
        Ok(is_one_word
            || self.allow_non_breakable_inline_mappings && has_unbreakable_value(line, content))
    }
}

/// Whether the line is a mapping whose value has no spaces.
fn has_unbreakable_value(line: &Line, content: &[u8]) -> bool {
    let bytes = [content, b"\0"].concat();
    let scan = scan(Source::new(&bytes, line.src.compat));
    let mut in_mapping = false;
    let mut after_colon = false;
    for token in &scan.tokens {
        if after_colon && token.kind == Kind::Scalar {
            let value = text::char_offset(content, token.start.col as usize);
            return !search::contains(&content[value..], b' ');
        }
        // The token after a colon isn't looked at again.
        after_colon = in_mapping && !after_colon && token.kind == Kind::Value;
        in_mapping |= token.kind == Kind::BlockMappingStart;
    }
    false
}

pub struct NewLineAtEndOfFile;

impl LineRule for NewLineAtEndOfFile {
    fn check(&self, line: &Line, report: &mut Report) -> Outcome {
        if line.end == line.src.text().len() && line.end > line.start {
            report.add(
                line.number,
                text::char_count(line.content()) as i128 + 1,
                "no new line character at the end of file",
            );
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NewLines {
    pub dos: bool,
}

impl LineRule for &NewLines {
    fn check(&self, line: &Line, report: &mut Report) -> Outcome {
        let rest = &line.src.text()[line.end..];
        if line.start != 0 || rest.is_empty() {
            return Ok(());
        }
        let (expected, text) = if self.dos {
            (&b"\r\n"[..], "wrong new line character: expected \\r\\n")
        } else {
            (&b"\n"[..], "wrong new line character: expected \\n")
        };
        if !rest.starts_with(expected) {
            report.add(1, text::char_count(line.content()) as i128 + 1, text);
        }
        Ok(())
    }
}

pub struct TrailingSpaces;

impl LineRule for TrailingSpaces {
    fn checks_all_lines(&self) -> bool {
        true
    }

    fn check(&self, line: &Line, report: &mut Report) -> Outcome {
        let content = line.content();
        let is_space = |b: &u8| matches!(b, b' ' | b'\t'..=b'\r');
        let end = content
            .iter()
            .rposition(|b| !is_space(b))
            .map_or(0, |i| i + 1);
        if matches!(content.get(end), Some(b' ' | b'\t')) {
            report.add(
                line.number,
                text::char_count(&content[..end]) as i128 + 1,
                "trailing spaces",
            );
        }
        Ok(())
    }
}
