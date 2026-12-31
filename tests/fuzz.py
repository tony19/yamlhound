"""Deterministic mutated cases. The same seed gives the same cases.

  tests/fuzz.py SEED COUNT     write .cache/cases/fuzz-*.jsonl
  tests/fuzz.py --show NAME    print one case

run.py and check.py build the cases they need themselves.
"""

import codecs
import hashlib
import json
import os
import random
import re
import sys

import cases
import execute
import extra

INTS = [0, 1, 2, 3, 4, 8, -1]
BOOLS = [True, False]
PATTERNS = 'patterns'    # stands for random_patterns()
# Every option of every rule. test_harness.py checks this against yamllint.
OPTIONS = {
    'anchors': {'forbid-undeclared-aliases': BOOLS,
                'forbid-duplicated-anchors': BOOLS,
                'forbid-unused-anchors': BOOLS},
    'braces': {'forbid': [True, False, 'non-empty'],
               'min-spaces-inside': INTS, 'max-spaces-inside': INTS,
               'min-spaces-inside-empty': INTS,
               'max-spaces-inside-empty': INTS},
    'colons': {'max-spaces-before': INTS, 'max-spaces-after': INTS},
    'commas': {'max-spaces-before': INTS, 'min-spaces-after': INTS,
               'max-spaces-after': INTS},
    'comments': {'require-starting-space': BOOLS, 'ignore-shebangs': BOOLS,
                 'min-spaces-from-content': INTS},
    'comments-indentation': {},
    'document-end': {'present': BOOLS},
    'document-start': {'present': BOOLS},
    'empty-lines': {'max': INTS, 'max-start': INTS, 'max-end': INTS},
    'empty-values': {'forbid-in-block-mappings': BOOLS,
                     'forbid-in-flow-mappings': BOOLS,
                     'forbid-in-block-sequences': BOOLS},
    'float-values': {'require-numeral-before-decimal': BOOLS,
                     'forbid-scientific-notation': BOOLS,
                     'forbid-nan': BOOLS, 'forbid-inf': BOOLS},
    'hyphens': {'max-spaces-after': INTS},
    'indentation': {'spaces': [1, 2, 3, 4, 8, 'consistent'],
                    'indent-sequences': [True, False, 'whatever',
                                         'consistent'],
                    'check-multi-line-strings': BOOLS},
    'key-duplicates': {'forbid-duplicated-merge-keys': BOOLS},
    'key-ordering': {'ignored-keys': PATTERNS},
    'line-length': {'max': [0, 5, 10, 20, 40, 80, -1],
                    'allow-non-breakable-words': BOOLS,
                    'allow-non-breakable-inline-mappings': BOOLS},
    'new-line-at-end-of-file': {},
    'new-lines': {'type': ['unix', 'dos', 'platform']},
    'octal-values': {'forbid-implicit-octal': BOOLS,
                     'forbid-explicit-octal': BOOLS},
    'quoted-strings': {'quote-type': ['any', 'single', 'double',
                                      'consistent'],
                       'required': [True, False, 'only-when-needed'],
                       'extra-required': PATTERNS, 'extra-allowed': PATTERNS,
                       'allow-quoted-quotes': BOOLS, 'check-keys': BOOLS},
    'trailing-spaces': {},
    'truthy': {'allowed-values': [
        [], ['true', 'false'], ['yes', 'no'], ['on', 'off', 'True'],
        ['YES', 'NO', 'y', 'n']], 'check-keys': BOOLS},
}
OPTIONS['brackets'] = OPTIONS['braces']

