//! The program: finds the config and the files, and prints the problems.

use std::collections::HashMap;
use std::env;
use std::ffi::OsString;
use std::io::{self, IsTerminal, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};
use std::process::{self, ExitCode};
use std::sync::{Mutex, mpsc};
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
    write_stdout(text);
    ExitCode::SUCCESS
}

fn print_error(message: &[u8]) {
    let mut out = Vec::new();
    text::push_message(&mut out, message);
    out.push(b'\n');
    // There is nowhere to report that this fails.
    let _ = io::stderr().write_all(&out);
}

/// Ends the program at once, even if other threads are still busy.
fn stop() -> ! {
    process::exit(EXIT_ERROR.into())
}

/// Writes everything with one system call, if the system can. If it fails, the
/// program ends: nobody would see the rest.
fn write_stdout(text: &[u8]) {
    let mut stdout = io::stdout().lock();
    let result = stdout.write_all(text).and_then(|()| stdout.flush());
    if let Err(e) = result {
        if e.kind() != io::ErrorKind::BrokenPipe {
            print_error(&files::error_message(&e, None));
        }
        stop();
    }
}

// Config

pub fn load_config(args: &Args) -> Result<(Config, Option<Encoding>), Vec<u8>> {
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
    let path = user_config()?;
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

fn user_config() -> Result<PathBuf, Vec<u8>> {
    if let Some(path) = env::var_os("YAMLLINT_CONFIG_FILE") {
        let path = path.into_vec();
        let start = path.split(|&b| b == b'/').next().unwrap_or_default();
        if start.starts_with(b"~") && start != b"~" {
            let end = b" in YAMLLINT_CONFIG_FILE is not supported";
            return Err([&text::from_os(start), &end[..]].concat());
        }
        return Ok(expand_home(path));
    }
    Ok(match env::var_os("XDG_CONFIG_HOME") {
        Some(folder) => Path::new(&folder).join("yamllint/config"),
        None => expand_home(b"~/.config/yamllint/config".to_vec()),
    })
}

/// Replaces a `~` at the start.
fn expand_home(path: Vec<u8>) -> PathBuf {
    let Some(rest) = path.strip_prefix(b"~") else {
        return files::path_from_bytes(path);
    };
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
    if args.list_files {
        let mut out = Vec::new();
        find_files(&args.files, config, |file| {
            let path = file.as_os_str().as_bytes();
            if !config.is_file_ignored(&text::from_os(path)) {
                out.extend(path);
                out.push(b'\n');
            }
        });
        write_stdout(&out);
        return ExitCode::SUCCESS;
    }

    let format = args.format.unwrap_or_else(detect_format);
    let linter = FileLinter::new(config, encoding, format, args.no_warnings);
    let jobs = args.jobs.unwrap_or(1).min(MAX_THREADS);
    let mut highest = None;
    let mut show = |result: FileResult| match result {
        Ok((text, level)) => {
            write_stdout(&text);
            highest = highest.max(level);
        }
        Err(message) => {
            print_error(&message);
            stop();
        }
    };
    if jobs > 1 {
        lint_in_parallel(&linter, &args.files, jobs, &mut show);
    } else {
        let mut files = Vec::new();
        find_files(&args.files, config, |file| files.push(file));
        for file in &files {
            show(linter.lint_file(file));
        }
    }
    if args.stdin {
        show(linter.lint_stdin());
    }
    match highest {
        Some(Severity::Error) => ExitCode::from(1),
        Some(Severity::Warning) if args.strict => ExitCode::from(2),
        _ => ExitCode::SUCCESS,
    }
}

pub fn find_files(items: &[Vec<u8>], config: &Config, mut found: impl FnMut(PathBuf)) {
    for item in items {
        let path = path_from_text(item);
        if !path.is_dir() {
            found(path);
            continue;
        }
        files::walk(path, &mut |file| {
            let name = text::from_os(file.as_os_str().as_bytes());
            if config.is_yaml_file(&name) && !config.is_file_ignored(&name) {
                found(file);
            }
        });
    }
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
pub enum Severity {
    Warning,
    Error,
}

/// The output for a file and its worst problem, or a message that ends the
/// program.
type FileResult = Result<(Vec<u8>, Option<Severity>), Vec<u8>>;

pub struct FileLinter<'a> {
    config: &'a Config,
    encoding: Option<Encoding>,
    format: Format,
    no_warnings: bool,
}

impl<'a> FileLinter<'a> {
    pub fn new(
        config: &'a Config,
        encoding: Option<Encoding>,
        format: Format,
        no_warnings: bool,
    ) -> Self {
        FileLinter {
            config,
            encoding,
            format,
            no_warnings,
        }
    }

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

    pub fn lint(&self, data: Vec<u8>, path: &[u8], name: &[u8]) -> (Vec<u8>, Option<Severity>) {
        let problems = lint::lint(data, self.encoding, self.config, path);
        let severity = |problem: &Problem| match problem.level {
            Level::Warning => Severity::Warning,
            Level::Error => Severity::Error,
        };
        let highest = problems.list.iter().map(severity).max();
        let is_shown = |problem: &&Problem| !self.no_warnings || problem.level == Level::Error;
        let shown: Vec<_> = problems.list.iter().filter(is_shown).collect();
        let mut out = Vec::new();
        output::write(&mut out, self.format, name, &problems, &shown);
        (out, highest)
    }
}

/// Lints with several threads, which start while this one still looks for files.
/// Shows the results in the order of the files.
fn lint_in_parallel(
    linter: &FileLinter,
    items: &[Vec<u8>],
    jobs: usize,
    show: &mut impl FnMut(FileResult),
) {
    let (file_sender, files) = mpsc::channel::<(usize, PathBuf)>();
    let files = Mutex::new(files);
    let work = |results: mpsc::Sender<(usize, FileResult)>| {
        loop {
            // The lock must not be held while linting.
            let next = files.lock().map(|files| files.recv());
            let Ok(Ok((index, file))) = next else { return };
            if results.send((index, linter.lint_file(&file))).is_err() {
                return;
            }
        }
    };
    thread::scope(|scope| {
        let (sender, results) = mpsc::channel();
        let mut threads = 0;
        let mut may_start = true;
        let mut count = 0;
        find_files(items, linter.config, |file| {
            // The receiver exists until the end.
            let _ = file_sender.send((count, file));
            count += 1;
            if may_start && threads < jobs {
                let sender = sender.clone();
                let thread = thread::Builder::new().spawn_scoped(scope, || work(sender));
                // If there can't be more threads, go on with fewer.
                may_start = thread.is_ok();
                threads += usize::from(may_start);
            }
        });
        drop(file_sender);
        if threads == 0 {
            work(sender);
        } else {
            drop(sender);
        }

        let mut early = HashMap::new();
        for index in 0..count {
            let result = loop {
                if let Some(result) = early.remove(&index) {
                    break result;
                }
                match results.recv() {
                    Ok((index, result)) => early.insert(index, result),
                    Err(_) => return,
                };
            };
            show(result);
        }
    });
}
