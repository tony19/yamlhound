# Regular expressions in rule options

These options take regular expressions: `extra-required` and `extra-allowed` of `quoted-strings`, and `ignored-keys` of `key-ordering`. This page defines what they accept. `ref_regex.py` is the same definition as code.

A pattern matches if it is found anywhere in the value. Only yes or no matters. Accepted patterns mean exactly what they mean in Python 3.15's `re` with no flags.

## Errors

Anything not described here is a config error, found when the config is loaded, with exit code 255 and this message:

```
invalid config: option "OPTION" of "RULE": unsupported regular expression "PATTERN"
```

`PATTERN` is the whole pattern, unchanged. The first bad pattern is reported, checking `extra-required`, then `extra-allowed`, then `ignored-keys`. Disabled rules aren't checked.

## Syntax

A character is one Unicode code point.

| Syntax | Matches |
|---|---|
| `X\|Y` | `X` or `Y`. Either can be empty. |
| `(X)`, `(?:X)` | `X`. It can be empty. At most 50 levels deep. |
| `.` | Any character except `\n` |
| `^`, `\A` | The start of the value only, never after a `\n` |
| `$` | The end of the value, or just before a `\n` that ends it |
| `\b` | Between a `\w` character and something else, including the start or end of the value |
| `\d` `\w` `\s` | See below |
| `\D` `\W` `\S` | Any character that the lower-case one doesn't match, including `\n` |
| `\t` `\n` `\r` `\f` `\v` | That control character |
| `\xHH`, `\uHHHH` | The character with that code: exactly two or four hex digits, in either case. `\ud800` to `\udfff` are allowed and match a lone surrogate, which only YAML escapes can produce. |
| `\` and an ASCII character that isn't a letter or digit | That character |
| `[...]`, `[^...]` | One character that is, or isn't, in the set. `[^...]` can match `\n`. |
| Any other character except `\` `(` `)` `[` `*` `+` `?` | Itself. This includes `]`, `}` and, unless it starts a quantifier, `{`. |

**Inside a set:**
- A `]` right after `[` or `[^` is an ordinary character.
- `a-z` is a range. Both ends must be single characters, in order. A `-` that is first or last is an ordinary character.
- Escapes work as above, also as the ends of a range (`[\x41-\u005A]`), except `\b` and `\A`, which are errors.
- A character written as `\xHH` or `\uHHHH` is always ordinary, even if it is `]`, `^` or `-`.
- Everything else is ordinary, including `[`, `^` (when not first), `&&`, `||`, `~~`, `.` and `$`. Some engines give these a meaning, so escape them when translating.

**Quantifiers** go after a character, set, group or class:

| Syntax | Repeats |
|---|---|
| `*` `+` `?` | 0 or more, 1 or more, 0 or 1 |
| `{m}` `{m,}` `{,n}` `{m,n}` `{,}` | Exactly m, at least m, 0 to n, m to n, 0 or more |

- A `{` starts a quantifier only in exactly these forms, with ASCII digits. Otherwise it is an ordinary character, so `^{{` and `a{x}` work. `{}` is ordinary too.
- One `?` can follow a quantifier. It changes nothing here.
- Errors: a quantifier with nothing before it, after `^`, `\A`, `$` or `\b`, or after another quantifier (`a**`, `a*+`, `a{2}{3}`), and `m` greater than `n`.
- Limit: 1,000. When quantifiers are nested, multiply the largest number of each (`*`, `+` and `?` count as 1).

## Character classes

These follow Unicode 17.0, the version in Python 3.15. All were checked against `re` for every code point.

| Class | Characters |
|---|---|
| `\d` | General category Nd |
| `\w` | General categories starting with L or N, and `_`. Not marks (M), unlike in many engines. |
| `\s` | U+0009 to U+000D, U+001C to U+0020, U+0085, U+00A0, U+1680, U+2000 to U+200A, U+2028, U+2029, U+202F, U+205F, U+3000 |

## Left out

Flags such as `(?i)`, lookaround, backreferences, named groups, atomic and possessive forms, comments, `\Z`, `\B`, and the escapes `\0`, `\UHHHHHHHH` and `\N{...}`. For a character above U+FFFF, write it in the YAML.
