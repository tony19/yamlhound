//! The program: finds the config and the files, and prints the problems.

use std::collections::HashMap;
use std::env;
use std::ffi::OsString;
use std::io::{self, IsTerminal, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;

use crate::args::{self, Args, Exit, HELP};
use crate::config::{Config, Origin};
use crate::decode::Encoding;
use crate::files;
use crate::lint;
use crate::output::{self, Format};
use crate::rules::{Level, Problem};
use crate::text;

const EXIT_ERROR: u8 = 255;
const EXIT_USAGE: u8 = 2;

/// More threads than this never help.
const MAX_THREADS: usize = 256;

/// Output is written in pieces of about this size.
const BUFFER_SIZE: usize = 64 * 1024;

pub fn main() -> ExitCode {
    let args: Vec<Vec<u8>> = env::args_os()
        .skip(1)
        .map(|arg| text::from_os(arg.as_bytes()))
        .collect();
    let args = match args::parse(&args) {
        Ok(args) => args,
        Err(Exit::Help) => return print(HELP.as_bytes()),
        Err(Exit::Version) => {
            return print(concat!("yamlhound ", env!("CARGO_PKG_VERSION"), "\n").as_bytes());
        }
        Err(Exit::Usage(problem)) => {
            let usage = HELP.split("\n\n").next().unwrap_or_default();
            let start = format!("{usage}\nyamlhound: error: ");
            print_error(&[start.as_bytes(), &problem].concat());
            return ExitCode::from(EXIT_USAGE);
        }
    };
    let (mut config, encoding) = match load_config(&args) {
        Ok(result) => result,
        Err(message) => {
            print_error(&message);
            return ExitCode::from(EXIT_ERROR);
        }
    };
    config.compat = args.compat.unwrap_or(config.compat);
    run(&args, &config, encoding)
}

fn print(text: &[u8]) -> ExitCode {
    let mut stdout = Output::new();
    stdout.add(text);
    stdout.finish(ExitCode::SUCCESS)
}

fn print_error(message: &[u8]) {
    let mut out = Vec::new();
    text::push_message(&mut out, message);
    out.push(b'\n');
    // There is nowhere to report that this fails.
    let _ = io::stderr().write_all(&out);
}

/// Buffered stdout. After an error, such as a closed pipe, it writes nothing.
struct Output {
    buffer: Vec<u8>,
    failed: bool,
}

impl Output {
    fn new() -> Self {
        Output {
            buffer: Vec::new(),
            failed: false,
        }
    }

    fn add(&mut self, text: &[u8]) {
        self.buffer.extend(text);
        if self.buffer.len() >= BUFFER_SIZE {
            self.flush();
        }
    }

    fn flush(&mut self) {
        if !self.failed {
            let mut stdout = io::stdout().lock();
            let result = stdout.write_all(&self.buffer).and_then(|()| stdout.flush());
            self.failed = result.is_err();
        }
        self.buffer.clear();
    }

    fn finish(mut self, code: ExitCode) -> ExitCode {
        self.flush();
        if self.failed {
            ExitCode::from(EXIT_ERROR)
        } else {
            code
        }
    }
}

// Config

fn load_config(args: &Args) -> Result<(Config, Option<Encoding>), Vec<u8>> {
    let encoding = match env::var_os("YAMLLINT_FILE_ENCODING") {
        None => None,
        Some(name) => {
            let Some(encoding) = Encoding::from_name(name.as_bytes()) else {
                let name = text::from_os(name.as_bytes());
                let start = &b"unsupported YAMLLINT_FILE_ENCODING \""[..];
                return Err([start, &name, b"\""].concat());
            };
            print_error(b"YAMLLINT_FILE_ENCODING is meant for temporary workarounds");
            Some(encoding)
        }
    };
    let load = |origin| {
        let config = Config::load(origin, encoding).map_err(|e| e.0)?;
        Ok((config, encoding))
    };
    if let Some(data) = &args.config_data {
        if data.is_empty() || data.contains(&b':') {
            return load(Origin::Text(data));
        }
        return load(Origin::Text(&[b"extends: ", &data[..]].concat()));
    }
    if let Some(path) = &args.config_file {
        return load(Origin::File(&path_from_text(path)));
    }
    if let Some(path) = find_project_config() {
        return load(Origin::File(&path));
    }
    let path = user_config();
    if path.is_file() {
        return load(Origin::File(&path));
    }
    load(Origin::Text(b"extends: default"))
}

fn path_from_text(text: &[u8]) -> PathBuf {
    // An argument can always be a path.
    files::path_from_bytes(text::to_os(text).unwrap_or_default())
}

/// Looks in the current folder and the ones around it, up to the home folder.
fn find_project_config() -> Option<PathBuf> {
    let current = env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let home = normalize(&current.join(expand_home(b"~".to_vec())));
    let mut folder = normalize(&current);
    let mut path = PathBuf::from(".");
    loop {
        for name in [".yamllint", ".yamllint.yaml", ".yamllint.yml"] {
            let file = path.join(name);
            if file.is_file() {
                return Some(file);
            }
        }
        if folder == home || !folder.pop() {
            return None;
        }
        path.push("..");
    }
}

/// Removes `.` and `..` without looking at the disk, as Python's `abspath` does.
fn normalize(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                result.pop();
            }
            _ => result.push(component),
        }
    }
    result
}

