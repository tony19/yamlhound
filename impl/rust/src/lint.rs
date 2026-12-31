//! Checks one file: decides on the mode, runs the rules over tokens, comments and
//! lines in the order in which yamllint does, and applies the comments that turn
//! rules off.

use crate::config::Config;
use crate::decode::{self, Encoding};
use crate::parser::Parser;
use crate::rules::{
    Checker, Comment, CommentRule, Level, Line, LineRule, Problem, Problems, Report, RuleId,
    TokenRule, View,
};
use crate::scanner::{ErrorKind, Scan, Source, SyntaxError, scan, unacceptable};
use crate::search;
use crate::steps;
use crate::text;
use crate::token::{Kind, Kinds, Token};
use crate::unicode;

/// Returns the problems of a file in the order in which they are printed.
pub fn lint(data: Vec<u8>, encoding: Option<Encoding>, config: &Config, path: &[u8]) -> Problems {
    let mut bytes = match decode::decode(data, encoding) {
        Ok(text) => text,
        Err(error) => {
            let mut lines = error.before.split(|&b| b == b'\n');
            let first = lines.next().unwrap_or_default();
            if lines.next().is_some() && is_disable_file(first) {
                return Problems::default();
            }
            let problem = format!("file is not valid {}", error.name);
            return only(problem_after(&error.before, config.compat, &problem));
        }
    };
    let first_line = &bytes[..search::position(&bytes, b'\n').unwrap_or(bytes.len())];
    if is_disable_file(first_line) {
        return Problems::default();
    }
    if let Some((at, c)) = text::first_forbidden(&bytes, !config.compat) {
        return only(problem_after(&bytes[..at], config.compat, &unacceptable(c)));
    }
    bytes.push(0);

    let (scan, error) = check_syntax(Source::new(&bytes, config.compat));
    let error = match error {
        Some(error) if error.kind == ErrorKind::Forbidden => return only(*error),
        error => error,
    };
    let mut problems = Linter::new(config, path).run(&scan);
    if let Some(error) = error {
        insert_syntax_error(&mut problems, &error);
    }
    problems
}

/// The result for a file that only gets a syntax error.
fn only(error: SyntaxError) -> Problems {
    let mut problems = Problems::default();
    insert_syntax_error(&mut problems, &error);
    problems
}

/// Scans and parses the whole text. The linter needs the tokens too.
///
/// A file that only passes with compat rules is linted with them (D1).
fn check_syntax(src: Source) -> (Scan, Option<Box<SyntaxError>>) {
    let fixed = scan(src);
    let Err(error) = Parser::new(&fixed).check() else {
        return (fixed, None);
    };
    let may_fall_back = !src.compat && error.kind != ErrorKind::Forbidden;
    if may_fall_back && text::first_forbidden(src.text(), false).is_none() {
        let compat = scan(src.with_mode(true));
        if Parser::new(&compat).check().is_ok() {
            return (compat, None);
        }
    }
    (fixed, Some(error))
}

/// `^#\s*yamllint disable-file\s*$`
fn is_disable_file(line: &[u8]) -> bool {
    line.strip_prefix(b"#")
        .and_then(|rest| text::trim_start(rest).strip_prefix(b"yamllint disable-file"))
        .is_some_and(|rest| text::trim_start(rest).is_empty())
}

/// The only problem of a file, at the place after `before` (D20).
fn problem_after(before: &[u8], compat: bool, problem: &str) -> SyntaxError {
    let bytes = [before, b"\0"].concat();
    let src = Source::new(&bytes, compat);
    let (mut line, mut start, mut at) = (0, 0, 0);
    while at < before.len() {
        let length = src.line_break(at);
        at += length.max(1);
        if length > 0 {
            line += 1;
            start = at;
        }
    }
    let last = &before[start..];
    let marks = last.windows(3).filter(|w| *w == text::BOM).count();
    SyntaxError {
        line,
        col: (text::char_count(last) - marks) as u32,
        problem: problem.as_bytes().to_vec(),
        kind: ErrorKind::Syntax,
    }
}