# From the behaviour spec: each fix, each known crash, and details of Python.
SNIPPETS = [
    b'key:\tv\n', b'a: b\t# note\n', b'a: 1\n\t\nb: 2\n', b'\ta: 1\n',
    b'-\t- a\n', b'a: x\ty\n', b'a: |\t\n  x\n', b'a: !!str\tx\n',
    'a: x\u0085y\nb:  1\n'.encode(), 'a: "x\u2028y"\nb:  1\n'.encode(),
    '# x\u2029y\nb:  1\n'.encode(), b'a: 1\rb:  2\r', b'[http://x/?a=1]\n',
    b'[::1]\n', b'{"a":1}\n', b'[?]\n', b'{?a: 1}\n', b'&a.b x\n',
    b'- &x a\n- *x: 2\n', b'- &x a\n- {*x:b}\n', b'[!!str]\n',
    b'{a: !!str}\n', b'[!a,!b]\n', b'a: !If[x, y]\n', b'a: !a#b c\n',
    b'%TAG !e! tag:a#b,2000:\n---\n!e!x y\n',
    '---\na\n---\n\ufeffb: 1\n'.encode(), '"a"\n\ufeff---\nb\n'.encode(),
    b'a: 1\n...\nb: 2\n', b'...\n', b'{a\n b: 1}\n',
    b'{' + b'k' * 1030 + b': 1}\n', b'[' + b'k' * 1030 + b': 1]\n',
    b'k' * 1030 + b': 1\n', b'--- |\nfoo\n', b'a: "\x7f"\n',
    'a: "\u0080\u009f"\n'.encode(), 'a: \u0080\n'.encode(),
    b'%FOO.BAR x\n---\na\n', b'{: b}\n', b': b\n', b'&a: x\n',
    b'a: \xff\n', b'a: \x01\n', b'a: \x00\n', b']\n', b'}\n', b'a: ]\n- b\n',
    b'# yamllint disable-file\n\xff\n', b'a: 1\n' + b'#' * 200,
    b'"\\U00110000"\n', b'"\\ud800"\n', b'"\\ud83d\\ude00"\n',
    b'a: 0o17\nb: 017\nc: .5e3\nd: .NaN\n', b'!%ff x\n', b'!%c3%a9 x\n',
    b'%YAML 1.1\n---\nyes: on\n', b'%YAML 1.2\n---\nyes: on\n',
    b'%YAML 2.0\n---\na\n', b'a: *b\n', b'a: &b 1\na: 2\n<<: *b\n<<: *b\n',
    b'? a\n: b\n?  c\n:  d\n', b'a: "x\n  y"\n', b"a: 'it''s'\n", b'',
    b'\n', b'\n\n\n\n', b' ', b'\r\n\r\n\r\n\r\n', b'#!/bin/sh\n#a\n',
    b'%', b'"', b"'", b'a: |3\n x\n', b'a: >-9+\n x\n', b'@a\n', b'`a`\n',
    b'"\\q"\n', b'"\\x4"\n', b'a: "\\\n  b"\n', b'- a\n b\n', b'a:\n- b\n c',
]
CHARS = ['\t', '\u0085', '\u2028', '\u2029', '\ufeff', '\u00a0', '\u200b',
         '\x7f', '\x80', '\x9f', '\x00', '\x01', '\x1b', '\x0b', '\x0c',
         'é', 'e\u0301', '中', '😀', '\ufffe', '\uffff', '\ue000', '\u202e',
         '٣', 'İ', 'ß', "'", '"', '\\']
TOKENS = ['[', ']', '{', '}', ',', ':', ': ', '- ', '? ', '#', ' #', '&a ',
          '*a ', '!!str ', '!a', '|', '>', '|2-', '---\n', '...\n', '%YAML ',
          '\n', '\r', '\r\n', '  ', ' ', '<<: ', '"', "'", '\\x41', '\\u',
          'yes', 'null', '~', '017', '0o7', '.5', '.inf', '1e3', '@', '`',
          '%', '\\', '!<x> ', 'a: b\n', '- a\n', '{}', '[]', '{a: b}']
# Values that rules look at more closely than others.
VALUES = ['.5', '-.5e3', '1e3', '1.5E-2', '.NaN', '.nan', '.inf', '-.INF', '010',
          '0o10', '08', '0b1', '0x1f', '1_000', '12:30', 'yes', 'No', 'on',
          'TRUE', 'False', 'y', '~', 'null', '""', "''", '"yes"', "'010'",
          '"a b"', "'it''s'", '"\\n"', 'http://a.b/c?d=%20#e', 'foo', '2001-01-01',
          '=', '<<', '&a x', '*a', '&b', '*b', '!!int 010', '! x', 'x' * 90]
