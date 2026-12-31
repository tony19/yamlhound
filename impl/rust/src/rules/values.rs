//! `float-values`, `octal-values` and `truthy`.

use super::{Outcome, Report, TokenRule, View, with_value};
use crate::resolver::{split_while, strip_sign};
use crate::token::{Kind, Kinds, Style, yaml_version};

#[derive(Clone, Debug)]
pub struct FloatValues {
    pub require_numeral_before_decimal: bool,
    pub forbid_scientific_notation: bool,
    pub forbid_nan: bool,
    pub forbid_inf: bool,
}

/// Splits a number at its exponent, if that is well-formed.
fn split_exponent(text: &[u8]) -> Option<(&[u8], bool)> {
    let is_digits = |text: &[u8]| !text.is_empty() && text.iter().all(u8::is_ascii_digit);
    match text.iter().position(|b| matches!(b, b'e' | b'E')) {
        None => Some((text, false)),
        Some(at) => is_digits(strip_sign(&text[at + 1..])).then_some((&text[..at], true)),
    }
}

/// Whether the text is `.5`, with or without an exponent.
fn lacks_numeral(text: &[u8]) -> bool {
    split_exponent(strip_sign(text)).is_some_and(|(number, _)| {
        matches!(number, [b'.', digits @ ..]
            if !digits.is_empty() && digits.iter().all(u8::is_ascii_digit))
    })
}

fn is_scientific(text: &[u8]) -> bool {
    let Some((number, true)) = split_exponent(strip_sign(text)) else {
        return false;
    };
    let (whole, rest) = split_while(number, |b| b.is_ascii_digit());
    match rest {
        [] => !whole.is_empty(),
        [b'.', digits @ ..] => {
            digits.iter().all(u8::is_ascii_digit) && (!whole.is_empty() || !digits.is_empty())
        }
        _ => false,
    }
}

impl<'a> TokenRule<'a> for &FloatValues {
    fn kinds(&self) -> Kinds {
        Kinds::of(&[Kind::Scalar])
    }

    fn check(&mut self, view: &View<'a>, report: &mut Report) -> Outcome {
        let Some(value) = view.untagged_plain_scalar() else {
            return Ok(());
        };
        let start = view.token.start;
        let mut forbid = |is_forbidden: bool, text: &str| {
            if is_forbidden {
                report.add_at(start, with_value(text, &value, ""));
            }
        };
        forbid(
            self.forbid_nan && matches!(&*value, b".nan" | b".NaN" | b".NAN"),
            "forbidden not a number value ",
        );
        forbid(
            self.forbid_inf && matches!(strip_sign(&value), b".inf" | b".Inf" | b".INF"),
            "forbidden infinite value ",
        );
        forbid(
            self.forbid_scientific_notation && is_scientific(&value),
            "forbidden scientific notation ",
        );
        forbid(
            self.require_numeral_before_decimal && lacks_numeral(&value),
            "forbidden decimal missing 0 prefix ",
        );
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct OctalValues {
    pub forbid_implicit: bool,
    pub forbid_explicit: bool,
}

impl<'a> TokenRule<'a> for &OctalValues {
    fn kinds(&self) -> Kinds {
        Kinds::of(&[Kind::Scalar])
    }

    fn check(&mut self, view: &View<'a>, report: &mut Report) -> Outcome {
        let Some(value) = view.untagged_plain_scalar() else {
            return Ok(());
        };
        let is_octal =
            |digits: &[u8]| !digits.is_empty() && digits.iter().all(|b| matches!(b, b'0'..=b'7'));
        let text = match &*value {
            [b'0', b'o', digits @ ..] if self.forbid_explicit && is_octal(digits) => {
                "forbidden explicit octal value "
            }
            [b'0', digits @ ..] if self.forbid_implicit && is_octal(digits) => {
                "forbidden implicit octal value "
            }
            _ => return Ok(()),
        };
        let token = view.token;
        report.add(
            token.start.line + 1,
            token.end.col + 1,
            with_value(text, &value, ""),
        );
        Ok(())
    }
}

/// YAML 1.2 only has the last six.
pub const TRUTHY: [&str; 18] = [
    "YES", "Yes", "yes", "NO", "No", "no", "ON", "On", "on", "OFF", "Off", "off", "TRUE", "True",
    "true", "FALSE", "False", "false",
];

/// Whether the text is in `TRUTHY`, without going through the list.
fn is_truthy(text: &[u8], is_1_2: bool) -> bool {
    match text {
        b"TRUE" | b"True" | b"true" | b"FALSE" | b"False" | b"false" => true,
        b"YES" | b"Yes" | b"yes" | b"NO" | b"No" | b"no" => !is_1_2,
        b"ON" | b"On" | b"on" | b"OFF" | b"Off" | b"off" => !is_1_2,
        _ => false,
    }
}

#[derive(Clone, Debug)]
pub struct Truthy {
    /// Sorted.
    pub allowed_values: Vec<Vec<u8>>,
    pub check_keys: bool,
}

pub struct TruthyRule<'o> {
    options: &'o Truthy,
    is_1_2: bool,
    /// The version that counts until the next `...`: the one that applied to the
    /// first plain scalar.
    fixed_is_1_2: Option<bool>,
}

impl<'o> TruthyRule<'o> {
    pub fn new(options: &'o Truthy) -> Self {
        TruthyRule {
            options,
            is_1_2: false,
            fixed_is_1_2: None,
        }
    }
}

impl<'a> TokenRule<'a> for TruthyRule<'_> {
    fn kinds(&self) -> Kinds {
        Kinds::of(&[Kind::Scalar, Kind::DocumentEnd, Kind::Directive])
    }