/// Puts the syntax error before the first problem that isn't before it. That one
/// is dropped, because it is probably about the same thing.
fn insert_syntax_error(problems: &mut Problems, error: &SyntaxError) {
    let error = Problem {
        line: error.line + 1,
        column: i128::from(error.col) + 1,
        level: Level::Error,
        text: problems.make_text([&b"syntax error: "[..], &error.problem, b" (syntax)"]),
        rule: None,
    };
    let problems = &mut problems.list;
    let place = problems
        .iter()
        .position(|p| error.line <= p.line && error.column <= p.column);
    match place {
        Some(place) => problems[place] = error,
        None => problems.push(error),
    }
}

/// A rule for one file.
struct Active<R> {
    id: RuleId,
    level: Level,
    check: R,
}

struct Linter<'c> {
    token_rules: Vec<Active<Box<dyn TokenRule<'c> + 'c>>>,
    /// For each kind of token, the rules that look at it: bit 0 stands for the first
    /// of `token_rules`, and so on.
    rules_by_kind: [u32; Kinds::COUNT],
    /// The same for the kind of the token before.
    rules_by_kind_before: [u32; Kinds::COUNT],
    comment_rules: Vec<Active<Box<dyn CommentRule + 'c>>>,
    line_rules: Vec<Active<Box<dyn LineRule + 'c>>>,
    /// Which of `line_rules` look at every line, as in `rules_by_kind`.
    all_line_rules: u32,
    /// Sets of rules, see `RuleId::bit`.
    enabled: u32,
    disabled: u32,
    disabled_for_line: u32,
    disabled_for_next_line: u32,
    problems: Problems,
    /// Where the problems of the current line start. Comments can still turn
    /// them off.
    line_start: usize,
}

impl<'c> Linter<'c> {
    fn new(config: &'c Config, path: &'c [u8]) -> Self {
        let mut linter = Linter {
            token_rules: Vec::new(),
            rules_by_kind: [0; Kinds::COUNT],
            rules_by_kind_before: [0; Kinds::COUNT],
            comment_rules: Vec::new(),
            line_rules: Vec::new(),
            all_line_rules: 0,
            enabled: 0,
            disabled: 0,
            disabled_for_line: 0,
            disabled_for_next_line: 0,
            problems: Problems::default(),
            line_start: 0,
        };
        for rule in config.rules_for(path) {
            let (id, level) = (rule.id, rule.level);
            linter.enabled |= id.bit();
            match rule.options.checker() {
                Checker::Token(check) => {
                    let number = linter.token_rules.len();
                    let (kinds, before) = (check.kinds(), check.kinds_before());
                    for kind in 0..Kinds::COUNT {
                        linter.rules_by_kind[kind] |= u32::from(kinds.has(kind)) << number;
                        linter.rules_by_kind_before[kind] |= u32::from(before.has(kind)) << number;
                    }
                    linter.token_rules.push(Active { id, level, check });
                }
                Checker::Comment(check) => linter.comment_rules.push(Active { id, level, check }),
                Checker::Line(check) => {
                    let all_lines = u32::from(check.checks_all_lines());
                    linter.all_line_rules |= all_lines << linter.line_rules.len();
                    linter.line_rules.push(Active { id, level, check });
                }
            }
        }
        linter
    }