fn user_config() -> PathBuf {
    if let Some(path) = env::var_os("YAMLLINT_CONFIG_FILE") {
        return expand_home(path.into_vec());
    }
    match env::var_os("XDG_CONFIG_HOME") {
        Some(folder) => Path::new(&folder).join("yamllint/config"),
        None => expand_home(b"~/.config/yamllint/config".to_vec()),
    }
}

/// Replaces a `~` at the start. Other users' folders (`~name`) aren't known.
fn expand_home(path: Vec<u8>) -> PathBuf {
    let Some(rest) = path.strip_prefix(b"~") else {
        return files::path_from_bytes(path);
    };
    if !rest.is_empty() && rest[0] != b'/' {
        return files::path_from_bytes(path);
    }
    let home = env::var_os("HOME").or_else(|| env::home_dir().map(OsString::from));
    let Some(home) = home else {
        return files::path_from_bytes(path);
    };
    let mut home = home.into_vec();
    while home.last() == Some(&b'/') {
        home.pop();
    }
    home.extend(rest);
    if home.is_empty() {
        home.push(b'/');
    }
    files::path_from_bytes(home)
}

// Linting

fn run(args: &Args, config: &Config, encoding: Option<Encoding>) -> ExitCode {
    let mut out = Output::new();
    let files = find_files(&args.files, config);
    if args.list_files {
        for file in files {
            let name = text::from_os(file.as_os_str().as_bytes());
            if !config.is_file_ignored(&name) {
                out.add(file.as_os_str().as_bytes());
                out.add(b"\n");
            }
        }
        return out.finish(ExitCode::SUCCESS);
    }

    let linter = FileLinter {
        config,
        encoding,
        format: args.format.unwrap_or_else(detect_format),
        no_warnings: args.no_warnings,
    };
    let jobs = args.jobs.unwrap_or(1).min(files.len()).min(MAX_THREADS);
    let mut highest = None;
    let mut add = |result: FileResult| match result {
        Ok((text, level)) => {
            out.add(&text);
            highest = highest.max(level);
            true
        }
        Err(message) => {
            out.flush();
            print_error(&message);
            false
        }
    };
    let mut is_complete = if jobs > 1 {
        lint_in_parallel(&linter, &files, jobs, &mut add)
    } else {
        files.iter().all(|file| add(linter.lint_file(file)))
    };
    if is_complete && args.stdin {
        is_complete = add(linter.lint_stdin());
    }
    if !is_complete {
        return out.finish(ExitCode::from(EXIT_ERROR));
    }
    out.finish(match highest {
        Some(Severity::Error) => ExitCode::from(1),
        Some(Severity::Warning) if args.strict => ExitCode::from(2),
        _ => ExitCode::SUCCESS,
    })
}

