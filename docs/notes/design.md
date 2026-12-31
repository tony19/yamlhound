# Design of the ports

How the Rust port works, for whoever writes the Blood one. Results are defined by
[behaviour.md](../specs/behaviour.md). This page only covers how to get them.

## Data

- **Text.** A file is one byte buffer, decoded to UTF-8, with a NUL at the end. The scanner can look at the next byte
  without checking for the end, and NUL can't occur in the text because YAML forbids it. Lone surrogates, which Python
  allows in strings and paths, are kept as their three-byte form (WTF-8), so text is bytes and never a Rust `str`.
- **Mark.** Byte position, line and column, 32 bits each. Columns count code points without byte order marks.
  The scanner adds up the length of what it skips, and only counts bytes that start a character.
- **Token.** A kind, a style, a few flags, and a start and end mark: 36 bytes and no pointer. Names, tags and
  scalar text are read from the buffer when a rule needs them. `scalar.rs` works out a scalar's value only if its text
  has escapes or line breaks.
- **Problem.** Its text is static, unless it contains a number or a name.

## One file, step by step (`lint.rs`)

1. Decode. Look for `disable-file` in the first line, then for characters that YAML forbids.
2. **Syntax check.** The parser runs over the whole file. It builds no tree and only keeps a stack of states. The
   scanner keeps all its tokens.
3. **Rules.** The linter reads the same tokens from the start and mixes them with comments and lines, ordered by line
   number. Comments are found in the gaps between tokens. When a line ends, its problems are filtered by the
   `disable` comments and become final.
4. The syntax error is put in its place, which can replace a problem.

**Streaming.** `Scanner::token(i)` hands out a token only when PyYAML would. A token that may turn out to be a key is
held back until that is known. If an error comes first, the token never appears. The linter also needs the two tokens
after the current one, so it stops two tokens earlier. The scanner must remember its error, because
trying again after one would go on behind it.

## Modes and fallback

`Source.compat` is the only switch. Small differences test it in place. Where the rules differ a lot (moving to the
next token, spaces in plain scalars) there are two functions, and the compat one follows PyYAML line by line. Rules
that scan a piece of text again pass the mode on. Config files are always scanned as compat.

If the fixed check fails, a second scanner and parser run in compat mode. If they pass, their tokens go to the linter.
If not, the first scanner's tokens and error are still there. So a file is scanned once, or twice if it has an error
in fixed mode, and never again for the rules.

## Threads

Each thread takes the next file number from a shared counter, lints that file and sends back finished output. The main
thread writes the results in order, keeping early ones in a map. It stops at the first file that can't be read. The
config is shared and never changes. Everything else belongs to one file, so nothing can leak between files.

## Config

`config/value.rs` builds values as `yaml.safe_load` does, in a list with numbers as references. That is needed because
an alias makes two rules share one mapping, and both yamllint's defaults and `extends` change mappings in place.

## Traps

- **Three kinds of line.** The scanner counts `\r`, and in compat also U+0085, U+2028 and U+2029. Line rules split at
  `\n` only. Ignore patterns use Python's `splitlines()`, which has even more.
- **Leftover problems.** yamllint only prints problems when a line ends. Those found after the last line are lost.
- **Crashes.** Where yamllint's rule would crash, the rule reports nothing for that token, including what it had already
  found there, and its state stays as it was before the token (D21).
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
- **Speed.** Things that look at the text again for every token or line can become quadratic. The scanner caches such
  answers (`edge`, `low_line`), and expired keys are dropped from the front of a queue.