    /// Goes through the tokens. A token needs the next two as well, so if there is
    /// an error after the last one, it stops earlier.
    fn run(mut self, scan: &'c Scan<'c>) -> Problems {
        let (src, tokens) = (&scan.src, &scan.tokens);
        let mut lines = Lines::new(src);
        let count = match scan.error {
            None => tokens.len(),
            Some(_) => tokens.len().saturating_sub(2),
        };
        let mut prev = None;
        for (index, token) in tokens[..count].iter().enumerate() {
            let next = tokens.get(index + 1);
            self.lines_before(token.start.line + 1, &mut lines);
            self.check_token(&View {
                src,
                token,
                prev,
                next,
                next_next: tokens.get(index + 2),
            });
            if let Some(next) = next {
                self.check_comments(src, token, next, &mut lines);
            }
            prev = Some(token);
        }
        self.lines_before(u32::MAX, &mut lines);
        // What is left comes after the last line, and yamllint forgets it.
        self.problems.list.truncate(self.line_start);
        self.problems
    }

    /// Checks lines up to, but without, this one. Most tokens don't start a new line,
    /// so only that test is inlined.
    #[inline(always)]
    fn lines_before(&mut self, number: u32, lines: &mut Lines) {
        if lines.number + 1 < number {
            self.check_lines(number, lines);
        }
    }

    #[inline(never)]
    fn check_lines(&mut self, number: u32, lines: &mut Lines) {
        while let Some(line) = lines.next_before(number) {
            self.check_line(&line);
        }
    }

    fn check_token(&mut self, view: &View<'c>) {
        let mut rules = self.rules_by_kind[view.token.kind as usize];
        if let Some(prev) = view.prev {
            rules |= self.rules_by_kind_before[prev.kind as usize];
        }
        while rules != 0 {
            let rule = &mut self.token_rules[rules.trailing_zeros() as usize];
            rules &= rules - 1;
            let before = self.problems.list.len();
            let mut report = Report {
                problems: &mut self.problems,
                rule: rule.id,
                level: rule.level,
            };
            if rule.check.check(view, &mut report).is_err() {
                self.problems.list.truncate(before);
            }
        }
    }

    fn check_line(&mut self, line: &Line) {
        let mut rules = if line.is_special() {
            (1 << self.line_rules.len()) - 1
        } else {
            self.all_line_rules
        };
        while rules != 0 {
            let rule = &self.line_rules[rules.trailing_zeros() as usize];
            rules &= rules - 1;
            let before = self.problems.list.len();
            let mut report = Report {
                problems: &mut self.problems,
                rule: rule.id,
                level: rule.level,
            };
            if rule.check.check(line, &mut report).is_err() {
                self.problems.list.truncate(before);
            }
        }
        // Everything about this line is known now.
        let disabled = self.disabled | self.disabled_for_line;
        if disabled != 0 {
            let of_line = self.problems.list.split_off(self.line_start);
            let is_enabled = |p: &Problem| p.rule.is_none_or(|rule| rule.bit() & disabled == 0);
            let enabled = of_line.into_iter().filter(is_enabled);
            self.problems.list.extend(enabled);
        }
        self.line_start = self.problems.list.len();
        self.disabled_for_line = std::mem::take(&mut self.disabled_for_next_line);
    }

    /// Finds the comments between two tokens: one for each line with a `#`.
    fn check_comments(&mut self, src: &Source, before: &Token, after: &Token, lines: &mut Lines) {
        if before.end.line == after.start.line
            && before.kind != Kind::StreamStart
            && after.kind != Kind::StreamEnd
        {
            return;
        }
        let mut pos = before.end.at();
        let gap = src.bytes.get(pos..after.start.at()).unwrap_or(&[]);
        if !search::contains(gap, b'#') {
            return;
        }
        let mut column = before.end.col + 1;
        let mut previous = None;
        let mut indent_before = None;
        for (line, part) in (before.end.line + 1..).zip(gap.split(|&b| b == b'\n')) {
            if let Some(hash) = search::position(part, b'#') {
                let is_later_line = line > before.end.line + 1;
                if is_later_line && indent_before.is_none() {
                    indent_before = Some(line_indent(src, before.start.at()));
                }
                let comment = Comment {
                    src,
                    line,
                    column: column + text::char_count(&part[..hash]) as u32,
                    pos: pos + hash,
                    before,
                    after,
                    previous,
                    indent_before: indent_before.unwrap_or(0),
                };
                self.lines_before(line, lines);
                self.check_comment(&comment);
                previous = Some((comment.column, comment.is_inline()));
            }
            pos += part.len() + 1;
            column = 1;
        }
    }