BAD_BYTES = [b'\xff', b'\xc3', b'\xe2\x80', b'\xed\xa0\x80', b'\xc0\xaf',
             b'\xf4\x90\x80\x80', b'\xf0\x9f', b'\x80', b'\xfe\xff']
UTF = [('utf-16-le', codecs.BOM_UTF16_LE), ('utf-16-be', codecs.BOM_UTF16_BE),
       ('utf-32-le', codecs.BOM_UTF32_LE), ('utf-32-be', codecs.BOM_UTF32_BE)]


def flow(value):
    """A value as YAML that also shows it in the plainest way."""
    if isinstance(value, bool):
        return 'true' if value else 'false'
    return json.dumps(value, ensure_ascii=False)


# Regular expressions, by the grammar in reference/REGEX.md

ATOMS = ['a', 'b', 'e', '1', 'é', '😀', ' ', '/', ':', '.', '-', '{', '}', ']',
         r'\d', r'\w', r'\s', r'\D', r'\W', r'\S', r'\t', r'\n', r'\x61',
         r'\u00e9', r'\u2028', r'\ud800', r'\.', r'\-', r'\/', r'\ ',
         '{{', 'a{x}', 'a{', 'a{ 1}', '{}']
IN_SET = ['a', 'b', '1', 'a-z', '0-9', 'A-Z', r'\d', r'\w', r'\s', r'\W', r'\S',
          r'\D', r'\x41-\u005A', r'\]', '[', '&&', '||', '~~', '+--', '.', '$',
          '^', 'é', '😀-😂', r'\x5d', r'\n', '{', ':', ':alpha:']
EDGES = ['^', '$', r'\b', r'\A']
REPEATS = ['*', '+', '?', '{2}', '{1,}', '{,2}', '{1,3}', '{,}', '*?', '+?',
           '??', '{0,2}?']


def random_regex(rng, depth=0):
    """Nearly always one that the ports support."""
    if depth == 0 and rng.random() < 0.02:
        return rng.choice(sorted(extra.UNSUPPORTED_REGEX.values()))
    text = ''
    for _ in range(rng.choice([0, 1, 1, 2, 2, 3])):
        kind = rng.random()
        if kind < 0.2:
            text += rng.choice(EDGES)
            continue
        if kind < 0.35 and depth < 2:
            text += (rng.choice(['(', '(?:']) + random_regex(rng, depth + 1) +
                     ')')
            text += rng.choice(['', '', '?', '{0,2}'])
            continue
        if kind < 0.6:
            chosen = ''.join(rng.sample(IN_SET, rng.choice([1, 2, 3])))
            if chosen[0] == '^':        # would mean "not"
                chosen = 'a' + chosen
            text += (rng.choice(['[', '[^', '[]', '[-']) + chosen +
                     rng.choice(['', '-']) + ']')
        else:
            text += rng.choice(ATOMS)
        if rng.random() < 0.3:
            text += rng.choice(REPEATS)
    if rng.random() < 0.15:
        text += '|' + random_regex(rng, depth + 1)
    return text


def is_slow(pattern):
    """Python can need minutes for a long key if * and + meet each other."""
    endless = len(re.findall(r'[^\\\[][*+]|,\}', pattern))
    return endless > 1 or endless == 1 and '){0,2}' in pattern


def random_patterns(rng):
    found = [random_regex(rng) for _ in range(rng.choice([0, 1, 1, 2, 3]))]
    return [p for p in found if not is_slow(p)]


def random_config(rng, base='any'):
    lines = []
    if base == 'any':
        base = rng.choice(['default', 'default', 'relaxed', None])
    if base:
        lines.append(f'extends: {base}')
    if rng.random() < 0.03:
        lines.append(rng.choice([
            'ignore: "in.*"', 'ignore: ["*.yaml", "!in.yaml"]',
            'ignore: |\n  /in.yaml', 'locale: C', 'yaml-files: ["*.txt"]',
            'unknown: 1', 'compat: true', 'compat: false']))
    rules = rng.sample(sorted(OPTIONS), rng.choice([1, 3, 8, 23]))
    lines.append('rules:')
    lines += [random_rule(rng, rule) for rule in rules]
    return '\n'.join(lines) + '\n'


