# Decisions

What the reference does where the [behaviour spec](../docs/specs/behaviour.md) leaves a choice or can't be followed exactly. "PyYAML" means its code as installed. Numbers like D4 are for referring to.

## Conflicts with policy 2

**D1. Some fixes would break passing files, so those files get compat rules.** If fixed mode finds a syntax error, the file is checked again with compat rules. If that passes, the whole file is linted exactly as with `--compat`. Otherwise fixed mode's error is reported. This guarantees policy 2, and the fixes can stay as specified. If both fail, fixed rules apply again for the whole file. `check_policy.py` counts how often the fallback is needed: never in the test suite or the corpora. Known conflicts:

| Fix | Passes today, but the fix alone rejects it |
|---|---|
| F4 | `a: 1<U+0085>b: 2`, or one of the three characters after a quoted scalar or a block scalar header |
| F6 | `[?"a: b: c"]`, `[?a<newline>: b]`, `{&x :"a: b: c"}`, `{? a #c<newline>:b}` |
| F7 | `&a:b - c`, `{&a:"b: c: d"}` |
| F8 | `[!a[b] c]`, `{a: !!str, , b}` |
| F10 | A leading blank line, then a byte order mark followed by text that is only valid as a plain scalar, such as `<BOM>%a` |
| F13 | A top-level block scalar with no content, followed by a directive: `\|`, `%TAG !e! t:x`, `---`, `!e!a b` |

## Fixes

**D2. F1: tabs need enough spaces before them.** The rule in the table would accept `a:<newline><TAB>b`, which is invalid. So, if a line starts with spaces and then a tab, the number of spaces before the tab must be greater than the indentation of the enclosing block, also inside `[]` and `{}`. At the top level, none are needed. Otherwise the error is the one PyYAML gives for that tab. Lines with only white space or a comment are exempt.

**D3. F1: after a block scalar, a tab-only line is still an error.** So is a comment with a tab before it, until a comment without one. The spec wants spaces there, and the test suite has a case (Y79Y-00).

**D4. F2: a continuation line follows D2.** `a: x<newline><TAB>y` is an error.

**D5. F7: only one trailing `:` is removed.** `&a:: b` names `a:`. A name also ends at a byte order mark. `[` or `{` right after a name is an error.

**D6. F8: a verbatim tag `!<...>` can still contain flow indicators.** After any tag inside `[]` or `{}`, a `,`, `]` or `}` can follow directly, but `[` or `{` can't. A lone `!` before a flow indicator is the tag `!`.

**D7. F10: where a byte order mark is accepted.** At the start of a line outside `[]` and `{}`, if nothing but white space and comments comes before it in the file or since the last `...`, or if only white space, comments and more byte order marks separate it from `---`, `...` or the end of the file. Elsewhere it stays part of the text, as today, including inside quotes. The last condition needs to look ahead over any number of lines. Remember the answer for the whole run of lines, or a file with many such lines takes quadratic time (the reference takes 1.5 s for 4,000).

**D8. F11: content on the same line as `...` is still an error.**

**D9. F12: every line of such a key must be indented.** This is about keys inside `{}` that need F12: those whose `:` is on a later line than their start, or more than 1,024 characters after it. PyYAML always rejected these.
- The lines are all those from the key's first line to the line of its `:`. Blank lines and comment lines don't count, but lines inside a plain or quoted scalar do.
- Each must start with more spaces than the indentation of the enclosing block. A tab isn't a space here. At the top level there is no enclosing block, so column 0 is fine.
- If one isn't, the key isn't a key, and the error is PyYAML's usual one at the `:`, such as `expected ',' or '}', but got ':'`.
- The first line counts even if the key isn't first on it: in `k: {`, `a: b, c`, ` : d`, the key `c` is rejected.
- Other keys, such as in `k: {`, `a: b}`, need no indentation, because PyYAML accepts them.

**D10. F13: only without an indentation number.** `--- |1` keeps its meaning. If the first line that isn't empty starts with a space, nothing changes. The scalar ends at `---`, `...` or a byte order mark that D7 accepts. A line starting with `#` or `%` is text. So after `--- |`, a `# yamllint disable` line has no effect, and the comment rules don't look at it.

**D11. F14: U+FFFE and U+FFFF inside quotes are still errors.** The spec for YAML allows them, but F14 doesn't list them.