fn find_files(items: &[Vec<u8>], config: &Config) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for item in items {
        let path = path_from_text(item);
        if !path.is_dir() {
            files.push(path);
            continue;
        }
        files::walk(path, &mut |file| {
            let name = text::from_os(file.as_os_str().as_bytes());
            if config.is_yaml_file(&name) && !config.is_file_ignored(&name) {
                files.push(file);
            }
        });
    }
    files
}

fn detect_format() -> Format {
    if env::var_os("GITHUB_ACTIONS").is_some() && env::var_os("GITHUB_WORKFLOW").is_some() {
        Format::Github
    } else if io::stdout().is_terminal() {
        Format::Colored
    } else {
        Format::Standard
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Severity {
    Warning,
    Error,
}

/// The output for a file and its worst problem, or a message that ends the
/// program.
type FileResult = Result<(Vec<u8>, Option<Severity>), Vec<u8>>;

struct FileLinter<'a> {
    config: &'a Config,
    encoding: Option<Encoding>,
    format: Format,
    no_warnings: bool,
}

impl FileLinter<'_> {
    fn lint_file(&self, file: &Path) -> FileResult {
        let name = text::from_os(file.as_os_str().as_bytes());
        let path = name.strip_prefix(b"./").unwrap_or(&name);
        if self.config.is_file_ignored(path) {
            files::check_readable(file)?;
            return Ok((Vec::new(), None));
        }
        Ok(self.lint(files::read(file)?, path, &name))
    }

    fn lint_stdin(&self) -> FileResult {
        if self.config.is_file_ignored(b"") {
            return Ok((Vec::new(), None));
        }
        Ok(self.lint(files::read_stdin()?, b"", b"stdin"))
    }

    fn lint(&self, data: Vec<u8>, path: &[u8], name: &[u8]) -> (Vec<u8>, Option<Severity>) {
        let problems = lint::lint(data, self.encoding, self.config, path);
        let severity = |problem: &Problem| match problem.level {
            Level::Warning => Severity::Warning,
            Level::Error => Severity::Error,
        };
        let highest = problems.iter().map(severity).max();
        let is_shown = |problem: &&Problem| !self.no_warnings || problem.level == Level::Error;
        let shown: Vec<&Problem> = problems.iter().filter(is_shown).collect();
        let mut out = Vec::new();
        output::write(&mut out, self.format, name, &shown);
        (out, highest)
    }
}

/// Lints with several threads, and hands over the results in the order of the
/// files. Stops when `add` returns false, and then returns false.
fn lint_in_parallel(
    linter: &FileLinter,
    files: &[PathBuf],
    jobs: usize,
    add: &mut impl FnMut(FileResult) -> bool,
) -> bool {
    let next = AtomicUsize::new(0);
    let work = |results: mpsc::Sender<(usize, FileResult)>| {
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(file) = files.get(index) else { return };
            // Nobody listens any more after an error.
            if results.send((index, linter.lint_file(file))).is_err() {
                return;
            }
        }
    };
    thread::scope(|scope| {
        let (sender, results) = mpsc::channel();
        for _ in 0..jobs {
            let sender = sender.clone();
            // If there can't be more threads, go on with fewer.
            if thread::Builder::new()
                .spawn_scoped(scope, || work(sender))
                .is_err()
            {
                break;
            }
        }
        drop(sender);

        let mut early = HashMap::new();
        for (index, file) in files.iter().enumerate() {
            let result = loop {
                if let Some(result) = early.remove(&index) {
                    break result;
                }
                match results.recv() {
                    Ok((index, result)) => early.insert(index, result),
                    // There are no threads at all.
                    Err(_) => break linter.lint_file(file),
                };
            };
            if !add(result) {
                return false;
            }
        }
        true
    })
}