    fn check_comment(&mut self, comment: &Comment) {
        for rule in &self.comment_rules {
            let mut report = Report {
                problems: &mut self.problems,
                rule: rule.id,
                level: rule.level,
            };
            rule.check.check(comment, &mut report);
        }
        let text = comment.rest();
        if let Some(rules) = directive(text, "# yamllint disable") {
            self.disabled = match rules {
                Some(rules) => self.disabled | rules & self.enabled,
                None => self.enabled,
            };
        } else if let Some(rules) = directive(text, "# yamllint enable") {
            self.disabled &= !rules.unwrap_or(u32::MAX);
        } else if let Some(rules) = directive(text, "# yamllint disable-line") {
            let disabled = if comment.is_inline() {
                &mut self.disabled_for_line
            } else {
                &mut self.disabled_for_next_line
            };
            *disabled = match rules {
                Some(rules) => *disabled | rules & self.enabled,
                None => self.enabled,
            };
        }
    }
}

/// The spaces at the start of the line, up to `\n`, that has `at` in it.
fn line_indent(src: &Source, at: usize) -> u32 {
    let newline = search::last_position(&src.bytes[..at], b'\n');
    let start = newline.map_or(0, |i| i + 1);
    steps::add(at - start);
    let line = &src.bytes[start..];
    text::count_spaces(line) as u32
}

/// Reads a comment like `# yamllint disable rule:colons rule:commas`, which ends
/// at `\n` or the end of `comment`. Returns the set of rules it names, or
/// `Some(None)` if it names none, which means all.
fn directive(comment: &[u8], start: &str) -> Option<Option<u32>> {
    let mut rest = comment.strip_prefix(start.as_bytes())?;
    let mut rules = None;
    while let Some(after) = rest.strip_prefix(b" rule:") {
        let mut end = 0;
        while end < after.len() {
            let (c, length) = text::char_at(after, end);
            if unicode::is_space(c) {
                break;
            }
            end += length;
        }
        if end == 0 {
            return None;
        }
        let bit = RuleId::from_name(&after[..end]).map_or(0, RuleId::bit);
        rules = Some(rules.unwrap_or(0) | bit);
        rest = &after[end..];
    }
    loop {
        steps::add(1);
        match rest.first() {
            None | Some(b'\n') => return Some(rules),
            Some(_) => {
                let (c, length) = text::char_at(rest, 0);
                if !unicode::is_space(c) {
                    return None;
                }
                rest = &rest[length..];
            }
        }
    }
}

struct Lines<'a> {
    src: &'a Source<'a>,
    number: u32,
    /// Start of the next line, or `None` after the last one.
    start: Option<usize>,
}

impl<'a> Lines<'a> {
    fn new(src: &'a Source<'a>) -> Self {
        Lines {
            src,
            number: 0,
            start: Some(0),
        }
    }