**D12. F15: a name is everything up to white space.** So `%YAML1.2` is an unknown directive, which is accepted.

## Rules

**D13. "Lines that start with a tab" means any tab in the white space before the first token.** `<space><TAB>b` doesn't set the width either. When the width is still unknown, such a token is taken as correctly indented. In a block scalar, only a tab in the first column counts, because later ones are content.

**D14. Unindented block scalars (F13) in `indentation`.** With `check-multi-line-strings` on, the expected indentation of every line of such a scalar is 0, whatever `spaces` says, and the learned width doesn't change. A line with more is reported, as in other block scalars: `wrong indentation: expected 0 but found 2`. "Such a scalar" means that its first line that isn't empty starts in column 0. This includes scalars that compat reads as empty, like `--- |` followed by `# c`.

**D15. A value containing a tab and so on "needs quotes" for `required: only-when-needed`.** `extra-allowed` and the other settings work as before.

## Crashes and errors, in both modes

**D16. Bad encoding.** The only problem for the file is `syntax error: file is not valid UTF-8 (syntax)`, or UTF-16 or UTF-32. Its position is the start of the first sequence that can't be decoded.

**D17. Bad characters.** The only problem for the file is `syntax error: unacceptable character #x0007: special characters are not allowed (syntax)`, at the character, with at least four lower-case hex digits. In compat, and in fixed mode for characters that are bad everywhere, this comes before other syntax errors. In fixed mode, a character from F14 outside quotes is only found when the scanner gets there, so an earlier syntax error wins.

**D18. The `disable-file` check with bad encoding** uses the text before the bad bytes. The first line must be complete.

**D19. `"\U00110000"`** is an ordinary syntax error, `found escape sequence for a character above U+10FFFF`, at the first hex digit. Other problems are still reported. When `quoted-strings` or `line-length` rescan such text, it counts as a scanner error: for `quoted-strings` the quotes are needed, and for `line-length` the line isn't an inline mapping.

**D20. Positions** count lines and columns as the active mode's scanner does: `\r`, `\n` and `\r\n` end a line, compat adds U+0085, U+2028 and U+2029, and a byte order mark has no width. So after `a<U+2028>b`, the next character is at 2:2 in compat and 1:4 in fixed mode.

**D21. A rule that would crash** reports nothing for that token or line, including what it found there before the crash. Its state is not rolled back: changes made before the crash stay, and those that would come after it don't happen. For the next token, the rule goes on from there. Fuzzing the original with every rule found only the crashes below, and none of them comes after a change that matters:

| Rule | Input | Reported, and the state afterwards |
|---|---|---|
| `indentation` | A `]` or `}` that is first on its line, when the innermost open item isn't a flow collection, such as a line with only `]` | Nothing. The token changes no state: nothing is closed, and it doesn't count as the first token of its line. So in `] c`, the `c` is still checked as the first one. |
| `key-ordering` | A `]` or `}` when no collection is open | Nothing. The token changes no state. |
| `key-ordering` | Comparing two keys of which one contains U+0000. Keys are compared with the earlier ones in order, up to the first that sorts after it. | If it gets to such a pair, nothing. The key isn't remembered, so later keys aren't compared with it. The earlier keys stay. |
| `line-length` | A line over the limit that has only `#` after its leading spaces and ends the file without a line break, with `allow-non-breakable-words` or `allow-non-breakable-inline-mappings` on | Nothing. This rule has no state. |
| `line-length`, `quoted-strings` | Text with `"\U00110000"` that they scan again | Not treated as a crash, see D19. The rule carries on as usual. |

**D22. Lone surrogates in output.** U+DC80 to U+DCFF are printed as the single bytes 80 to FF, as Python does. Others crash the original, and are printed as `\ud800`.

**D23. Version numbers over 4,300 digits** in `%YAML` crash the original. They are accepted. In configs, such numbers are errors, as in the original.