def random_rule(rng, rule):
    if rng.random() < 0.15:
        return f'  {rule}: {rng.choice(["enable", "disable"])}'
    options = dict(OPTIONS[rule])
    chosen = {}
    for name in rng.sample(sorted(options), len(options)):
        if rng.random() < 0.6:
            chosen[name] = (
                random_patterns(rng) if options[name] is PATTERNS
                else rng.choice(options[name]))
    if rule == 'quoted-strings' and rng.random() < 0.99:
        fix_quoted(chosen)
    text = [f'{k}: {flow(v)}' for k, v in chosen.items()]
    if rng.random() < 0.3:
        text.append(f'level: {rng.choice(["error", "warning"])}')
    if rng.random() < 0.02:
        text.append('ignore: ["in.yaml"]')
    if rng.random() < 0.004:
        text.append(rng.choice([
            'level: bad', 'nope: 1', 'max: true', 'max: 0o17',
            'max: 1.5', 'present: 1', 'spaces: null']))
    return f'  {rule}: {{{", ".join(text)}}}'


def fix_quoted(chosen):
    """Drop the options that yamllint refuses together."""
    required = chosen.get('required', True)
    if required is True:
        chosen.pop('extra-required', None)
    if required != 'only-when-needed':
        chosen.pop('extra-allowed', None)


def spot(rng, data):
    """A position, often next to something that matters to YAML."""
    if data and rng.random() < 0.5:
        for _ in range(8):
            i = rng.randrange(len(data))
            if data[i] in ':-[]{},#&*!|>\'"%?\n':
                return i + rng.randrange(2)
    return rng.randrange(len(data) + 1)


def insert(rng, text, options):
    i = spot(rng, text)
    return text[:i] + rng.choice(options) + text[i:]


def edit_line(rng, text, change):
    lines = text.split('\n')
    i = rng.randrange(len(lines))
    lines[i:i + 1] = change(lines[i], lines)
    return '\n'.join(lines)


def m_indent(rng, text):
    by = rng.choice([-2, -1, 1, 2, 4])

    def change(line, _lines):
        return [' ' * by + line if by > 0 else
                line[min(-by, len(line) - len(line.lstrip(' '))):]]
    return edit_line(rng, text, change)


def m_tab_indent(rng, text):
    return edit_line(rng, text, lambda line, _: [
        '\t' + (line.lstrip(' ') if rng.random() < 0.5 else line)])


def m_space_to_tab(rng, text):
    places = [i for i, c in enumerate(text) if c == ' ']
    if not places:
        return text + '\t'
    i = rng.choice(places)
    return text[:i] + '\t' + text[i + 1:]


def m_swap(rng, text):
    """Swap two words, with the white space between words kept."""
    words = text.split(' ')
    i, j = rng.randrange(len(words)), rng.randrange(len(words))
    words[i], words[j] = words[j], words[i]
    return ' '.join(words)


def m_value(rng, text):
    words = list(re.finditer(r'[^\s:,\[\]{}]+', text))
    for _ in range(rng.choice([1, 2, 4])):
        if words:
            word = words.pop(rng.randrange(len(words)))
            text = text[:word.start()] + rng.choice(VALUES) + text[word.end():]
            words = [w for w in words if w.end() <= word.start()]
    return text


def m_delete(rng, text):
    i = rng.randrange(len(text) + 1)
    return text[:i] + text[i + rng.choice([1, 1, 1, 2, 5, 20]):]


def m_repeat_line(rng, text):
    return edit_line(rng, text, lambda line, _: [line] * rng.choice([2, 2, 4]))


def m_move_line(rng, text):
    return edit_line(rng, text, lambda _, lines: [rng.choice(lines)])


def m_newlines(rng, text):
    text = text.replace('\r\n', '\n')
    new = rng.choice(['\r\n', '\r', '\u0085', '\n\n'])
    if rng.random() < 0.5:
        return text.replace('\n', new)
    return text.replace('\n', new, rng.randrange(1, 4))


