//! The command line, read as Python's argparse does: options can be shortened
//! and joined, and file names must all be in one place.

use crate::output::Format;
use crate::text;
use crate::unicode;

pub const HELP: &str = include_str!("help.txt");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Help,
    Stdin,
    ConfigFile,
    ConfigData,
    ListFiles,
    Format,
    Strict,
    NoWarnings,
    Version,
    Compat,
    NoCompat,
    Jobs,
    /// The file names. Not an option.
    Files,
}

/// All spellings, in the order in which argparse knows them.
const OPTIONS: &[(&[u8], Action)] = &[
    (b"-h", Action::Help),
    (b"--help", Action::Help),
    (b"-", Action::Stdin),
    (b"-c", Action::ConfigFile),
    (b"--config-file", Action::ConfigFile),
    (b"-d", Action::ConfigData),
    (b"--config-data", Action::ConfigData),
    (b"--list-files", Action::ListFiles),
    (b"-f", Action::Format),
    (b"--format", Action::Format),
    (b"-s", Action::Strict),
    (b"--strict", Action::Strict),
    (b"--no-warnings", Action::NoWarnings),
    (b"-v", Action::Version),
    (b"--version", Action::Version),
    (b"--compat", Action::Compat),
    (b"--no-compat", Action::NoCompat),
    (b"-j", Action::Jobs),
];

const FORMATS: [(&str, Option<Format>); 5] = [
    ("parsable", Some(Format::Parsable)),
    ("standard", Some(Format::Standard)),
    ("colored", Some(Format::Colored)),
    ("github", Some(Format::Github)),
    ("auto", None),
];

impl Action {
    fn name(self) -> String {
        if self == Action::Files {
            return "FILE_OR_DIR".to_string();
        }
        let names = OPTIONS.iter().filter(|(_, action)| *action == self);
        let names: Vec<_> = names
            .map(|(name, _)| String::from_utf8_lossy(name))
            .collect();
        names.join("/")
    }

    fn takes_value(self) -> bool {
        matches!(
            self,
            Action::ConfigFile | Action::ConfigData | Action::Format | Action::Jobs
        )
    }

    /// The option that can't be used together with this one.
    fn conflict(self) -> Option<Self> {
        match self {
            Action::Stdin => Some(Action::Files),
            Action::Files => Some(Action::Stdin),
            Action::ConfigFile => Some(Action::ConfigData),
            Action::ConfigData => Some(Action::ConfigFile),
            _ => None,
        }
    }

    fn error(self, problem: impl AsRef<[u8]>) -> Exit {
        let name = self.name();
        Exit::Usage([b"argument ", name.as_bytes(), b": ", problem.as_ref()].concat())
    }
}

/// Paths and other text are in Python's form.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub files: Vec<Vec<u8>>,
    pub stdin: bool,
    pub config_file: Option<Vec<u8>>,
    pub config_data: Option<Vec<u8>>,
    pub list_files: bool,
    /// `None` for `auto`.
    pub format: Option<Format>,
    pub strict: bool,
    pub no_warnings: bool,
    pub compat: Option<bool>,
    pub jobs: Option<usize>,
}

/// Why nothing is linted.
#[derive(Debug, PartialEq, Eq)]
pub enum Exit {
    Help,
    Version,
    /// The end of the message on stderr.
    Usage(Vec<u8>),
}

type Result<T> = std::result::Result<T, Exit>;

/// What an argument that looks like an option may mean.
#[derive(Clone, Debug)]
struct Match {
    action: Action,
    /// The full spelling.
    name: &'static [u8],
    /// Whether a `=` comes before the value.
    has_equals: bool,
    value: Option<Vec<u8>>,
}

enum Kind {
    Positional,
    Separator,
    /// No matches mean that the option is unknown.
    Option(Vec<Match>),
}

pub fn parse(args: &[Vec<u8>]) -> Result<Args> {
    let mut kinds = Vec::new();
    let mut after_separator = false;
    for arg in args {
        kinds.push(if after_separator {
            Kind::Positional
        } else if arg == b"--" {
            after_separator = true;
            Kind::Separator
        } else {
            classify(arg)
        });
    }
    let mut parser = Parser {
        args,
        kinds,
        result: Args::default(),
        seen: Vec::new(),
        has_files: false,
        unknown: Vec::new(),
    };
    parser.run()?;
    if !parser.seen.contains(&Action::Files) && !parser.seen.contains(&Action::Stdin) {
        let text = b"one of the arguments FILE_OR_DIR - is required";
        return Err(Exit::Usage(text.to_vec()));
    }
    if !parser.unknown.is_empty() {
        let unknown = parser.unknown.join(&b" "[..]);
        return Err(Exit::Usage(
            [b"unrecognized arguments: ", &unknown[..]].concat(),
        ));
    }
    Ok(parser.result)
}

fn split_value(arg: &[u8]) -> (&[u8], Option<&[u8]>) {
    match arg.iter().position(|&b| b == b'=') {
        Some(at) => (&arg[..at], Some(&arg[at + 1..])),
        None => (arg, None),
    }
}

