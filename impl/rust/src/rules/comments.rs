//! `comments` and `comments-indentation`.

use super::{Comment, CommentRule, Int, Report, distance};
use crate::token::{Kind, Mark};

#[derive(Clone, Debug)]
pub struct Comments {
    pub require_starting_space: bool,
    pub ignore_shebangs: bool,
    pub min_spaces_from_content: Int,
}

impl CommentRule for &Comments {
    fn check(&self, comment: &Comment, report: &mut Report) {
        let min = self.min_spaces_from_content;
        if min.value != -1 && comment.is_inline() {
            let pos = Mark {
                pos: comment.pos as u32,
                ..Mark::default()
            };
            if distance(comment.src, comment.before.end, pos) < min.value {
                let text = format!("too few spaces before comment: expected {min}");
                report.add(comment.line, comment.column, text);
            }
        }
        if !self.require_starting_space {
            return;
        }
        let text = &comment.src.bytes[comment.pos..];
        let hashes = text.iter().take_while(|&&b| b == b'#').count();
        let first = text[hashes];
        let is_shebang = first == b'!' && comment.line == 1 && comment.column == 1;
        if !matches!(first, b' ' | b'\n' | b'\r' | 0) && !(is_shebang && self.ignore_shebangs) {
            let column = comment.column + hashes as u32;
            report.add(comment.line, column, "missing starting space in comment");
        }
    }
}

pub struct CommentsIndentation;

impl CommentRule for CommentsIndentation {
    fn check(&self, comment: &Comment, report: &mut Report) {
        let before = &comment.before;
        let is_first = before.kind == Kind::StreamStart;
        if !is_first && before.end.line + 1 == comment.line {
            return;
        }
        let next_indent = match comment.after.kind {
            Kind::StreamEnd => 0,
            _ => comment.after.start.col as usize,
        };
        let mut prev_indent = next_indent;
        if !is_first {
            let line = &comment.src.bytes[..before.start.at()];
            let start = line.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
            let line = &comment.src.bytes[start..];
            let indent = line.iter().take_while(|&&b| b == b' ').count();
            prev_indent = prev_indent.max(indent);
        }
        if let Some((column, false)) = comment.previous {
            prev_indent = column as usize - 1;
        }
        let indent = comment.column as usize - 1;
        if indent != prev_indent && indent != next_indent {
            report.add(
                comment.line,
                comment.column,
                "comment not indented like content",
            );
        }
    }
}