    /// The next line, if its number is lower than `limit`.
    fn next_before(&mut self, limit: u32) -> Option<Line<'a>> {
        if self.number + 1 >= limit {
            return None;
        }
        let start = self.start?;
        self.number += 1;
        let text = self.src.text();
        let mut end = search::find_one(text, start, b'\n');
        self.start = (end < text.len()).then_some(end + 1);
        if self.start.is_some() && end > 0 && text[end - 1] == b'\r' {
            end -= 1;
        }
        Some(Line {
            src: self.src,
            number: self.number,
            start,
            end,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Origin;

    fn run(config: &str, text: &[u8]) -> Vec<String> {
        let config = Config::load(Origin::Text(config.as_bytes()), None).unwrap();
        let problems = lint(text.to_vec(), None, &config, b"");
        let lines = problems.list.iter().map(|p| {
            let text = String::from_utf8_lossy(problems.text(p));
            format!("{}:{} {text}", p.line, p.column)
        });
        lines.collect()
    }

    const COLONS: &str = "rules: {colons: enable, trailing-spaces: enable}";

    /// Most line rules only look at special lines.
    #[test]
    fn line_rules() {
        let config = "rules: {empty-lines: {max: 0}, line-length: {max: 3}, trailing-spaces: enable, \
                      new-line-at-end-of-file: enable, new-lines: {type: dos}}";
        let expected = [
            "1:2 wrong new line character: expected \\r\\n",
            "2:2 trailing spaces",
            "3:1 too many blank lines (1 > 0)",
            "4:4 line too long (4 > 3 characters)",
            "5:2 no new line character at the end of file",
        ];
        assert_eq!(run(config, b"a\nb \n\nc cc\nd"), expected);
    }

    #[test]
    fn directives() {
        let colon = "too many spaces after colon";
        for (text, lines) in [
            ("a:  1\nb:  2\n", vec![1, 2]),
            ("a:  1 # yamllint disable-line\nb:  2\n", vec![2]),
            (
                "# yamllint disable-line rule:colons\na:  1\nb:  2\n",
                vec![3],
            ),
            ("# yamllint disable rule:commas\na:  1\n", vec![2]),
            (
                "a:  1\n# yamllint disable\nb:  2\n# yamllint enable\nc:  3\n",
                vec![1, 5],
            ),
            ("# yamllint disable-lines\na:  1\n", vec![2]),
            ("# yamllint disable rule:\na:  1\n", vec![2]),
            ("# yamllint disable-file\na:  1\n", vec![]),
            ("#yamllint disable-file \r\na:  1\n", vec![]),
        ] {
            let expected: Vec<_> = lines.iter().map(|l| format!("{l}:4 {colon}")).collect();
            assert_eq!(run(COLONS, text.as_bytes()), expected, "{text:?}");
        }
    }

    #[test]
    fn syntax_error_replaces_problem() {
        let text = b"a:  1\nb: c: \n";
        assert_eq!(
            run(COLONS, text),
            [
                "1:4 too many spaces after colon",
                "2:5 syntax error: mapping values are not allowed here (syntax)",
            ]
        );
    }

    /// yamllint ignores a tag or anchor on the line of the key, also when it decides
    /// what ends there.
    #[test]
    fn indentation_after_property() {
        for property in ["!t", "&a"] {
            let text = format!("a: {property}\n- !t\nb: {property}\nb: 1\n");
            assert_eq!(
                run("rules: {indentation: enable}", text.as_bytes()),
                [
                    "2:1 wrong indentation: expected at least 1",
                    "3:1 wrong indentation: expected 2 but found 0",
                    "4:1 wrong indentation: expected at least 1",
                ],
                "{property}"
            );
        }
    }

    #[test]
    fn indentation() {
        let run = |options: &str, text: &str| {
            run(
                &format!("rules: {{indentation: {options}}}"),
                text.as_bytes(),
            )
            .join("|")
        };
        assert_eq!(run("{}", "a:\n  - b\nc:\n  d: 1\n"), "");
        assert_eq!(
            run("{}", "a:\n  b: 1\nc:\n   d: 1\n"),
            "4:4 wrong indentation: expected 2 but found 3"
        );
        assert_eq!(
            run("{indent-sequences: false}", "a:\n  - b\n"),
            "2:3 wrong indentation: expected 0 but found 2"
        );
        assert_eq!(
            run(
                "{spaces: 2, check-multi-line-strings: true}",
                "a: >\n    b\n"
            ),
            "2:5 wrong indentation: expected 2 but found 4"
        );
        assert_eq!(run("{spaces: 2}", "[\n  a, {\n    b: c\n  }\n]\n"), "");
    }

    #[test]
    fn comments_in_linear_time() {
        let n = 3000;
        let long_line = format!("---\na: [{}a]\n{}", "a, ".repeat(n), "# c\n".repeat(n));
        let returns = "a: 1 # yamllint disable-line\r".repeat(n);
        let config = "extends: default";
        for text in [long_line, returns] {
            let steps = steps::count(|| {
                run(config, text.as_bytes());
            });
            assert!(steps < 20 * n, "{steps}");
        }
    }

    /// Limits that a slow computer keeps, but quadratic time doesn't.
    #[test]
    fn repetitive_input() {
        let n = 50_000;
        let anchors: String = (0..n).map(|i| format!("- &a{i} x\n")).collect();
        let tags: String = (0..n).map(|i| format!("%TAG !a{i}! t:x\n")).collect();
        let nested = format!("{}a{}}}", "{".repeat(n), "}: b".repeat(n - 1));
        for text in [
            nested.clone(),
            format!("- '{nested}'"),
            format!("- a: {nested} c"),
            "{".repeat(n),
            "[".repeat(n),
            "a: 1 # c\r".repeat(n),
            format!("[{}a]\n{}", "a, ".repeat(n), "# c\n".repeat(n)),
            anchors + &"---\na\n".repeat(n),
            tags + &"---\n".repeat(n),
            "a\n".to_string() + &"\u{feff}\n".repeat(n) + "b",
            "\n".repeat(n) + "\r\n" + &"\n".repeat(n),
            "]\u{feff}".repeat(n),
        ] {
            let config = "extends: default\nrules: {quoted-strings: {required: \
                          only-when-needed}, anchors: {forbid-unused-anchors: true}, \
                          key-ordering: enable, line-length: \
                          {allow-non-breakable-inline-mappings: true}}";
            for compat in ["", "\ncompat: true"] {
                let start = std::time::Instant::now();
                run(&format!("{config}{compat}"), text.as_bytes());
                let time = start.elapsed();
                assert!(time.as_secs() < 20, "{time:?} {:?}", &text[..20]);
            }
        }
    }

    #[test]
    fn state_after_crash() {
        // `d` still counts as the first token of its line. `c` too, but the first
        // problem after a syntax error isn't shown.
        assert_eq!(
            run("rules: {indentation: enable}", b"] c\n] d\n"),
            [
                "1:1 syntax error: expected the node content, but found ']' (syntax)",
                "2:3 wrong indentation: expected 0 but found 2",
            ]
        );
        let keys = b"b: 1\n\"\\0\": 1\na: 1\nc: 1\n";
        assert_eq!(
            run("rules: {key-ordering: enable}", keys),
            ["3:1 wrong ordering of key \"a\" in mapping"]
        );
    }

    #[test]
    fn falls_back_to_compat() {
        let passes_only_in_compat = "a: 1\u{85}b:  2\n\n".as_bytes();
        assert_eq!(run(COLONS, passes_only_in_compat).len(), 1);
        assert!(run(COLONS, passes_only_in_compat)[0].starts_with("2:4 too many"));
    }

    #[test]
    fn bad_input() {
        let error = |text: &[u8]| run(COLONS, text).join("|");
        let forbidden = "special characters are not allowed (syntax)";
        assert_eq!(
            error("a: 1\r\u{feff}b: \x07".as_bytes()),
            format!("2:4 syntax error: unacceptable character #x0007: {forbidden}")
        );
        assert_eq!(
            error(b"a:  1\nb: \x7f\n"),
            format!("2:4 syntax error: unacceptable character #x007f: {forbidden}")
        );
        assert_eq!(
            error(b"a:  1\nb: '\x7f'\n"),
            "1:4 too many spaces after colon"
        );
        assert_eq!(
            error(b"a\n\xff"),
            "2:1 syntax error: file is not valid UTF-8 (syntax)"
        );
    }
}
