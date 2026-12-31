//! For examples/inprocess.rs. The program doesn't use it, so it isn't in there.

use crate::args;
use crate::cli::{self, FileLinter};
use crate::config::Config;
use crate::files;
use crate::text;

/// Files in memory, and how to lint them.
pub struct Bench {
    config: Config,
    files: Vec<(Vec<u8>, Vec<u8>)>,
}

impl Bench {
    /// Takes the options of the program, but always prints as `-f parsable`.
    pub fn load(args: &[String]) -> Self {
        let args: Vec<Vec<u8>> = args.iter().map(|arg| arg.clone().into_bytes()).collect();
        let args = args::parse(&args).expect("valid options");
        let (mut config, _) = cli::load_config(&args).expect("a valid config");
        config.compat = args.compat.unwrap_or(config.compat);
        let mut files = Vec::new();
        cli::find_files(&args.files, &config, |path| {
            let data = files::read(&path).expect("readable files");
            files.push((text::from_os(path.as_os_str().as_encoded_bytes()), data));
        });
        Bench { config, files }
    }

    pub fn files(&self) -> usize {
        self.files.len()
    }

    pub fn bytes(&self) -> usize {
        self.files.iter().map(|(_, data)| data.len()).sum()
    }

    /// Lints every file once. Returns the length of the output.
    pub fn lint_all(&self) -> usize {
        let linter = FileLinter::new(&self.config, None, crate::output::Format::Parsable, false);
        let lint =
            |(name, data): &(Vec<u8>, Vec<u8>)| linter.lint(data.clone(), name, name).0.len();
        self.files.iter().map(lint).sum()
    }
}
