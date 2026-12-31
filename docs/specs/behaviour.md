# Behaviour

What yamlhound does, and where it differs from yamllint. "The original" is yamllint 1.38.0 with PyYAML 6.0.5.

## 1. Two modes

| Mode | Turned on by | Contract |
|---|---|---|
| **fixed** (default) | nothing | Section 3 fixes applied. Otherwise the same as compat. |
| **compat** | `--compat`, or top-level `compat: true` in the config | stdout and exit code byte-identical to the original, except section 5 |

- The command line wins: `--compat` or `--no-compat` overrides the config.
- The original ignores unknown top-level config keys, so one config file works with both tools.
- `compat` is inherited through `extends`, and the extending file wins. This is new code: the original only
  inherits `rules` and `ignore`. A value that isn't true or false is a config error.
- The config file itself is always parsed with compat rules, because the mode isn't known until it is read.
- `--help` lists new flags, and `--version` prints `yamlhound` and its own version. Shortened flags keep their original meaning
  (`--no` still means `--no-warnings`).

**When to turn compat on:** when Ansible or another PyYAML program loads the files. Fixed mode accepts files
that those programs reject.

## 2. Policy for fixed mode

1. Fix valid YAML 1.2.2 that PyYAML **rejects or misreads**.
2. **Never make a passing file fail the syntax check.** This beats the spec where they conflict.
3. Don't start accepting invalid YAML.

**Fallback:** a few fixes conflict with policy 2 on rare inputs, such as `a: 1<U+0085>b: 2`. If a file has a syntax
error under the fixed rules, it is checked again with compat rules. If it passes, the whole file is linted as in compat.
So fixing or adding one line can change how the rest of such a file is read.

## 3. Fixes

Each is reproduced on the installed original in Phase 1 before it counts. Reviewers have already run most of
them against PyYAML's real scanner code.

| ID | Rejected or misread today | Fixed rule |
|---|---|---|
| F1 | Tabs between tokens: `key:<TAB>v`, `a: b<TAB># note`, tab-only lines | Tabs count as separation. After a tab at the start of a line or after a block indicator, no block entry, block key or block collection may start, so tab indentation is still an error. A block value still needs enough spaces before the tab. A tab-only line straight after a block scalar stays an error. |
| F2 | Tabs inside or after plain scalars: `a: x<TAB>y` | Allowed |
| F3 | Tab after a tag, directive or block scalar header: `a: \|<TAB>` | Allowed |
| F4 | U+0085, U+2028 and U+2029 treated as line breaks, which also shifts later line numbers | Ordinary characters everywhere, including line counting. A lone CR stays a line break. |
| F5 | `?` ends a plain scalar inside `[]` or `{}`: `[http://x/?a=1]` | `?` allowed inside plain scalars |
| F6 | `:` and `?` always indicators inside `[]` or `{}`: `[::1]` | `:` is an indicator after a quoted scalar, `]`, `}` or alias, or before whitespace, the end or a flow indicator. `?` is one unless a plain character follows. `{"a":1}` and `[?]` keep working. |
| F7 | Anchor names limited to `[A-Za-z0-9_-]`: `&a.b` | Any character the spec allows, but a trailing `:` still ends the name, and inside flow any `:` ends an alias. Keeps `*x: 2` and `{*x:b}` working. |
| F8 | Tags inside flow swallow `,` `[` `]`, or fail before `,` `]` `}`: `[!!str]`, `{a: !!str}`, `[!a,!b]` | Flow indicators end a shorthand tag, **in flow context only**. `!If[x, y]` in block context keeps passing. |
| F9 | `#` in a tag or `%TAG` prefix | Allowed |
| F10 | Byte order mark before a later document, including right after a plain or quoted scalar | Accepted at the start of any document |
| F11 | Content after `...` without `---`: `a: 1`, `...`, `b: 2`. Also a file that is only `...` | Accepted |
| F12 | Keys inside `{}` that span lines or exceed 1,024 characters | Accepted. The limits stay for block keys and for pairs inside `[]`, as the spec says. Every line of such a key that isn't blank or a comment, including lines inside a scalar, and the line of its `:` must be indented more than the enclosing block. |
| F13 | Unindented block scalar as a whole document: `--- \|` then `foo` | Accepted |
| F14 | DEL and U+0080 to U+009F inside quoted scalars crash the tool | Accepted inside quotes. Elsewhere, a syntax error. |
| F15 | Directive names with characters such as `.` | Accepted |

**Known, not fixed:**
- Empty keys (`{: b}`, `: b`), because several rules assume every value has a key.
- Anchor names ending in `:` (test suite cases 2SXE and W5VH), because of policy 2.
- Whole-document block scalars with an indentation number, such as `--- |1`. PyYAML counts from column 1, the YAML spec
  from column 0. Changing that would change how passing files are read.
- A tab-only line between a block scalar and the end of the document. It stays an error, as F1 says.

## 4. How rules behave with the fixes

- A tab counts as one character of spacing, as it does today. So `key:<TAB><TAB>v` still gets "too many spaces"
  and `a: b<TAB># note` still gets "too few spaces before comment".
- A line with a tab anywhere before its first token doesn't set the learned indent width.
- An unindented block scalar (F13) doesn't set it either, and column 0 counts as correct indentation for its lines.
- `quoted-strings` treats values containing a tab, U+0085, U+2028, U+2029 or a byte order mark as needing
  quotes. Otherwise fixed mode would tell people to remove quotes they need.
- `quoted-strings` and `line-length` rescan small pieces of text. They use the active mode.

## 5. Deliberate differences in both modes

- **Crashes.** The original stops with a traceback on inputs like these, some of them ordinary:
  invalid UTF-8, control characters, a stray `]` or `}` in some positions, a long line of only `#` at the end of a
  file, `"\U00110000"`, a missing `extends` file. The ports never crash:
  - Bad encoding or characters: one `syntax` error for that file, after the `disable-file` check.
  - A rule that would crash: that rule reports nothing for that token, and linting continues.
  - Config problems: a one-line message on stderr and exit code 255. The text is fixed in DECISIONS.md (D24), and differs
    from the original where that prints Python's own wording.
- **Regex options.** The ports accept a defined subset of Python regex syntax, translated explicitly for each
  engine. Anything else is a config error with the same message in both ports.
- **`locale`:** `C` and `POSIX` work. Others are a config error, only if `key-ordering` is on.
- **`YAMLLINT_FILE_ENCODING`:** UTF-8, 16 and 32 only.

## 6. Not changed

yamllint's own behaviour stays the same in both modes, even where it looks like a bug. For example, a syntax
error can print out of order and replace another finding. Rules that target YAML 1.1 on purpose, such as
`truthy`, also stay.

## 7. Scope

- **In:** all 23 rules and their options, `extends`, `ignore`, `ignore-from-file`, `yaml-files`, disable and enable
  comments, all output formats, `--list-files`, stdin, exit codes, config discovery.
- **Out:** the Python API, editor integrations, Windows, packaging.
- **Added:** `--compat`, `--no-compat`, `-j N`. Output is the same for every `-j`. If file *k* can't be read, the ports
  print results for the files before it, then the error, then exit 255, as the original does.

## 8. Finer points

Smaller choices are listed in [DECISIONS.md](../../reference/DECISIONS.md), and the regex subset is defined in
[REGEX.md](../../reference/REGEX.md). Where they and this page disagree, this page wins.