**D24. Text on stderr.** Everything below is exact, and both modes print the same. Each message ends with a line break. Text is UTF-8, and a lone surrogate is written as `\ud800`. `REPR` means a string as Python's `repr` writes it: in `'`, or in `"` if it contains `'` but not `"`, with `\\`, `\n`, `\r`, `\t`, the quote, and unprintable characters (`\x07`, `\u2028`) escaped.

*Exit code 255, nothing on stdout.* The first two lines have no prefix. The others start with `invalid config: `.

| Message | When |
|---|---|
| `unsupported YAMLLINT_FILE_ENCODING "NAME"` | See D25 |
| `~name in YAMLLINT_CONFIG_FILE is not supported` | See D33 |
| `[Errno 2] No such file or directory: REPR` | Any file that can't be opened: the system's error number and text, and the path as given |
| `file is not valid UTF-8` | Or UTF-16 or UTF-32 |
| `unacceptable character #x0007` | A character that YAML forbids |
| `syntax error at LINE:COLUMN: PROBLEM` | `PROBLEM` is PyYAML's text without context, as in a compat syntax error, or from its composer and constructor: `found undefined alias REPR`, `second occurrence` (a repeated anchor), `but found another document`, `found unhashable key`, `could not determine a constructor for the tag REPR`, and so on |
| `a value is not valid` | A value that Python can't build, such as the date `2020-13-45`, `!!int x`, bad base64, or a path with U+0000 |
| `merged too deeply` | See D32 |
| `nested too deeply` | More than 491 collections inside each other, counting the outer mapping |
| `too many extends` | More than 490 files in a chain, counting the first. A file that extends itself ends here too. |
| `extends should be a string` | |
| `rule names should be strings`, `option names should be strings` | |
| `invalid file pattern "PATTERN"` | A line of `ignore`, `ignore-from-file` or `yaml-files` that pathspec refuses, such as `!` or `[z-a]` |
| `compat should be true or false` | |
| `unsupported locale "NAME"` | See D26 |
| The regular expression message | See [REGEX.md](REGEX.md) |
| yamllint's own messages, unchanged | Those in its `config.py`, `rules/__init__.py` and `VALIDATE` functions |

In `should be in ...` and `should only contain values in ...`, yamllint prints Python values: types as `<class 'bool'>`, `<class 'int'>` and `<class 'str'>`, strings as `REPR`, with `(...)` for a choice and `[...]` for a list. `option "max" of "line-length" should be int` has the bare name. Options that take a number also accept `true` and `false`, as 1 and 0.

*Exit code 255, after the results of earlier files:* `[Errno 2] No such file or directory: REPR`, as above, for a file to lint. The program exits at once: later files, and errors in them, aren't printed, whatever `-j` is.

*Exit code 255, when writing to stdout fails:* see D34.

*Exit code 2, usage errors:* the usage lines, exactly as at the top of `--help`, then `yamlhound: error: ` and one of:
- `one of the arguments FILE_OR_DIR - is required`
- `argument FILE_OR_DIR: not allowed with argument -`, or the other way round, and the same for `-c/--config-file` and `-d/--config-data`. The option that comes later is named first.
- `argument OPTION: expected one argument`
- `argument OPTION: ignored explicit argument REPR`, for a value given to an option that takes none
- `argument -f/--format: invalid choice: REPR (choose from 'parsable', 'standard', 'colored', 'github', 'auto')`
- `argument -j: expected a whole number above 0`
- `unrecognized arguments: A B`
- `ambiguous option: --co could match --config-file, --config-data`

`OPTION` is all its names joined by `/`, such as `-s/--strict`. The help text doesn't depend on the width of the terminal and has no colours.

*Always, if `YAMLLINT_FILE_ENCODING` is set and supported:* `YAMLLINT_FILE_ENCODING is meant for temporary workarounds`, once, before anything else on stderr.

*Free:* anything about running out of memory, a closed pipe or an interrupt, including the exit code.

**D31. Order of config checks.** The first problem found is the only one reported. First `YAMLLINT_FILE_ENCODING`, then `YAMLLINT_CONFIG_FILE` if it is used (D33), then the file, then the locale name (D26). Within a file:
1. Open and decode it.
2. Read the YAML. A forbidden character anywhere in the file comes first. Next is nesting that is too deep, unless a syntax error comes before it in the file. Then syntax errors and undefined or repeated anchors, whichever is first in the file, and last, merge keys that are too deep (D32) and values that can't be built, in the order in which they are built. That is level by level: everything directly in the outermost collection, then what is directly in each collection inside it, in order, and so on.
3. It must be a mapping, and then `rules` too.
4. `extends`: it must be a string. Then the base file goes through this whole list, including step 9, before anything else here is checked. Its result is merged in, with its defaults already filled in.
5. `ignore` and `ignore-from-file` together, or else the one that is there: its type, then reading the files, then the patterns.
6. `yaml-files`, then the type of `locale`.
7. `compat`.
8. Each rule, those of the base file first: its name is a string, it is known, its value is `enable`, `disable` or a mapping. For a mapping: option names are strings, `ignore-from-file` or else `ignore`, `level`, then each option in the order written (known, right type), and then combinations that can't be used together.
9. Only when all rules are fine: the regular expressions, in the order in REGEX.md.