    fn check(&mut self, view: &View<'a>, report: &mut Report) -> Outcome {
        let token = view.token;
        if token.kind == Kind::DocumentEnd {
            self.is_1_2 = false;
            self.fixed_is_1_2 = None;
            return Ok(());
        }
        if token.style == Style::YamlDirective {
            self.is_1_2 = yaml_version(token, view.src.bytes) == (b"1", b"2");
            return Ok(());
        }
        if !self.options.check_keys && view.prev_is(const { Kinds::of(&[Kind::Key]) }) {
            return Ok(());
        }
        if !view.is_untagged_plain() {
            return Ok(());
        }
        let is_1_2 = *self.fixed_is_1_2.get_or_insert(self.is_1_2);
        // Text on several lines has spaces or line breaks, so it is never one of these.
        let value = &view.src.bytes[token.start.at()..token.end.at()];
        let allowed = &self.options.allowed_values;
        if is_truthy(value, is_1_2) && !allowed.iter().any(|a| a == value) {
            let allowed = allowed.join(&b", "[..]);
            let text = [&b"truthy value should be one of ["[..], &allowed, b"]"];
            report.add_at(token.start, text);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truthy() {
        for (i, text) in TRUTHY.iter().enumerate() {
            assert!(is_truthy(text.as_bytes(), false));
            assert_eq!(is_truthy(text.as_bytes(), true), i >= 12, "{text}");
        }
        assert!(!is_truthy(b"tRUE", false) && !is_truthy(b"", false));
    }

    #[test]
    fn floats() {
        for text in [".5", "-.5e3", "+.5E-3"] {
            assert!(lacks_numeral(text.as_bytes()), "{text}");
        }
        for text in ["0.5", ".", ".e3", ".5e", "--.5", ".5e+-3", ".5.5"] {
            assert!(!lacks_numeral(text.as_bytes()), "{text}");
        }
        for text in ["1e5", "-1.e+5", ".5E-3", "1.5e10"] {
            assert!(is_scientific(text.as_bytes()), "{text}");
        }
        for text in ["1.5", ".e5", "e5", "1e", "1e5e5", "1e1.5", "+-1e5"] {
            assert!(!is_scientific(text.as_bytes()), "{text}");
        }
    }
}
