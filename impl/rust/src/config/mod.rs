//! Config files: finding out which rules to use, and how.
//!
//! The order of the checks decides which error is reported (D31), and shared
//! values are changed in place, so this follows yamllint step by step.

mod number;
mod value;

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use crate::decode::{self, Encoding};
use crate::files;
use crate::pathspec::PathSpec;
use crate::pattern::Pattern;
use crate::rules::{self, Level, Options, PATTERN_OPTIONS, RuleId};
use crate::text;
use value::{Data, Dict, Id, LoadError, Values};

const DEFAULT: &[u8] = include_bytes!("../conf/default.yaml");
const RELAXED: &[u8] = include_bytes!("../conf/relaxed.yaml");

/// As many files as can extend each other (D24).
const MAX_FILES: usize = 490;

/// A message for stderr.
#[derive(Debug, PartialEq, Eq)]
pub struct ConfigError(pub Vec<u8>);

type Result<T> = std::result::Result<T, ConfigError>;

/// An error whose text goes after `invalid config: `.
fn invalid<T>(text: impl AsRef<[u8]>) -> Result<T> {
    Err(ConfigError([b"invalid config: ", text.as_ref()].concat()))
}

fn invalid_value<T>() -> Result<T> {
    invalid("a value is not valid")
}

#[derive(Debug)]
pub struct Rule {
    pub id: RuleId,
    pub level: Level,
    pub options: Options,
    ignore: Option<PathSpec>,
}

#[derive(Debug)]
pub struct Config {
    /// In the order of the config, which is also the order of their problems.
    pub rules: Vec<Rule>,
    pub compat: bool,
    ignore: PathSpec,
    yaml_files: PathSpec,
}

