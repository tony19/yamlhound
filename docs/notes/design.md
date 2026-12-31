# Design of the ports

How the Rust port works, for whoever writes the Blood one. Results are defined by
[behaviour.md](../specs/behaviour.md). This page only covers how to get them.

## Data

- **Text.** A file is one byte buffer, decoded to UTF-8, with a NUL at the end. The scanner can look at the next byte
  without checking for the end, and NUL can't occur in the text because YAML forbids it. Lone surrogates, which Python
  allows in strings and paths, are kept as their three-byte form (WTF-8), so text is bytes and never a Rust `str`.
- **Mark.** Byte position, line and column, 32 bits each. Columns count code points without byte order marks.
  The scanner keeps the byte position and where column 0 of the line would be, so a column is a subtraction. Only
  text that isn't ASCII, and byte order marks, move that base.
- **Token.** A kind, a style, a few flags, and a start and end mark: 32 bytes and no pointer. Names, tags and
  scalar text are read from the buffer when a rule needs them. `scalar.rs` works out a scalar's value only if its text
  has escapes or line breaks.
- **Size limit.** Because of the 32-bit positions, files over 2,863,311,519 bytes are refused with
  `[Errno 27] File too large` (D35).
- **Problem.** Its text is static, unless it contains a number or a name. Those texts are in one buffer for the file.

## One file, step by step (`lint.rs`)

1. Decode. Look for `disable-file` in the first line, then for characters that YAML forbids.
2. **Syntax check.** The scanner puts all tokens in a list, and the parser goes through it. The parser builds no tree
   and only keeps a stack of states.
3. **Rules.** The linter reads the same tokens from the start and mixes them with comments and lines, ordered by line
   number. Comments are found in the gaps between tokens. When a line ends, its problems are filtered by the
   `disable` comments and become final.
4. The syntax error is put in its place, which can replace a problem.

**Errors.** PyYAML scans only as far as it needs to, and holds back a token that may turn out to be a key until that is
known. If a scan error comes first, such tokens never appear. The scanner here goes on to the end or the first error, and
then cuts off what PyYAML would not have handed out: before each step it notes how many tokens can't change any more
(`known`). The parser meets the scan error only after the last token, so an earlier parse error wins, as in PyYAML. The
linter also needs the two tokens after the current one, so it stops two tokens earlier.

**Possible keys.** YAML shows only at the `:` that a key began earlier, and then a `Key` token has to go in front of it.
A key that can be long (in fixed mode, inside `{}`) may have any number of tokens after it by then. So the scanner adds a
`MaybeKey` token where one may start, and the `:` turns it into `Key`. Unused ones are removed once, at the end. All
other keys have at most 1,024 characters on one line, so their `Key` is simply inserted.

**Which rules run.** Each token rule names the kinds of tokens it does something for (`kinds()`), or wants to see the
token after (`kinds_before()`). For each kind there is a bit set of rules, so a token only costs a call for the rules
that want it. A rule must name every kind that changes its state.

## Modes and fallback

`Source.compat` is the only switch. Small differences test it in place. Where the rules differ a lot (moving to the
next token, spaces in plain scalars) there are two functions, and the compat one follows PyYAML line by line. Rules
that scan a piece of text again pass the mode on. Config files are always scanned as compat.

If the fixed check fails, a second scanner and parser run in compat mode. If they pass, their tokens go to the linter.
If not, the first scanner's tokens and error are still there. So a file is scanned once, or twice if it has an error
in fixed mode, and never again for the rules.

## Threads

The main thread looks for the files and puts them in a queue. The other threads start with the first files, while it is
still looking. Each takes a file from the queue, lints it and sends back finished output. When the main thread has all
files, it writes the results in order, keeping early ones in a map. The config is shared and never changes. Everything
else belongs to one file, so nothing can leak between files. With one job there are no other threads.

**Output.** Each file with problems is one write, without a buffer that spans files. At the first file that can't be
read, or if writing fails, the main thread prints the error and ends the program directly. It doesn't wait for the other
threads, which may be stuck, for example reading a pipe. A closed pipe ends it the same way, but without a message.

## Config

`config/value.rs` builds values as `yaml.safe_load` does, in a list with numbers as references. That is needed because
an alias makes two rules share one mapping, and both yamllint's defaults and `extends` change mappings in place.

Merge keys (`<<`) have a depth limit (D32). The depth is worked out first, with a list of open mappings instead of
recursion. After that, merging can be recursive, because it's at most 490 levels deep.

Every regular expression is compiled once, when its option is checked. The rules get copies of it, which share the
compiled form.

## Traps

- **Three kinds of line.** The scanner counts `\r`, and in compat also U+0085, U+2028 and U+2029. Line rules split at
  `\n` only. Ignore patterns use Python's `splitlines()`, which has even more.
- **Leftover problems.** yamllint only prints problems when a line ends. Those found after the last line are lost.
- **Crashes.** Where yamllint's rule would crash, the rule reports nothing for that token, including what it had already
  found there. State isn't rolled back, so a rule must find out about the crash before it changes anything (D21). That
  is so in all three rules that can crash: `indentation` closes nothing and doesn't set its current line, so the next
  token still counts as the first in its line. `key-ordering` closes nothing, or doesn't remember the key, but keeps the
  earlier ones. `line-length` has no state. The message "cannot infer indentation" isn't a crash: `indentation` reports
  it and keeps the changes made up to there.
- **The next token in `indentation`.** After a `:`, yamllint skips a tag or anchor on the line of the key by changing its
  variable `next`. The code that then closes keys and values uses the changed one.
- **Order.** Rules run in the order of the config, after merging: the base file's order, then new rules.
- **Python values.** `max: true` works as 1 and prints as `True`. `0o17` is 15 in the config, although YAML 1.1 has no
  such number. Error texts use `repr`, whose quotes depend on the content.
- **Flow level below 0.** A stray `]` makes it negative, and PyYAML treats every value except 0 as being in a flow
  collection.
- **Regular expressions** (`pattern.rs`). `$` also matches before a final line break, and `\d`, `\w` and `\s` follow
  Python's Unicode tables, not the engine's. The tables in `unicode.rs` are for Unicode 17.
- **Ignore patterns** (`pathspec.rs`). Which match is found *first* matters: a match of a parent folder has a lower
  priority than one of the file itself. A normal regex engine doesn't say, so this is a small matcher of its own.
- **Folders.** Files come in the order in which the system lists them, files before subfolders. Links to folders are
  left out.
- **Options.** Python's argument parser takes shortened options, and file names only in one place.
- **Speed.** Work that depends on the whole file, done for each token, comment or line, is quadratic. Where that was a
  risk:
  - The scanner caches answers about the text around it (`edge`, `low_line`), and drops expired keys from the front of a
    list, by counting them instead of moving the rest.
  - A comment ends at `\n`, but `\r` starts a new one, so the text of a comment can be the rest of the file. Nothing
    may search for its end. `disable` comments are read piece by piece, and most stop at the first.
  - `comments-indentation` needs the indentation of the line before. It is worked out once for each gap between tokens.
  - Emptying a hash table takes time for its capacity, not for what is in it. Tables that are emptied for each document
    are replaced by new ones.
  - `steps.rs` counts the steps of such loops in tests.
