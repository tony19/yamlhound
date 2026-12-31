//! A linter for YAML files: yamllint's rules on a port of PyYAML's scanner.
//! docs/notes/design.md explains how it works.

mod args;
#[doc(hidden)]
pub mod bench;
pub mod cli;
mod config;
mod decode;
mod files;
mod lint;
mod output;
mod parser;
mod pathspec;
mod pattern;
mod resolver;
mod rules;
mod scalar;
mod scanner;
mod search;
mod steps;
mod text;
mod token;
mod unicode;