/// Where a config comes from.
pub enum Origin<'a> {
    /// Text in Python's form.
    Text(&'a [u8]),
    File(&'a Path),
}

impl Config {
    pub fn load(origin: Origin, encoding: Option<Encoding>) -> Result<Self> {
        let mut loader = Loader {
            values: Values::default(),
            encoding,
            files: 0,
            compiled: HashMap::new(),
        };
        let layer = match origin {
            Origin::Text(text) => loader.layer(|_| Ok(text.to_vec())),
            Origin::File(path) => loader.layer(|loader| loader.read(path)),
        }?;
        loader.finish(layer)
    }

    /// Paths are in Python's form.
    pub fn is_file_ignored(&self, path: &[u8]) -> bool {
        self.ignore.matches(path)
    }

    pub fn is_yaml_file(&self, path: &[u8]) -> bool {
        let name = path.rsplit(|&b| b == b'/').next().unwrap_or(path);
        self.yaml_files.matches(name)
    }

    pub fn rules_for<'a>(&'a self, path: &'a [u8]) -> impl Iterator<Item = &'a Rule> {
        let is_ignored = |rule: &Rule| rule.ignore.as_ref().is_some_and(|i| i.matches(path));
        self.rules.iter().filter(move |rule| !is_ignored(rule))
    }
}

/// One config file, with those that it extends merged in.
struct Layer {
    /// A mapping from names to `false` or a mapping.
    rules: Id,
    ignore: Option<PathSpec>,
    yaml_files: Option<PathSpec>,
    locale: Option<Vec<u8>>,
    compat: Option<bool>,
}

struct Loader {
    values: Values,
    encoding: Option<Encoding>,
    files: usize,
    compiled: HashMap<Vec<u8>, Pattern>,
}

impl Loader {
    fn read(&self, path: &Path) -> Result<Vec<u8>> {
        match files::read(path) {
            Ok(data) => self.decode(data),
            Err(message) => invalid(message),
        }
    }

    fn decode(&self, data: Vec<u8>) -> Result<Vec<u8>> {
        decode::decode(data, self.encoding)
            .or_else(|e| invalid(format!("file is not valid {}", e.name)))
    }

    /// Reads a file that a config names.
    fn read_named(&self, name: &[u8]) -> Result<Vec<u8>> {
        match text::to_os(name) {
            Some(path) => self.read(&files::path_from_bytes(path)),
            None => invalid_value(),
        }
    }

    fn load_yaml(&mut self, mut text: Vec<u8>) -> Result<Id> {
        text.push(0);
        value::load(&text, &mut self.values).or_else(|e| match e {
            LoadError::Syntax(e) => {
                let place = format!("syntax error at {}:{}: ", e.line + 1, e.col + 1);
                invalid([place.as_bytes(), &e.problem].concat())
            }
            LoadError::Forbidden(c) => invalid(format!("unacceptable character #x{c:04x}")),
            LoadError::NestedTooDeeply => invalid("nested too deeply"),
            LoadError::MergedTooDeeply => invalid("merged too deeply"),
            LoadError::InvalidValue => invalid_value(),
        })
    }

    fn layer(&mut self, read: impl FnOnce(&Self) -> Result<Vec<u8>>) -> Result<Layer> {
        self.files += 1;
        if self.files > MAX_FILES {
            return invalid("too many extends");
        }
        let text = read(self)?;
        let conf = self.load_yaml(text)?;
        let Some(conf) = self.values.dict(conf).cloned() else {
            return invalid("not a mapping");
        };
        let layer = self.parse(&conf)?;
        self.validate(layer.rules)?;
        Ok(layer)
    }

    fn parse(&mut self, conf: &Dict) -> Result<Layer> {
        let rules = match conf.get(b"rules") {
            Some(rules) => rules,
            None => self.values.add(Data::Dict(Dict::default())),
        };
        let Some(own_rules) = self.values.dict(rules).cloned() else {
            return invalid("rules should be a mapping");
        };
        for (i, (_, value)) in own_rules.entries.iter().enumerate() {
            let data = match self.values.str(*value) {
                Some(b"enable") => Data::Dict(Dict::default()),
                Some(b"disable") => Data::Bool(false),
                _ => continue,
            };
            let value = self.values.add(data);
            if let Some(rules) = self.values.dict_mut(rules) {
                rules.entries[i].1 = value;
            }
        }
        let mut layer = Layer {
            rules,
            ignore: None,
            yaml_files: None,
            locale: None,
            compat: None,
        };

        if let Some(name) = conf.get(b"extends") {
            let Some(name) = self.values.str(name).map(<[u8]>::to_vec) else {
                return invalid("extends should be a string");
            };
            let base = self.layer(|loader| match name.as_slice() {
                b"default" => loader.decode(DEFAULT.to_vec()),
                b"relaxed" => loader.decode(RELAXED.to_vec()),
                _ => loader.read_named(&name),
            })?;
            self.extend(&mut layer, base);
        }

        match (conf.get(b"ignore"), conf.get(b"ignore-from-file")) {
            (Some(_), Some(_)) => {
                return invalid("ignore and ignore-from-file keys cannot be used together");
            }
            (None, Some(names)) => {
                let Some(names) = self.string_or_strings(names) else {
                    return invalid(
                        "ignore-from-file should contain filename(s), either as a list or string",
                    );
                };
                layer.ignore = Some(self.patterns_from_files(&names)?);
            }
            (Some(patterns), None) => layer.ignore = Some(self.ignore_patterns(patterns)?),
            (None, None) => {}
        }
        if let Some(patterns) = conf.get(b"yaml-files") {
            let Some(patterns) = self.values.strings(patterns) else {
                return invalid("yaml-files should be a list of file patterns");
            };
            layer.yaml_files = Some(path_spec(patterns)?);
        }
        if let Some(locale) = conf.get(b"locale") {
            let Some(locale) = self.values.str(locale) else {
                return invalid("locale should be a string");
            };
            layer.locale = Some(locale.to_vec());
        }
        if let Some(compat) = conf.get(b"compat") {
            let &Data::Bool(compat) = self.values.get(compat) else {
                return invalid("compat should be true or false");
            };
            layer.compat = Some(compat);
        }
        Ok(layer)
    }

    /// Changes the rules of the base file and uses them.
    fn extend(&mut self, layer: &mut Layer, base: Layer) {
        let own_rules = self.values.dict(layer.rules).cloned().unwrap_or_default();
        for (name, value) in own_rules.entries {
            let base_rules = self.values.dict(base.rules);
            let base_value = name
                .as_ref()
                .and_then(|name| base_rules?.get(name))
                .filter(|&value| self.values.dict(value).is_some());
            let own_options = self.values.dict(value).cloned();
            if let (Some(base_value), Some(options)) = (base_value, own_options) {
                if let Some(base_options) = self.values.dict_mut(base_value) {
                    for (option, value) in options.entries {
                        base_options.set(option, value);
                    }
                }
            } else if let Some(rules) = self.values.dict_mut(base.rules) {
                rules.set(name, value);
            }
        }
        layer.rules = base.rules;
        layer.ignore = base.ignore;
        layer.compat = base.compat;
    }

    fn string_or_strings(&self, id: Id) -> Option<Vec<Vec<u8>>> {
        if let Some(text) = self.values.str(id) {
            return Some(vec![text.to_vec()]);
        }
        let strings = self.values.strings(id)?;
        Some(strings.into_iter().map(<[u8]>::to_vec).collect())
    }

    fn patterns_from_files(&self, names: &[Vec<u8>]) -> Result<PathSpec> {
        let texts = names.iter().map(|name| self.read_named(name));
        let texts = texts.collect::<Result<Vec<_>>>()?;
        path_spec(texts.iter().flat_map(|text| text::split_lines(text)))
    }

    fn ignore_patterns(&self, id: Id) -> Result<PathSpec> {
        if let Some(text) = self.values.str(id) {
            return path_spec(text::split_lines(text));
        }
        match self.values.strings(id) {
            Some(lines) => path_spec(lines),
            None => invalid("ignore should contain file patterns"),
        }
    }

    // Rules

    fn validate(&mut self, rules: Id) -> Result<()> {
        let entries = self.rule_entries(rules);
        for (name, value) in &entries {
            let Some(name) = name else {
                return invalid("rule names should be strings");
            };
            let Some(rule) = RuleId::from_name(name) else {
                return invalid([b"no such rule: \"", name.as_slice(), b"\""].concat());
            };
            if !matches!(self.values.get(*value), Data::Bool(false)) {
                self.validate_rule(rule, *value)?;
            }
        }
        for (rule, option) in PATTERN_OPTIONS {
            for pattern in self.patterns(&entries, rule, option) {
                if self.compiled.contains_key(&pattern) {
                    continue;
                }
                match Pattern::new(&pattern) {
                    Ok(compiled) => self.compiled.insert(pattern, compiled),
                    Err(_) => {
                        return invalid(rules::unsupported_pattern(rule, option, &pattern));
                    }
                };
            }
        }
        Ok(())
    }

    fn rule_entries(&self, rules: Id) -> Vec<(Option<Vec<u8>>, Id)> {
        let rules = self.values.dict(rules);
        rules.map_or(Vec::new(), |rules| rules.entries.clone())
    }

    fn patterns(
        &self,
        entries: &[(Option<Vec<u8>>, Id)],
        rule: RuleId,
        option: &str,
    ) -> Vec<Vec<u8>> {
        let is_rule = |name: &Option<Vec<u8>>| name.as_deref() == Some(rule.name().as_bytes());
        let options = entries.iter().find(|(name, _)| is_rule(name));
        options
            .and_then(|&(_, value)| self.values.dict(value)?.get(option.as_bytes()))
            .and_then(|patterns| self.values.strings(patterns))
            .map_or(Vec::new(), |patterns| {
                patterns.into_iter().map(<[u8]>::to_vec).collect()
            })
    }

    fn validate_rule(&mut self, rule: RuleId, id: Id) -> Result<()> {
        let name = rule.name();
        let Some(conf) = self.values.dict(id).cloned() else {
            return invalid(format!(
                "rule \"{name}\": should be either \"enable\", \"disable\" or a mapping"
            ));
        };
        if conf.entries.iter().any(|(key, _)| key.is_none()) {
            return invalid("option names should be strings");
        }

        let not_a_spec = |id: &Id| !matches!(self.values.get(*id), Data::Spec(_));
        let mut new_ignore = None;
        if let Some(names) = conf.get(b"ignore-from-file").filter(not_a_spec) {
            let Some(names) = self.string_or_strings(names) else {
                return invalid(
                    "ignore-from-file should contain valid filename(s), \
                     either as a list or string",
                );
            };
            new_ignore = Some(self.patterns_from_files(&names)?);
        } else if let Some(patterns) = conf.get(b"ignore").filter(not_a_spec) {
            new_ignore = Some(self.ignore_patterns(patterns)?);
        }
        if let Some(spec) = new_ignore {
            self.set_option(id, "ignore", Data::Spec(Rc::new(spec)));
        }

        match conf.get(b"level").map(|level| self.values.str(level)) {
            None => self.set_option(id, "level", Data::Str(b"error".to_vec())),
            Some(Some(b"error" | b"warning")) => {}
            Some(_) => return invalid("level should be \"error\" or \"warning\""),
        }

        for (option, value) in &conf.entries {
            let option = option.as_deref().unwrap_or_default();
            if !matches!(option, b"ignore" | b"ignore-from-file" | b"level")
                && let Err(message) = rules::validate(rule, option, &self.option_value(*value))
            {
                return invalid(message);
            }
        }
        for (option, default) in rules::defaults(rule) {
            if conf.get(option.as_bytes()).is_none() {
                let default = self.data(default);
                self.set_option(id, option, default);
            }
        }
        if rule == RuleId::QuotedStrings {
            self.check_quoted_strings(id)?;
        }
        Ok(())
    }

    fn check_quoted_strings(&self, id: Id) -> Result<()> {
        let get = |option: &str| {
            let value = self.values.dict(id)?.get(option.as_bytes())?;
            Some(self.values.get(value))
        };
        let has = |option| matches!(get(option), Some(Data::List(items)) if !items.is_empty());
        let (required, other) = match get("required") {
            Some(Data::Bool(true)) if has("extra-allowed") => ("true", "extra-allowed"),
            Some(Data::Bool(true)) if has("extra-required") => ("true", "extra-required"),
            Some(Data::Bool(false)) if has("extra-allowed") => ("false", "extra-allowed"),
            _ => return Ok(()),
        };
        invalid(format!(
            "quoted-strings: cannot use both \"required: {required}\" and \"{other}\""
        ))
    }

    fn set_option(&mut self, rule: Id, option: &str, data: Data) {
        let value = self.values.add(data);
        if let Some(conf) = self.values.dict_mut(rule) {
            conf.set(Some(option.as_bytes().to_vec()), value);
        }
    }

    /// Lists in lists don't matter for any option.
    fn option_value(&self, id: Id) -> rules::Value {
        match self.values.get(id) {
            Data::List(items) => {
                let items = items.iter().map(|&item| self.scalar_value(item));
                rules::Value::List(items.collect())
            }
            _ => self.scalar_value(id),
        }
    }

    fn scalar_value(&self, id: Id) -> rules::Value {
        match self.values.get(id) {
            Data::Bool(b) => rules::Value::Bool(*b),
            Data::Int(n) => rules::Value::Int(*n),
            Data::Float(x) => rules::Value::Float(*x),
            Data::Str(text) => rules::Value::Str(text.clone()),
            _ => rules::Value::Other,
        }
    }

    fn data(&mut self, value: rules::Value) -> Data {
        match value {
            rules::Value::Bool(b) => Data::Bool(b),
            rules::Value::Int(n) => Data::Int(n),
            rules::Value::Float(x) => Data::Float(x),
            rules::Value::Str(text) => Data::Str(text),
            rules::Value::Other => Data::Other,
            rules::Value::List(items) => {
                let mut ids = Vec::new();
                for item in items {
                    let item = self.data(item);
                    ids.push(self.values.add(item));
                }
                Data::List(ids)
            }
        }
    }

    /// Turns the values into what the linter uses.
    fn finish(self, layer: Layer) -> Result<Config> {
        let mut rules = Vec::new();
        for (name, value) in self.rule_entries(layer.rules) {
            let id = name.and_then(|name| RuleId::from_name(&name));
            let (Some(id), Some(conf)) = (id, self.values.dict(value)) else {
                continue;
            };
            let get = |option: &str| conf.get(option.as_bytes());
            let value = |option: &str| {
                get(option).map_or(rules::Value::Other, |value| self.option_value(value))
            };
            let options = Options::new(id, value, &self.compiled);
            let level = get("level").and_then(|level| self.values.str(level));
            let ignore = get("ignore").map(|spec| self.values.get(spec));
            rules.push(Rule {
                id,
                level: match level {
                    Some(b"warning") => Level::Warning,
                    _ => Level::Error,
                },
                options,
                ignore: match ignore {
                    Some(Data::Spec(spec)) => Some(PathSpec::clone(spec)),
                    _ => None,
                },
            });
        }

        if let Some(locale) = layer.locale
            && locale != b"C"
            && locale != b"POSIX"
            && rules.iter().any(|rule| rule.id == RuleId::KeyOrdering)
        {
            return invalid([b"unsupported locale \"", locale.as_slice(), b"\""].concat());
        }
        let yaml_files = match layer.yaml_files {
            Some(yaml_files) => yaml_files,
            None => path_spec([&b"*.yaml"[..], b"*.yml", b".yamllint"])?,
        };
        Ok(Config {
            rules,
            compat: layer.compat.unwrap_or(false),
            ignore: layer.ignore.unwrap_or_default(),
            yaml_files,
        })
    }
}

fn path_spec<'a>(lines: impl IntoIterator<Item = &'a [u8]>) -> Result<PathSpec> {
    PathSpec::new(lines).or_else(|line| invalid([b"invalid file pattern \"", line, b"\""].concat()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(text: &str) -> std::result::Result<Config, String> {
        Config::load(Origin::Text(text.as_bytes()), None)
            .map_err(|e| String::from_utf8(e.0).unwrap())
    }

    #[track_caller]
    fn check_error(text: &str, expected: &str) {
        let error = load(text).map(|_| ()).unwrap_err();
        assert_eq!(error, format!("invalid config: {expected}"), "{text}");
    }

    #[test]
    fn extends_default() {
        let config =
            load("extends: default\nrules: {braces: {forbid: true}, colons: disable}").unwrap();
        let ids: Vec<_> = config.rules.iter().map(|r| r.id.name()).collect();
        assert_eq!(ids[..3], ["anchors", "braces", "brackets"]);
        assert!(!ids.contains(&"colons"));
        let braces = format!("{:?}", config.rules[1].options);
        assert!(braces.contains("forbid: Yes"), "{braces}");
    }

    #[test]
    fn shared_options() {
        let error = "unknown option \"max-spaces-before\" for rule \"hyphens\"";
        check_error("rules: {colons: &a {}, hyphens: *a}", error);
        assert!(load("rules: {hyphens: &a {}, colons: *a}").is_ok());
        assert!(load("rules: {<<: {colons: enable}, hyphens: enable}").is_ok());
    }

    #[test]
    fn errors() {
        for (text, error) in [
            ("", "not a mapping"),
            (
                "a: b: c",
                "syntax error at 1:5: mapping values are not allowed here",
            ),
            ("a: *b", "syntax error at 1:4: found undefined alias 'b'"),
            (
                "a: !x y",
                "syntax error at 1:4: could not determine a constructor for the tag '!x'",
            ),
            ("a: 2020-13-45", "a value is not valid"),
            ("? [a]\n: b", "syntax error at 1:3: found unhashable key"),
            (
                "a\n--- b",
                "syntax error at 2:1: but found another document",
            ),
            ("rules: 1", "rules should be a mapping"),
            ("rules: {a: enable}", "no such rule: \"a\""),
            ("rules: {1: enable}", "rule names should be strings"),
            (
                "rules: {colons: 1}",
                "rule \"colons\": should be either \"enable\", \"disable\" or a mapping",
            ),
            ("rules: {colons: {1: 1}}", "option names should be strings"),
            (
                "rules: {colons: {level: x}}",
                "level should be \"error\" or \"warning\"",
            ),
            (
                "rules: {line-length: {max: x}}",
                "option \"max\" of \"line-length\" should be int",
            ),
            (
                "rules: {braces: {forbid: 1}}",
                "option \"forbid\" of \"braces\" should be in (<class 'bool'>, 'non-empty')",
            ),
            (
                "rules: {key-ordering: {ignored-keys: [1]}}",
                "option \"ignored-keys\" of \"key-ordering\" should only contain values in [<class 'str'>]",
            ),
            (
                "rules: {key-ordering: {ignored-keys: ['(?i)a']}}",
                "option \"ignored-keys\" of \"key-ordering\": unsupported regular expression \"(?i)a\"",
            ),
            (
                "rules: {quoted-strings: {extra-allowed: [a]}}",
                "quoted-strings: cannot use both \"required: true\" and \"extra-allowed\"",
            ),
            ("extends: [a]", "extends should be a string"),
            (
                "extends: /no/file",
                "[Errno 2] No such file or directory: '/no/file'",
            ),
            ("ignore: '!'", "invalid file pattern \"!\""),
            ("compat: 1", "compat should be true or false"),
            (
                "locale: x\nrules: {key-ordering: enable}",
                "unsupported locale \"x\"",
            ),
        ] {
            check_error(text, error);
        }
        let deep = "a: ".to_string() + &"[".repeat(491) + &"]".repeat(491);
        check_error(&deep, "nested too deeply");
    }

    /// `&a0 {}`, and then mappings that each merge the one before.
    fn chain(length: usize, last: &str) -> String {
        let links = (1..=length).map(|i| format!("  - &a{i} {{k{i}: x, <<: *a{}}}\n", i - 1));
        let links: String = links.collect();
        format!("x:\n  - &a0 {{}}\n{links}{last}rules: {{}}\n")
    }

    #[test]
    fn merge_depth() {
        assert!(load(&chain(490, "")).is_ok());
        assert!(load(&chain(489, "<<: *a489\n")).is_ok());
        for (length, last) in [
            (491, ""),
            (490, "<<: *a490\n"),
            (490, "<<: [{}, *a490]\n"),
            (100_000, ""),
            // Merged from the end, before the others are.
            (100_000, "<<: *a100000\n"),
        ] {
            check_error(&chain(length, last), "merged too deeply");
        }
        check_error("&a {<<: *a, rules: {}}", "merged too deeply");
        check_error(
            "x: &a {y: &b {<<: *a}, <<: *b}\nrules: {}",
            "merged too deeply",
        );
        // Of two merge keys, the first doesn't count.
        assert!(load("&a {<<: *a, <<: {}, rules: {}}").is_ok());
        assert!(load("{<<: [], rules: {}}").is_ok());
    }

    #[test]
    fn patterns_are_compiled_once() {
        let mut loader = Loader {
            values: Values::default(),
            encoding: None,
            files: 0,
            compiled: HashMap::new(),
        };
        let text = "rules: {key-ordering: {ignored-keys: [a, b, a]}, \
                    quoted-strings: {required: false, extra-required: [b, c]}}";
        let layer = loader.layer(|_| Ok(text.as_bytes().to_vec())).ok().unwrap();
        assert_eq!(loader.compiled.len(), 3);
        let config = loader.finish(layer).unwrap();
        assert!(
            format!("{:?}", config.rules[0].options)
                .matches("Regex(")
                .count()
                == 3
        );
    }
}
