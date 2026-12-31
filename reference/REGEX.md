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

**Limit on repeats.** The size of a pattern can be at most 1,000. It is worked out from the syntax alone:
- A character, set, class, `.`, `^`, `\A`, `$` or `\b` has size 0.
- Parts next to each other are added, and so are the alternatives of `X|Y`, because all of them take space even though only one matches. An empty part or alternative has size 0.
- A group has the size of its content.
- For a quantified part, take the largest number in the quantifier. If that is 2 or more, the size is that number times the size of the part, or times 1 if the part has size 0. If it is 0 or 1, or if there is no number, the size is that of the part. So `*`, `+`, `?`, `{0}`, `{1}`, `{,1}`, `{1,}` and `{,}` never change the size. A `?` after a quantifier doesn't either.

| Pattern | Size | |
|---|---|---|
| `a{1000}`, `a{2,1000}`, `a{1000,}` | 1000 | fine |
| `(a{20}){50}`, `(ab{20}c){50}`, `(a{20}\|b){50}` | 50 × 20 = 1000 | fine |
| `(a*b+){1000}` | 1000 × 1 = 1000 | fine |
| `a{500}b*c{500}` | 500 + 500 = 1000 | fine |
| `(a{1000})?`, `(a{1000}){,}`, `(a{1000}){0}` | 1000 | fine |
| `\w{600}\w{600}`, `a{600}\|b{600}` | 600 + 600 = 1200 | error |
| `a{1000}(b{2})?` | 1000 + 2 = 1002 | error |
| `(a{10}b{11}){50}` | 50 × (10 + 11) = 1050 | error |
| `(a{501}){2}` | 2 × 501 = 1002 | error |

The Blood version has lower limits, because of its regex engine. It refuses some patterns that are very long, deeply nested or repeated often: see [BLOOD_NOTES.md](../BLOOD_NOTES.md#what-is-still-refused).

## Character classes

These follow Unicode 17.0, the version in Python 3.15. All were checked against `re` for every code point.

| Class | Characters |
|---|---|
| `\d` | General category Nd |
| `\w` | General categories starting with L or N, and `_`. Not marks (M), unlike in many engines. |
| `\s` | U+0009 to U+000D, U+001C to U+0020, U+0085, U+00A0, U+1680, U+2000 to U+200A, U+2028, U+2029, U+202F, U+205F, U+3000 |

## Left out

Flags such as `(?i)`, lookaround, backreferences, named groups, atomic and possessive forms, comments, `\Z`, `\B`, and the escapes `\0`, `\UHHHHHHHH` and `\N{...}`. For a character above U+FFFF, write it in the YAML.