So a bad regular expression in a base file is an error even if the extending file disables that rule or replaces the option.

**D32. Merge keys in configs have a limit.** The merge depth of a mapping is 0 if it has no `<<`. Otherwise it is 1 more than the largest merge depth of the mappings it merges, or 1 if it merges none (`<<: []`). A depth above 490 is an error: `invalid config: merged too deeply`.
- The depth is about the file as written. It makes no difference that a merged mapping was already expanded.
- If a mapping has `<<` twice, only the last one counts, as for PyYAML.
- A mapping that merges itself, directly or through others, has no finite depth, so it is an error too. The original accepts it.
- The depth of a mapping is checked when what is directly in it is about to be built, before anything is merged and before other errors in its merge keys. Work it out without recursion, once for each mapping.

**D33. `YAMLLINT_CONFIG_FILE` can't name another user's folder.** If its value starts with `~` and anything but `/` or the end follows, the error is `~name in YAMLLINT_CONFIG_FILE is not supported`, with everything up to the first `/` as `~name`. This holds even if the name is one's own. `~` and `~/...` work. It is only an error when the variable is used: not with `-c` or `-d`, or if there is a config file for the project.

**D25. `YAMLLINT_FILE_ENCODING`** accepts, in any case and with `-` or `_`: `utf-8`, `utf8`, `utf-8-sig`, `utf-16`, `utf16`, `utf-32`, `utf32`, and `utf-16` or `utf-32` followed by `le`, `be`, `-le` or `-be`. It applies to config files too, including the built-in ones, so with UTF-16 or UTF-32 `extends: default` fails, as in the original. Without a byte order mark, `utf-16` and `utf-32` are little-endian.

**D26. `locale`** isn't inherited through `extends`, as in the original. So only the value in the config that was asked for counts, and it is checked last. A base file with an unsupported name is fine, but one where `locale` isn't a string is an error.

## Command line

**D27. `--compat` and `--no-compat` together:** the last one wins.

**D28. `-j`** needs a whole number above 0, in ASCII digits. Anything else is a usage error, exit code 2.

**D34. Writing to stdout can fail,** for example because the disk is full. Unless the reason is a closed pipe, the system's error is printed like other file errors but without a path, such as `[Errno 28] No space left on device`, and the exit code is 255. Nothing more is written, and it is the only error: write the results of earlier files before reporting that a file can't be read, and if that fails, report only the failed write. This also applies to `--list-files`, `--help` and `--version`. If stdout isn't open at all, nothing is written and the exit code is as usual, as in the original. A stdout that was opened only for reading is an exception: the ports may treat it as closed, because Rust's standard library hides that error.

**D29. Shortened options.** `--n`, `--no` and `--no-` mean `--no-warnings`, and `--c`, `--co` and `--con` are still ambiguous. New: `--com` and longer mean `--compat`, `--no-c` and longer mean `--no-compat`.

**D30. `--version`** prints `yamlhound 0.1.0`. `--help` and the usage lines say `yamlhound` too.

## Where the ports may differ from this reference

**D35. Don't copy these from Python.** Both ports do the same:

| Input | Reference | Ports |
|---|---|---|
| `yamlhound -=x` | Python's argument parser crashes | A usage error |
| `extends: Default`, on a disk that ignores case | Finds the built-in `default` | Only the exact names `default` and `relaxed` are built in. Anything else is a path. |
| Integers in configs beyond 10^36, or below -10^36 | Exact | Cut to that value. It only shows where a message repeats the number, such as `expected 1000…` from `indentation`. |
| Very large files | Limited by memory | A port may have a size limit, which it must document. A larger file is reported like one that can't be read: `[Errno 27] File too large: REPR`. |