fn find_option(name: &[u8]) -> Option<(&'static [u8], Action)> {
    OPTIONS.iter().find(|(n, _)| *n == name).copied()
}

fn classify(arg: &[u8]) -> Kind {
    if !arg.starts_with(b"-") {
        return Kind::Positional;
    }
    let (start, value) = split_value(arg);
    let exact = find_option(arg).map(|option| (option, None));
    let exact = exact.or_else(|| Some((find_option(start)?, Some(value?))));
    if let Some(((name, action), value)) = exact {
        return Kind::Option(vec![Match {
            action,
            name,
            has_equals: value.is_some(),
            value: value.map(<[u8]>::to_vec),
        }]);
    }

    let mut matches = Vec::new();
    for &(name, action) in OPTIONS {
        if arg[1] != b'-' && arg[..2] == *name {
            matches.push(Match {
                action,
                name,
                has_equals: false,
                value: Some(arg[2..].to_vec()),
            });
        } else if name.starts_with(start) {
            matches.push(Match {
                action,
                name,
                has_equals: value.is_some(),
                value: value.map(<[u8]>::to_vec),
            });
        }
    }
    // Shortened options that yamllint has keep their meaning.
    let is_new = |m: &Match| matches!(m.action, Action::Compat | Action::NoCompat | Action::Jobs);
    if !matches.iter().all(is_new) {
        matches.retain(|m| !is_new(m));
    }
    if matches.is_empty() && (is_negative_number(arg) || arg.contains(&b' ')) {
        return Kind::Positional;
    }
    Kind::Option(matches)
}

/// Starts with a number below 0.
fn is_negative_number(arg: &[u8]) -> bool {
    let number = arg[1..].strip_prefix(b".").unwrap_or(&arg[1..]);
    !number.is_empty() && unicode::digit(text::char_at(number, 0).0).is_some()
}

struct Parser<'a> {
    args: &'a [Vec<u8>],
    kinds: Vec<Kind>,
    result: Args,
    seen: Vec<Action>,
    /// Whether file names have been read. Later ones are unknown arguments.
    has_files: bool,
    unknown: Vec<Vec<u8>>,
}

impl Parser<'_> {
    fn run(&mut self) -> Result<()> {
        let mut at = 0;
        while at < self.args.len() {
            if let Kind::Option(matches) = &self.kinds[at] {
                let matches = matches.clone();
                at = self.option(at, matches)?;
                continue;
            }
            let rest = self.kinds[at..].iter();
            let count = rest.take_while(|k| !matches!(k, Kind::Option(_))).count();
            self.positionals(at, at + count)?;
            at += count;
        }
        Ok(())
    }

    fn positionals(&mut self, from: usize, to: usize) -> Result<()> {
        let mut values = self.args[from..to].to_vec();
        if self.has_files {
            self.unknown.extend(values);
            return Ok(());
        }
        self.has_files = true;
        let separator = self.kinds[from..to]
            .iter()
            .position(|k| matches!(k, Kind::Separator));
        if let Some(separator) = separator {
            values.remove(separator);
        }
        if !values.is_empty() {
            self.see(Action::Files)?;
        }
        self.result.files = values;
        Ok(())
    }

    /// Reads one argument with options, and the value after it if there is one.
    /// Returns where to go on.
    fn option(&mut self, at: usize, mut matches: Vec<Match>) -> Result<usize> {
        let arg = &self.args[at];
        if matches.len() > 1 {
            let names: Vec<&[u8]> = matches.iter().map(|m| m.name).collect();
            let names = names.join(&b", "[..]);
            let text = [
                b"ambiguous option: ",
                &arg[..],
                b" could match ",
                &names[..],
            ];
            return Err(Exit::Usage(text.concat()));
        }
        let Some(mut current) = matches.pop() else {
            self.unknown.push(arg.clone());
            return Ok(at + 1);
        };
        let mut end = at + 1;
        let mut found = Vec::new();
        loop {
            let action = current.action;
            let Some(value) = current.value else {
                if action.takes_value() {
                    if !matches!(self.kinds.get(end), Some(Kind::Positional)) {
                        return Err(action.error("expected one argument"));
                    }
                    found.push((action, self.args[end].clone()));
                    end += 1;
                } else {
                    found.push((action, Vec::new()));
                }
                break;
            };
            if action.takes_value() {
                found.push((action, value));
                break;
            }
            // More one-letter options may be joined to this one.
            let is_short = current.name.len() == 2;
            if !is_short || value.is_empty() || current.has_equals || value[0] == b'-' {
                let value = text::repr(&value);
                return Err(action.error([b"ignored explicit argument ", &value[..]].concat()));
            }
            found.push((action, Vec::new()));
            let Some((name, action)) = find_option(&[b'-', value[0]]) else {
                self.unknown.push([b"-", &value[..]].concat());
                break;
            };
            let rest = &value[1..];
            let after_equals = rest.strip_prefix(b"=");
            current = Match {
                action,
                name,
                has_equals: after_equals.is_some(),
                value: (!rest.is_empty()).then(|| after_equals.unwrap_or(rest).to_vec()),
            };
        }
        for (action, value) in found {
            self.act(action, value)?;
        }
        Ok(end)
    }

    fn see(&mut self, action: Action) -> Result<()> {
        self.seen.push(action);
        match action.conflict() {
            Some(other) if self.seen.contains(&other) => {
                Err(action.error(format!("not allowed with argument {}", other.name())))
            }
            _ => Ok(()),
        }
    }

    fn act(&mut self, action: Action, value: Vec<u8>) -> Result<()> {
        let mut format = None;
        let mut jobs = 0;
        if action == Action::Format {
            let named = FORMATS.iter().find(|(name, _)| name.as_bytes() == value);
            let Some(&(_, named)) = named else {
                let names: Vec<_> = FORMATS
                    .iter()
                    .map(|(name, _)| format!("'{name}'"))
                    .collect();
                let choices = format!(" (choose from {})", names.join(", "));
                let text = [
                    b"invalid choice: ",
                    &text::repr(&value)[..],
                    choices.as_bytes(),
                ];
                return Err(action.error(text.concat()));
            };
            format = named;
        } else if action == Action::Jobs {
            jobs = parse_jobs(&value)
                .ok_or_else(|| action.error("expected a whole number above 0"))?;
        }
        self.see(action)?;
        let args = &mut self.result;
        match action {
            Action::Help => return Err(Exit::Help),
            Action::Version => return Err(Exit::Version),
            Action::Stdin => args.stdin = true,
            Action::ConfigFile => args.config_file = Some(value),
            Action::ConfigData => args.config_data = Some(value),
            Action::ListFiles => args.list_files = true,
            Action::Format => args.format = format,
            Action::Strict => args.strict = true,
            Action::NoWarnings => args.no_warnings = true,
            Action::Compat => args.compat = Some(true),
            Action::NoCompat => args.compat = Some(false),
            Action::Jobs => args.jobs = Some(jobs),
            Action::Files => {}
        }
        Ok(())
    }
}

