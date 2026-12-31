//! What a plain scalar means: PyYAML's implicit types, with yamllint's change
//! that makes `0o17` an integer.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Implicit {
    Bool,
    Float,
    Int,
    Merge,
    Null,
    Timestamp,
    Value,
    Yaml,
    Str,
}

pub fn resolve(value: &[u8]) -> Implicit {
    let Some(&first) = value.first() else {
        return Implicit::Null;
    };
    if first == b'\n' {
        return Implicit::Str;
    }
    // The `$` of Python's regular expressions also matches before a last newline.
    let text = value.strip_suffix(b"\n").unwrap_or(value);
    let is_number_start = matches!(first, b'-' | b'+' | b'0'..=b'9');
    if is_bool(text) {
        Implicit::Bool
    } else if (is_number_start || first == b'.') && is_float(text) {
        Implicit::Float
    } else if is_number_start && is_int(text) {
        Implicit::Int
    } else if text == b"<<" {
        Implicit::Merge
    } else if matches!(text, b"~" | b"null" | b"Null" | b"NULL") {
        Implicit::Null
    } else if first.is_ascii_digit() && is_timestamp(text) {
        Implicit::Timestamp
    } else if text == b"=" {
        Implicit::Value
    } else if matches!(text, b"!" | b"&" | b"*") {
        Implicit::Yaml
    } else {
        Implicit::Str
    }
}

fn is_bool(text: &[u8]) -> bool {
    matches!(
        text,
        b"yes"
            | b"Yes"
            | b"YES"
            | b"no"
            | b"No"
            | b"NO"
            | b"true"
            | b"True"
            | b"TRUE"
            | b"false"
            | b"False"
            | b"FALSE"
            | b"on"
            | b"On"
            | b"ON"
            | b"off"
            | b"Off"
            | b"OFF"
    )
}

pub fn strip_sign(text: &[u8]) -> &[u8] {
    match text {
        [b'-' | b'+', rest @ ..] => rest,
        _ => text,
    }
}

/// Splits after the longest start that only has these bytes.
pub fn split_while(text: &[u8], accept: impl Fn(u8) -> bool) -> (&[u8], &[u8]) {
    let end = text.iter().position(|&b| !accept(b)).unwrap_or(text.len());
    text.split_at(end)
}

fn is_digit_or_underscore(b: u8) -> bool {
    b.is_ascii_digit() || b == b'_'
}

fn is_int(text: &[u8]) -> bool {
    let all =
        |text: &[u8], accept: fn(u8) -> bool| !text.is_empty() && text.iter().all(|&b| accept(b));
    let octal: fn(u8) -> bool = |b| matches!(b, b'0'..=b'7' | b'_');
    let number = strip_sign(text);
    match number {
        b"0" => true,
        [b'0', b'b', rest @ ..] => all(rest, |b| matches!(b, b'0' | b'1' | b'_')),
        [b'0', b'x', rest @ ..] => all(rest, |b| b.is_ascii_hexdigit() || b == b'_'),
        [b'0', b'o', rest @ ..] | [b'0', rest @ ..] => all(rest, octal),
        [b'1'..=b'9', rest @ ..] => {
            let (_, rest) = split_while(rest, is_digit_or_underscore);
            rest.is_empty() || base60_end(rest) == Some(&[])
        }
        _ => false,
    }
}

/// What follows one or more `:59` groups.
fn base60_end(mut text: &[u8]) -> Option<&[u8]> {
    let mut found = false;
    loop {
        text = match text {
            [b':', b'0'..=b'5', b'0'..=b'9', rest @ ..] | [b':', b'0'..=b'9', rest @ ..] => rest,
            _ => return found.then_some(text),
        };
        found = true;
    }
}