def m_comment(rng, text):
    rule, other = rng.sample(sorted(OPTIONS), 2)
    both = f'rule:{rule} rule:{other}'
    comment = rng.choice([
        f'# yamllint disable {both}', f'# yamllint enable {both}',
        f'# yamllint disable-line {both}',
        '# yamllint disable', '# yamllint enable', '# yamllint disable-line',
        f'# yamllint disable rule:{rule}', f'# yamllint enable rule:{rule}',
        f'# yamllint disable-line rule:{rule}', '# yamllint disable-file',
        f'# yamllint disable rule:{rule} rule:nope', '# yamllint disable  ',
        '#yamllint disable', '# yamllint disable rule:', '# x', '#x', '#'])
    if rng.random() < 0.1:
        return comment + '\n' + text
    return edit_line(rng, text, lambda line, _: rng.choice([
        [' ' * rng.randrange(5) + comment, line], [f'{line} {comment}'],
        [f'{line}  {comment}']]))


def m_end(rng, text):
    return rng.choice([text.rstrip('\n'), text + '\n', text + '\n\n\n',
                       text + '  ', text + '#', text[:len(text) // 2]])


def m_wrap(rng, text):
    """Put the document inside another structure."""
    kind = rng.randrange(3)
    if kind == 0:
        return 'k:\n' + ''.join('  ' + x for x in text.splitlines(True))
    if kind == 1:
        return '- ' + '  '.join(text.splitlines(True))
    return f'{text}\n---\n{text}'


def characters(rng, count):
    """Text of that many characters, some of them beyond U+FFFF."""
    if rng.random() < 0.3:
        return rng.choice('aé中😀') * count
    return ''.join(rng.choices('ab é中😀', [6, 6, 1, 2, 1, 2], k=count - 2)
                   ).join('ab')


def m_long_key(rng, text):
    """A key near the limit of 1,024 characters."""
    key = characters(rng, 1024 + rng.randrange(-4, 5))
    if rng.random() < 0.2:
        i = rng.randrange(1, len(key))
        key = key[:i] + rng.choice(['\n  ', '\u2028', '\n\n ']) + key[i:]
    if rng.random() < 0.3:
        quote = rng.choice('"\'')
        key = quote + key[2:] + quote
    line = rng.choice(['{}: 1', '[{}: 1]', '[[{}: 1]]', '? {}\n: 1',
                       '- {}: 1', '&a {}: 1', '!!str {}: 1', '- {}',
                       '{{{}: 1}}', '{{a: 1, {}: 2}}', '[{{{}: 1}}]',
                       'k: {{{} : 1}}'])
    return edit_line(rng, text, lambda old, _: [old, line.format(key)])


def m_long_line(rng, text):
    """A line near one of the limits that random_config sets."""
    limit = rng.choice([10, 20, 40, 80, 80])

    def change(line, _lines):
        start = line + rng.choice([' # ', '', ' '])
        missing = limit + rng.randrange(-1, 3) - len(start)
        return [start + characters(rng, missing) if missing > 2 else line]
    return edit_line(rng, text, change)


TEXT = [m_value, m_value, m_value, m_indent, m_indent, m_tab_indent,
        m_space_to_tab, m_swap, m_delete, m_repeat_line, m_move_line,
        m_newlines, m_comment, m_comment, m_end, m_wrap, m_long_line,
        lambda rng, text: insert(rng, text, TOKENS),
        lambda rng, text: insert(rng, text, TOKENS),
        lambda rng, text: insert(rng, text, ['[', ']', '{', '}']),
        lambda rng, text: insert(rng, text, CHARS)]


def mutate_bytes(rng, data):
    i = rng.randrange(len(data) + 1)
    kind = rng.randrange(4)
    if kind == 0:
        return data[:i] + rng.choice(BAD_BYTES) + data[i:]
    if kind == 1:
        return data[:i] + bytes([rng.randrange(256)]) + data[i + 1:]
    if kind == 2:
        return data[:i] + data[i + 1:]
    return data[:i]


def mutate(rng, data):
    try:
        text = data.decode('utf-8')
    except UnicodeDecodeError:
        return mutate_bytes(rng, data)
    for _ in range(rng.choice([1, 1, 1, 2, 2, 3, 5])):
        text = rng.choice(TEXT)(rng, text)
    if rng.random() < 0.02:
        text = m_long_key(rng, text)
    if rng.random() < 0.08:
        name, bom = rng.choice(UTF)
        data = text.encode(name)
        if rng.random() < 0.5:
            data = bom + data
    else:
        data = text.encode('utf-8')
    if rng.random() < 0.08:
        data = mutate_bytes(rng, data)
    return data


# Folders

FOLDERS = ['', '', 'd/', 'd/', 'd/e/', 'd/e/f/', 'x y/', '.h/']
NAMES = ['a.yaml', 'b.yaml', 'c.yml', 'a.yml', 'D.yaml', '.yamllint', '-x.yaml',
         'é.yaml', 'a.yaml.txt', 'x.YAML', '[a].yaml', '!a.yaml', '#a.yaml']


def random_ignore(rng, paths):
    """Lines for ignore or yaml-files, often made from the real paths."""
    lines = []
    for _ in range(rng.choice([1, 1, 2, 3])):
        parts = rng.choice(paths).split('/')
        if rng.random() < 0.4:
            parts = parts[rng.randrange(len(parts)):]
        for i, part in enumerate(parts):
            if rng.random() < 0.35:
                parts[i] = rng.choice([
                    '*', '**', '?' + part[1:], part[:1] + '*', '*.yaml',
                    '[a-c]*', '[!a]*', '*' + part[-4:], '\\' + part])
        line = rng.choice(['', '', '/', '**/', '*/', './']) + '/'.join(parts)
        line += rng.choice(['', '', '', '/', '/**', '/*', ' ', '\\ '])
        lines.append(rng.choice(['', '', '', '!', '\\!', '# ']) + line)
    if len(lines) > 1 and rng.random() < 0.3:
        lines[-1] = '!' + lines[0]
    return lines


def ignore_option(rng, name, paths):
    lines = random_ignore(rng, paths)
    if rng.random() < 0.3 and name != 'yaml-files':
        return f'{name}: {flow(chr(10).join(lines))}'
    return f'{name}: {flow(lines)}'


def folder_config(rng, base, paths):
    text = random_config(rng, base)
    if rng.random() < 0.5:
        text = ignore_option(rng, 'ignore', paths) + '\n' + text
    if rng.random() < 0.15:
        text = ignore_option(rng, 'yaml-files', paths) + '\n' + text
    if rng.random() < 0.3:
        rule = rng.choice(sorted(OPTIONS))
        if f'  {rule}: ' not in text:
            option = ignore_option(rng, 'ignore', paths)
            text += f'  {rule}: {{{option}}}\n'
    if rng.random() < 0.15:
        text = f'compat: {rng.choice(["true", "false"])}\n' + text
    return text


def build_folder(rng, name, bases):
    """2 to 6 files, and a config that can extend up to 3 others."""
    paths = []
    count = rng.randrange(2, 7)
    while len(paths) < count:
        path = rng.choice(FOLDERS) + rng.choice(NAMES)
        if path not in paths and path != '.yamllint':
            paths.append(path)
    files = {p: cases.pack(mutate(rng, rng.choice(rng.choice(bases))))
             for p in paths}
    # The names have no extension, so that they aren't linted too.
    chain = ['own', *(f'base{i}' for i in range(rng.choice([0, 0, 1, 2, 3])))]
    for i, config in enumerate(chain):
        last = i == len(chain) - 1
        base = rng.choice(['default', 'relaxed', None]) if last else (
            './' + chain[i + 1])
        files[config] = cases.pack(folder_config(rng, base, paths))
    args = ['-c', 'own', '-f', rng.choice(
        ['parsable'] * 5 + ['standard', 'colored', 'github'])]
    for option, chance in ('-s', 0.1), ('--no-warnings', 0.1), (
            '--list-files', 0.15):
        if rng.random() < chance:
            args.append(option)
    if rng.random() < 0.6:
        args.append(rng.choice(['.', '.', './', cases.CASE_DIR]))
    else:
        named = [rng.choice(['', './']) + p for p in paths]
        if rng.random() < 0.2:
            named.insert(rng.randrange(len(named) + 1), 'none.yaml')
        args += ['--', *named]
    return cases.make(name, files, None, args)


def build_file(rng, name, bases):
    data = mutate(rng, rng.choice(rng.choice(bases)))
    args = ['-f', rng.choice(['parsable'] * 7 +
                             ['standard', 'colored', 'github'])]
    if rng.random() < 0.1:
        args.append(rng.choice(['-s', '--no-warnings']))
    case = cases.lint(name, data, random_config(rng), args)
    if rng.random() < 0.05:
        case['stdin'] = case['files'].pop('in.yaml')
        case['args'][-1] = '-'
    return case


# Small documents with many tags, anchors and aliases, mostly valid

PROPERTIES = ['!t', '&a', '!!str', '&b', '&a !t', '!t &b', '!', '&a\n   !t']
KEYS = ['a', 'b', 'b', 'c', 'd', '"a"', '*a ', '[a]', '']
SMALL = [' 1', ' x y', ' []', ' *a', ' [&a x, !t y]', ' {b: !t , *a : 1}']


class Block:
    """Each document has its own habits, or all would look the same."""

    def __init__(self, rng):
        self.rng = rng
        self.properties = rng.sample(PROPERTIES[:rng.choice([4, 8])], 2)
        self.chance = rng.choice([0.2, 0.5, 0.8])
        self.empty = rng.choice([0.2, 0.5, 0.8])
        self.keys = KEYS[:rng.choice([5, 5, 9])]
        self.text = self.block(0, rng.choice([1, 1, 2, 3]), False)

    def property(self, chance):
        if self.rng.random() < chance:
            return self.rng.choice(self.properties)
        return ''

    def value(self, indent, depth, sequence):
        """What follows a hyphen, if it is in a sequence, or a colon."""
        rng = self.rng
        text = self.property(self.chance)
        text = ' ' + text if text else ''
        if depth == 0 or rng.random() < 0.5:
            if rng.random() < self.empty:
                return text + '\n'
            space = '\n' + ' ' * indent + '  '
            return text + rng.choice([*SMALL, f'{space}x', f' |{space}x']) + '\n'
        if sequence and not text and rng.random() < 0.5:
            inner = self.block(indent + 2, depth - 1, rng.random() < 0.4)
            return ' ' + inner[indent + 2:]
        if not sequence and rng.random() < 0.6:
            return text + '\n' + self.block(indent, depth - 1, True)
        return text + '\n' + self.block(indent + rng.choice([1, 2, 2, 2, 4]),
                                        depth - 1, rng.random() < 0.4)

    def block(self, indent, depth, sequence):
        rng, text = self.rng, ''
        for _ in range(rng.choice([1, 2, 2, 3])):
            start = '-'
            if not sequence:
                start = self.property(self.chance / 4)
                start += (' ' if start else '') + rng.choice(self.keys) + ':'
                if rng.random() < 0.05:
                    start = f'? {start[:-1]}\n{" " * indent}:'
            wrong = rng.choice([-1, 1]) if rng.random() < 0.01 else 0
            text += (' ' * (indent + wrong) + start +
                     self.value(indent, depth, sequence))
        return text


def build_block(rng, name):
    data = Block(rng).text.encode()
    if rng.random() < 0.1:
        data = mutate(rng, data)
    rules = ['indentation', *rng.sample(
        sorted(set(OPTIONS) - {'indentation'}), rng.choice([0, 0, 1, 2]))]
    lines = [random_rule(rng, rule) for rule in rules]
    lines[0] = lines[0].replace('disable', 'enable')
    return cases.lint(name, data, '\n'.join(['rules:', *lines]) + '\n')


# Regular expressions with groups in groups

def nested_regex(rng):
    """A few groups with anything in them, or many simple ones.

    Python would need years for many groups if the match can fail late, so
    those have no "$" and nothing that can be empty.
    """
    kind = rng.choice(['deep', 'whole', 'part'])
    repeats = ['', '*', '+', '+', '?', '{1,}', '{,}', '+?', '*?']
    starts, ends = ['b|', 'a', '^', r'\b'], ['|b', 'b']
    if kind == 'deep':
        text = rng.choice(['a', '[ab]', 'ab', '.', r'\w'])
        repeats = ['', rng.choice(repeats)]
        depth = rng.randrange(4, 51)
    else:
        text = rng.choice(['a', 'b', '[ab]', 'ab', 'a|b', '.', r'\w'])
        depth = rng.choice([1, 2, 2, 2, 3])
        if kind == 'part':
            starts.append('|')
            ends += ['|', '$']
    for _ in range(depth):
        start, end, repeat = rng.choice(['(', '(?:']), '', rng.choice(repeats)
        if kind != 'deep':
            if rng.random() < 0.6:
                low = rng.randrange(4)
                repeat = rng.choice([f'{{{low}}}', f'{{{low},}}',
                                     f'{{{low},{low + rng.randrange(3)}}}'])
            if rng.random() < 0.4:
                start += rng.choice(starts)
            if rng.random() < 0.4:
                end = rng.choice(ends)
        text = f'{start}{text}{end}){repeat}'
    return {'deep': f'b{text}', 'whole': f'^{text}$', 'part': text}[kind]


def build_nested_regex(rng, name):
    """Shows which keys a pattern matches: only the others are reported."""
    pattern = nested_regex(rng)
    texts = ['a' * n for n in range(7)] + [
        ''.join(rng.choices('aab ', k=rng.randrange(1, 7))) for _ in range(12)]
    data = ''.join(f'- {{"~": 1, "{text}": 1}}\n' for text in texts)
    return cases.lint(name, data, 'rules: {key-ordering: {ignored-keys: '
                      f'[{flow(pattern)}]}}}}\n')


def build_one(seed, index, bases):
    rng = random.Random(f'{seed}:{index}')
    name = f'fuzz/{seed}/{index}'
    # The first cases of each seed are the snippets, unchanged.
    if index < len(SNIPPETS):
        case = cases.lint(name, SNIPPETS[index], random_config(rng))
    elif (kind := rng.random()) < 0.1:
        case = build_folder(rng, name, bases)
    elif kind < 0.2:
        case = build_block(rng, name)
    elif kind < 0.23:
        case = build_nested_regex(rng, name)
    else:
        case = build_file(rng, name, bases)
    configs = [case['config'] or '', *(
        c.get('t', '') for p, c in case['files'].items() if '.' not in p)]
    if any(flow(pattern) in config for config in configs
           for pattern in extra.UNSUPPORTED_REGEX.values()):
        case['differs'] = extra.REGEX
    return case


def load_bases():
    """Inputs to mutate, in groups that are chosen equally often."""
    groups = [SNIPPETS]
    for name in ('yamllint', 'suite', 'corpus'):
        path = os.path.join(cases.CASES, name + '.jsonl')
        found = {}
        for case in cases.load(path):
            if list(case['files']) == ['in.yaml']:
                data = cases.get_input(case)
                if len(data) <= 4000:
                    found[data] = None
        groups.append(list(found))
    return groups


def build(seed, count):
    bases = load_bases()
    return [build_one(seed, i, bases) for i in range(count)]


def load_or_build(seed, count):
    """Cases are saved, because making 20,000 takes some seconds."""
    version = hashlib.sha256()
    for path in [__file__, cases.__file__, extra.__file__, *(
            os.path.join(cases.CASES, n + '.jsonl')
            for n in ('yamllint', 'suite', 'corpus'))]:
        if not os.path.exists(path):
            raise execute.Unusable(f'{path} does not exist. Run '
                                   'tests/extract.py first.')
        with open(path, 'rb') as f:
            version.update(hashlib.sha256(f.read()).digest())
    execute.remove_old(os.path.join(cases.CASES, 'fuzz-*'))
    path = os.path.join(
        cases.CASES, f'fuzz-{seed}-{count}-{version.hexdigest()[:12]}.jsonl')
    if not os.path.exists(path):
        cases.save(path, build(seed, count))
    os.utime(path)      # still in use, see remove_old
    return cases.load(path)


def main():
    if sys.argv[1] == '--show':
        seed, index = sys.argv[2].split('/')[1:]
        case = build_one(int(seed), int(index), load_bases())
        print(json.dumps(case, indent=1, ensure_ascii=False))
        return
    print(len(load_or_build(int(sys.argv[1]), int(sys.argv[2]))), 'cases')


if __name__ == '__main__':
    main()