/// A number that is too large counts as the largest possible.
fn parse_jobs(value: &[u8]) -> Option<usize> {
    if value.is_empty() || !value.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let jobs = value.iter().fold(0usize, |n, b| {
        n.saturating_mul(10).saturating_add(usize::from(b - b'0'))
    });
    (jobs > 0).then_some(jobs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_line(line: &str) -> Result<Args> {
        let args: Vec<_> = line.split('|').map(|a| a.as_bytes().to_vec()).collect();
        parse(&args)
    }

    fn usage(line: &str) -> String {
        match parse_line(line) {
            Err(Exit::Usage(text)) => String::from_utf8(text).unwrap(),
            other => panic!("{line}: {other:?}"),
        }
    }

    #[test]
    fn accepted() {
        let args = parse_line("-sfparsable|--no|a|b").unwrap();
        assert!(args.strict && args.no_warnings);
        assert_eq!(args.format, Some(Format::Parsable));
        assert_eq!(args.files, [b"a", b"b"]);
        let args = parse_line("-c=x|--com|--no-c|-j|4|--|-s|--").unwrap();
        assert_eq!(args.config_file.as_deref(), Some(&b"x"[..]));
        assert_eq!((args.compat, args.jobs), (Some(false), Some(4)));
        assert_eq!(args.files, [&b"-s"[..], b"--"]);
        assert_eq!(parse_line("-5|-a b").unwrap().files, [&b"-5"[..], b"-a b"]);
        assert!(parse_line("-|-d|").unwrap().stdin);
        assert_eq!(parse_line("-sh|--bad"), Err(Exit::Help));
        assert_eq!(parse_line("--bad|--vers"), Err(Exit::Version));
        let huge = format!("-j{}|a", "9".repeat(50));
        assert_eq!(parse_line(&huge).unwrap().jobs, Some(usize::MAX));
    }

    #[test]
    fn errors() {
        for (line, error) in [
            ("-s", "one of the arguments FILE_OR_DIR - is required"),
            ("--", "one of the arguments FILE_OR_DIR - is required"),
            ("a|-", "argument -: not allowed with argument FILE_OR_DIR"),
            ("-|a", "argument FILE_OR_DIR: not allowed with argument -"),
            (
                "-cx|-dy|a",
                "argument -d/--config-data: not allowed with argument -c/--config-file",
            ),
            ("a|-c", "argument -c/--config-file: expected one argument"),
            (
                "-c|-s|a",
                "argument -c/--config-file: expected one argument",
            ),
            (
                "-s=x|a",
                "argument -s/--strict: ignored explicit argument 'x'",
            ),
            (
                "--strict=|a",
                "argument -s/--strict: ignored explicit argument ''",
            ),
            (
                "-fx|a",
                "argument -f/--format: invalid choice: 'x' (choose from 'parsable', 'standard', \
                 'colored', 'github', 'auto')",
            ),
            ("-j0|a", "argument -j: expected a whole number above 0"),
            ("a|-s|b|--x|-sy", "unrecognized arguments: b --x -y"),
            (
                "--co|x",
                "ambiguous option: --co could match --config-file, --config-data",
            ),
        ] {
            assert_eq!(usage(line), error, "{line}");
        }
    }
}