fn is_float(text: &[u8]) -> bool {
    let is_exponent = |text: &[u8]| match text {
        [] => true,
        [b'e' | b'E', b'-' | b'+', digits @ ..] => {
            !digits.is_empty() && digits.iter().all(u8::is_ascii_digit)
        }
        _ => false,
    };
    let number = strip_sign(text);
    match number {
        b".inf" | b".Inf" | b".INF" => true,
        b".nan" | b".NaN" | b".NAN" => number.len() == text.len(),
        [b'.', b'0'..=b'9', rest @ ..] => {
            number.len() == text.len() && is_exponent(split_while(rest, is_digit_or_underscore).1)
        }
        [b'0'..=b'9', rest @ ..] => {
            let (_, rest) = split_while(rest, is_digit_or_underscore);
            if let [b'.', rest @ ..] = rest {
                return is_exponent(split_while(rest, is_digit_or_underscore).1);
            }
            match base60_end(rest) {
                Some([b'.', rest @ ..]) => rest.iter().all(|&b| is_digit_or_underscore(b)),
                _ => false,
            }
        }
        _ => false,
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Timestamp {
    pub year: u32,
    pub month: u32,
    pub day: u32,
    pub time: Option<(u32, u32, u32)>,
    /// Hours and minutes from UTC, without the sign.
    pub offset: Option<(u32, u32)>,
}

fn is_timestamp(text: &[u8]) -> bool {
    parse_timestamp(text).is_some_and(|t| t.time.is_some() || text.len() == 10)
}

/// Reads a time as PyYAML's constructor does.
pub fn parse_timestamp(text: &[u8]) -> Option<Timestamp> {
    let mut reader = Digits { rest: text };
    let mut result = Timestamp {
        year: reader.number(4, 4)?,
        month: reader.after(b'-')?.number(1, 2)?,
        day: reader.after(b'-')?.number(1, 2)?,
        ..Timestamp::default()
    };
    if reader.rest.is_empty() {
        return Some(result);
    }
    if !reader.skip_blanks() {
        if !matches!(reader.rest[0], b'T' | b't') {
            return None;
        }
        reader.rest = &reader.rest[1..];
    }
    let hour = reader.number(1, 2)?;
    let minute = reader.after(b':')?.number(2, 2)?;
    let second = reader.after(b':')?.number(2, 2)?;
    result.time = Some((hour, minute, second));
    if reader.after(b'.').is_some() {
        reader.rest = split_while(reader.rest, |b| b.is_ascii_digit()).1;
    }
    if reader.rest.is_empty() {
        return Some(result);
    }
    reader.skip_blanks();
    if reader.after(b'Z').is_none() {
        if reader.after(b'-').is_none() {
            reader.after(b'+')?;
        }
        let hours = reader.number(1, 2)?;
        let minutes = match reader.after(b':') {
            Some(reader) => reader.number(2, 2)?,
            None => 0,
        };
        result.offset = Some((hours, minutes));
    }
    reader.rest.is_empty().then_some(result)
}

struct Digits<'a> {
    rest: &'a [u8],
}

impl Digits<'_> {
    fn number(&mut self, min: usize, max: usize) -> Option<u32> {
        let digits = self.rest.iter().take(max);
        let count = digits.take_while(|b| b.is_ascii_digit()).count();
        let (digits, rest) = self.rest.split_at(count);
        self.rest = rest;
        let value = digits.iter().fold(0, |n, &d| n * 10 + u32::from(d - b'0'));
        (count >= min).then_some(value)
    }

    fn after(&mut self, byte: u8) -> Option<&mut Self> {
        self.rest = self.rest.strip_prefix(&[byte])?;
        Some(self)
    }

    fn skip_blanks(&mut self) -> bool {
        let (blanks, rest) = split_while(self.rest, |b| b == b' ' || b == b'\t');
        self.rest = rest;
        !blanks.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types() {
        use Implicit::*;
        for (kind, values) in [
            (Bool, "yes No TRUE off"),
            (
                Str,
                "YeS y nO 0o 0b 0x 08 09 1:60 1:2:345 1e5 1.5e5 +.5 +.nan .iNf ._ - + 1__a",
            ),
            (
                Float,
                "1. 1.5 -1_0.5 .5 .5_e+3 1.5e+5 1.e-3 1:59.5 -.inf .NaN 0.0_",
            ),
            (
                Int,
                "0 -0 +12 1_000 017 0_ 0b1_0 0xfF_ 0o17 -0o7_ 1:59 1:2:3 190:20:30",
            ),
            (Merge, "<<"),
            (Null, "~ null Null NULL"),
            (Value, "="),
            (Yaml, "& * !"),
            (
                Timestamp,
                "2001-12-14 2001-1-1T1:02:03 2001-12-14t21:59:43.10-05:00",
            ),
            (
                Str,
                "2001-1-1 2001-12-14T 2001-12-14T1:2:3 2001-12-14T01:02:03+ 201-12-14",
            ),
        ] {
            for value in values.split(' ') {
                assert_eq!(resolve(value.as_bytes()), kind, "{value}");
            }
        }
        assert_eq!(resolve(b"2001-12-14 \t 21:59:43. Z"), Timestamp);
        assert_eq!(resolve(b""), Null);
        assert_eq!(resolve(b"\n"), Str);
        assert_eq!(resolve(b"12\n"), Int);
        assert_eq!(resolve(b"12\n\n"), Str);
    }
}
