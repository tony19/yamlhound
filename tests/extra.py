"""Cases written by hand, for what the other sets don't reach.

Every group exists because a planted bug, or a line of the spec, was not
covered. The documents for the fixes are in extra_docs.py. To see one case:

  .cache/ref/bin/python tests/extra.py --show NAME
"""

import json
import sys

import cases
from cases import CASE_DIR, pack
from extra_docs import DOCUMENTS

PARSABLE = ('-f', 'parsable')
DEFAULT = 'extends: default\n'
COLONS = 'rules: {colons: enable}\n'
START = 'rules: {document-start: enable}\n'
BAD = 'a:  1\n'
GOOD = '---\na: 1\n'
WARNING = 'a: 1\n'
TAB = '---\na:\tb\n'       # a syntax error in compat only

NEW_OPTION = 'the original has no such option (behaviour, section 1)'
REGEX = 'the ports accept fewer regular expressions (behaviour, section 5)'
ENCODING = 'the ports accept fewer encodings (behaviour, section 5)'
LOCALE = 'only C and POSIX work as locale (behaviour, section 5)'
EXTENDS = 'where the original stops depends on its stack (DECISIONS.md, D24)'
MERGE = 'the ports limit merge keys in the config (DECISIONS.md, D32)'
USER = 'the ports do not look up other users (DECISIONS.md, D33)'
COMPAT_KEY = 'the original ignores compat in the config (behaviour, section 1)'

CASES = []


def add(case):
    CASES.append({**case, 'name': 'extra/' + case['name']})


def one(name, data, config=DEFAULT, args=PARSABLE, **more):
    """One input file."""
    add(cases.lint(name, data, config, args, **more))


def table(group, config, documents, **more):
    for name, data in documents.items():
        one(f'{group}/{name}', data, config, **more)


def many(name, files, args, config=None, stdin=None, **more):
    """Any files. The content is text, bytes or what cases.py describes."""
    files = {path: content if isinstance(content, dict) else pack(content)
             for path, content in files.items()}
    add(cases.make(name, files, config, args,
                   stdin=None if stdin is None else pack(stdin), **more))


def rule(name, **options):
    """Config with one rule. Underscores in options stand for hyphens."""
    options = {k.replace('_', '-'): v for k, v in options.items()}
    text = json.dumps({name: options or 'enable'}, ensure_ascii=False)
    return f'rules: {text}\n'


# Documents

# With this, the differences between the modes show up in many rules.
DETAIL = '''\
rules:
  line-length: {max: 10, allow-non-breakable-inline-mappings: true}
  quoted-strings: {required: only-when-needed}
  colons: enable
  indentation: {check-multi-line-strings: true}
  comments: enable
  key-duplicates: enable
  empty-lines: enable
'''
ALL = '''\
extends: default
rules:
  quoted-strings: {required: only-when-needed}
  key-ordering: enable
  line-length: {allow-non-breakable-inline-mappings: true}
  octal-values: enable
  float-values: enable
  document-end: enable
  empty-values: enable
  anchors: {forbid-unused-anchors: true}
'''


def documents():
    for group, found in DOCUMENTS.items():
        table(f'default/{group}', DEFAULT, found)
        table(f'detail/{group}', DETAIL, found)
    # The original stops with a traceback on most of these.
    table('crash', ALL, {
        'stray': 'a: 1\n]\nb:  "x"\nc: [ "y"]\n',
        'stray-brace': '- a\n}\n- "b"\n',
        'stray-first': ']\n[ a]\n',
        'hashes-at-end': 'a:  1\n' + '#' * 90,
        'hashes': 'a:  1\n' + '#' * 90 + '\n',
        'big-escape': '---\na:  "\\U00110000"\nb:  1\n',
        'big-escape-long': '---\na: "\\U00110000' + 'x' * 90 + '"\n',
        'utf8': b'---\n\xc3\xa9: 1\na:  \xff\n',
        'utf8-after-cr': b'a: 1\r\xc3\xa9\xe2\x82',
        'utf8-no-rules-before': b'a: 1\n\xff',
        'control': '---\na:  1\nb: \x07\n',
        'control-after-error': 'a: [\n\x07\n',
        'surrogates': '---\n"\\ud800": 1\n"\\ud800": 2\n'
                      '"\\udc80": 1\n"\\udc80": 2\n',
        'fffe': 'a: \ufffe\n'})
    table('no-rules', 'rules: {}\n', {'utf8': b'\xff', 'control': '\x07'})
    many('crash/then-other-files',
         {'a.yaml': b'a:  \xff\n', 'b.yaml': BAD, 'c.yaml': 'a: \x07\n',
          'd.yaml': BAD},
         [*PARSABLE, 'a.yaml', 'b.yaml', 'c.yaml', 'd.yaml'], DEFAULT)


def scanner():
    for n in range(1022, 1027):
        for kind, char in ('ascii', 'a'), ('two-bytes', 'é'), ('emoji', '😀'):
            table(f'key-length/{kind}-{n}', COLONS, {
                'block': char * n + ': 1\n',
                'sequence': f'[{char * n}: 1]\n',
                'mapping': f'{{{char * n}: 1}}\n'})
    for n in range(1020, 1028):
        table(f'key-length/{n}', COLONS, {
            'mixed': 'é' * (n // 2) + 'a' * (n - n // 2) + ': 1\n',
            'quoted': '"' + 'é' * n + '": 1\n'})
    for n in (127, 128, 129, 200):
        one(f'deep/flow-{n}', '[' * n + ']' * n + '\n',
            rule('brackets', max_spaces_inside=0))
        one(f'deep/block-{n}', '- ' * n + 'a\n',
            'rules: {hyphens: enable, indentation: enable}\n')
    for i, version in enumerate((
            '1.2', '01.02', '4294967297.2', '1.4294967298',
            '1.18446744073709551618', '1.' + '2' * 400)):
        one(f'version/{i}', f'%YAML {version}\n---\nyes: on\ntrue: false\n',
            rule('truthy'))
    for i, tag in enumerate((
            '%ff', '%c3', '%c3%28', '%e2%28%a1', '%f0%9f', '%ed%a0%80',
            '%c0%af', '%e4%b8%ad%', '%f4%90%80%80', 'a%80b', '%C3%A9', '%4')):
        one(f'tag-escape/{i}', f'---\na: !{tag} x\n')
    # Messages show the character as Python's repr does.
    for i, char in enumerate('\'"\\\xa0\xad\u200b\u3000\u202e\ufeff\U000e0001'
                             'é😀\ue000\u0378\u2028'):
        table(f'repr/{i}', DEFAULT, {
            'anchor': f'---\na: &{char} b\n',
            'escape': f'---\na: "\\{char}"\n',
            'hex': f'---\na: "\\x{char}1"\n',
            'directive': f'%YAML 1.1{char}\n---\n'})
    one('repr/both-quotes', '---\na: &\'" b\n')
    escapes = ''.join(f'- "\\{c}"\n' for c in '0abt\tnvfre "\\/N_LP\t')
    one('escapes', '---\n' + escapes, DEFAULT +
        'rules: {quoted-strings: {required: only-when-needed}, '
        'trailing-spaces: disable}\n')
    table('same-key', DEFAULT, {
        'escaped': '"\\e": 1\n"\\x1b": 2\n"\\N": 1\n"\\x85": 1\n"\\v": 1\n',
        'folded': '? a\n  b\n: 1\n"a b": 2\n? a\n\n  b\n: 1\n"a\\nb": 2\n'
                  '"a  b": 1\na  b: 2\n',
        'block': '? |\n  a\n: 1\n"a\\n": 2\n? >-\n  a\n  b\n: 1\na b: 2\n'
                 '? |+\n  a\n\n: 1\n"a\\n\\n": 2\n'})
    table('line-breaks', DEFAULT, {
        'bom': '---\n{"\ufeffa": 1,b:  2}\n',
        'bom-in-quotes': '---\n"\ufeffa":  1  \n',
        'comment': '---\n# x\u2029a: 1\nb:  1\n',
        'key': '---\n"x\u2028y":  1\n',
        'quoted': '---\n"x\u0085 y":  1\nb:  1\n',
        'crlf': '---\r\na:  1 \r\n\r\n\r\n\r\nb: x\r\n',
        'lone-cr': '---\ra:  1 \r\rb:  2 \r',
        'mixed': '---\r\na:  1\nb:  2\r\r\n\n\r\n',
        'crlf-first': '\r\na: 1\n',
        'lf-crlf': '\n\r\n\n\r\n\r\n'})
    one('line-breaks/column', 'a: "x\u2028y"\nb:  1\n', COLONS)
    # Fixed mode skips a BOM at the start of a line, but not everywhere.
    for i, before in enumerate((
            '', '\n', '# x\n', '---\n', 'a\n...\n', 'a\n', 'a: b\n', 'a:\n',
            '"a"\n', '"a\n', '[\n', '|\n', '>\n', '- |\n', '|\n a\n', 'a: |\n',
            ' ', 'a: ', '- ', '\ufeff')):
        table(f'bom/{i}', DEFAULT, {
            str(k): f'{before}\ufeff{rest}' for k, rest in enumerate((
                '', '\t', '\ta', ' a\n', ' b: 1\n', '# c\n', '- b\n', '--- b\n',
                'b:  1\n', '"b"\n', '\n', '\n\t', '%YAML 1.1\n---\n'))})
    table('block-scalar', DEFAULT, {
        'blank-first': '---\na: |\n     \n  b\n',
        'blank-too-long': '---\na: |\n      \n   b\n  c\nd:  1\n',
        'blank-one-longer': '---\na: |\n   \n  b\nc:  1\n',
        'comment-after-separator': '---\na: |\n  b\n\u2028\n#c\nb: 1\n',
        'indent-0': '---\na: |0\n  b\n',
        'indent-1': '---\na: |1\n  b\n c\n',
        'indent-2': '---\n- - |2\n    b\n    c\n',
        'unfinished': '---\na: |\n  b'})
    table('no-line-end', DEFAULT, {
        'comment': '---\na: 1 #b', 'hash': '---\na: 1\n#',
        'cr': '---\na: 1\r', 'not-ascii': '---\né: 中'})
    table('not-a-document-end', 'rules: {}\n', {
        'plain': '...x\n', 'after-quoted': '"a"\n...x: 1\n',
        'after-sequence': '- a\n...x\n', 'in-quotes': '"a\n...x"\n'})
    table('white-space', DEFAULT, {
        'vertical-tab': '---\na: 1 \x0b\n',
        'wide': '---\na: 1\u00a0\n# x\u2003\n# y\u3000 \n',
        'only': ' \t \n\t\n'})


def rules():
    # A skipped tag or anchor changes which token yamllint looks at next.
    table('indentation-skipped', 'rules: {indentation: enable}\n', {
        'tag': 'a: !t\n- !t\nb: !t\nb: 1\n',
        'anchor': 'a: &a\n- &b\nb: &c\nb: 1\n',
        'both': 'a: &a !t\n- !t &b\nb: !t &c\nb: 1\n',
        'nested': 'x:\n  a: !t\n  - !t\n  b: !t\n  b: 1\ny: !t\ny: 1\n'})
    # Fast paths that a port may get wrong: which keys and tokens an error
    # hides, and where a plain text ends.
    table('fast-scan', 'rules: {colons: enable, commas: enable}\n', {
        'long-key-with-boms': f'"{"\ufeff" * 600}{"x" * 600}": 1\n',
        'boms-before-error': '"\ufeff\ufeff": @\n',
        'old-keys': '{\n[a:  1,  b:  2]  @\n',
        'dropped-keys':
            f'[a:  1,  b:  2,{" " * 990}[c,{" " * 100}d,@\n',
        'unindented-keys': 'k:\n  {{{a\nb: 1}}: 1}\n'})
    table('fast-scan', rule('truthy'), {
        'space-before-nel': 'yes \x85\n', 'space-before-question': '[yes ?b]\n'})
    table('fast-scan', rule('key-duplicates'), {
        'escaped-keys': '"\\x61": {b: 1}\n"\\x61": 2\n'})
    table('fast-scan', rule('indentation'), {
        'only-escaped-break': 'a:\n - 1\n -\n        "\\\n  "\n'})
    table('fast-scan', rule('anchors', forbid_undeclared_aliases=True,
                            forbid_duplicated_anchors=True), {
        'alias-after-end': '- &a 1\n...\n- *a\n',
        'anchor-after-end': '- &a 1\n...\n- &a 1\n'})
    many('fast-ignore/range', {'abc.yaml': BAD, 'a[b]c.yaml': BAD},
         [*PARSABLE, 'abc.yaml', 'a[b]c.yaml'],
         f'{COLONS}ignore: ["a[b]c.yaml"]\n')
    ordering = rule('key-ordering')
    anchors = rule('anchors', forbid_unused_anchors=True,
                   forbid_duplicated_anchors=True)
    needed = rule('quoted-strings', required='only-when-needed')
    double = rule('quoted-strings', required='only-when-needed',
                  quote_type='double')
    inline = rule('line-length', max=10,
                  allow_non_breakable_inline_mappings=True)
    table('anchors', anchors, {
        'again': '- &b 1\n- &a 2\n- &b 3\n',
        'order': '- &z 1\n- &a 2\n---\n- &y 1\n- &b 2\n',
        'colon-in-flow': '[&c:d e, *c ]\n',
        'colon-in-mapping': '{&c:d e: 1, x: *c }\n',
        'colon': '- &c:d e\n- *c:d\n- [*c:d]\n',
        'dot': '- &a.b x\n',
        'colon-last': '- &c: x\n- *c\n'})
    table('key-ordering', ordering, {
        'emoji-first': '😀: 1\n\uff21: 2\n',
        'emoji-last': '\uff21: 1\n😀: 2\n',
        'twice': 'c: 1\na: 1\nb: 1\nd: 1\n',
        'after-two-strays': '{b: 1}\n]\n]\n{b: 1, a: 2}\n',
        'after-stray-in-line': '[]] [[{c: 1, b: 2, a: 1}]]\n',
        'after-stray': '- a\n]\n- [[{c: 1, b: 2, a: 2}]]\n'})
    # strcoll refuses a NUL, so the original stops where it compares one.
    keys = {'nul': '\\0', 'empty': '', 'a': 'a', 'a-nul': 'a\\0',
            'nul-a': '\\0a', 'one': '\\x01'}
    for name, first in keys.items():
        table(f'key-ordering/{name}', ordering, {
            other: f'"{first}": 1\n"{second}": 1\na: 1\n'
            for other, second in keys.items()})
        one(f'key-ordering/{name}-only', f'"{first}": 1\n', ordering)
    # A message with a newline, which can look like the next file.
    for name in ('parsable', 'standard', 'colored', 'github'):
        one(f'key-ordering/newline-{name}', "{a:,?!\n\n':", ordering,
            ['-f', name])
    table('key-stack', 'rules: {key-ordering: enable, '
                       'key-duplicates: enable}\n', {
        'stray-first': ']\n{b: 1, a: 2}\n',
        'stray': 'a: 1\n]\nb: {d: 1, c: 2, c: 3}\n',
        'stray-block': 'a: 1\n]\nb:\n  d: 1\n  c: 2\n  d: 2\n'})
    table('quoted', needed, {
        'comma-after-stray': '- a\n]\n- ["a,b"]\n',
        'comma-after-stray-first': ']\n- [\'a,b\', "c"]\n',
        'backslash-crlf': '---\r\na: "b\\\r\n  c"\r\né: "b\\\n  c"\r\n',
        'backslash': 'ééé: "b\\\n  c"\né: ["b\n c", "d"]\n',
        'question-flow': '[a, "b?c"]\n',
        'nel': '- "b\u0085"\n- "a?b"\n',
        'question': '["a?b"]\n',
        'tab': '- "x\\ty"\n- "a.b"\n',
        'anchor': '- "&a.b"\n',
        'tag': '- "!a#b"\n',
        'colons': '- ["::1"]\n',
        'directive': '- "%é"\n'})
    table('quoted-double', double, {
        'del': "- 'a\x7f'\n",
        'c1': "- 'a\u0080'\n- \"b\u009f\"\n",
        'tab': "- 'a\tb'\n- 'a?b'\n- '&a.b'\n"})
    one('quoted/question-is-a-key', '[?]\n---\n{?, b}\n---\n[?, ? a]\n',
        rule('quoted-strings'))
    one('quoted/consistent', '- "a"\n---\n- \'b\'\n...\n- \'c\'\n',
        rule('quoted-strings', quote_type='consistent'))
    table('inline-mapping', inline, {
        'tab': 'a:\t"http://xxxxxxxxx"\n',
        'anchor': 'a: &b.c http://xxxxxxxxx\n',
        'comment': 'a: "x"\t#yyyyyyyyyyyyy\n',
        'tag': 'a: !b#c http://xxxxxxxxx\n',
        'sequence': '- a:\thttp://xxxxxxxxx\n',
        'block': 'a: |\t\n  b: c?d\thttp://xxxxxxxxx\n',
        'key-with-space': 'x y:\thttp://xxxxxxxxxxx\n',
        'quoted-key': '"x y":\thttp://xxxxxxxxxxx\n',
        'quoted-anchor': '"x y": &a.b http://xxxxxxxxxxx\n',
        'nel-in-key': 'k: "a\u0085 b": c\n'})
    table('line-length', DEFAULT, {
        'emoji': '---\n# x ' + '😀' * 81 + '\n',
        'emoji-80': '---\n# x a ' + '😀' * 39 + ' ' + 'b' * 39 + '\n',
        'emoji-81': '---\n# x a ' + '😀' * 39 + ' ' + 'b' * 40 + '\n',
        'hashes': '######\n### x' + ' y' * 40 + '\n' + '#' * 90 + '\n- ' +
                  'x' * 80 + '\n-' + 'x' * 80 + ' y\n'})
    one('line-length/one-word', '### ' + 'x' * 90 + '\n', DEFAULT)
    one('line-length/inline-implies-words', '# ' + 'x' * 20 + '\n',
        rule('line-length', max=10, allow_non_breakable_words=False,
             allow_non_breakable_inline_mappings=True))
    one('line-length/hashes-at-end', 'k:  1\n' + '#' * 90,
        'rules: {line-length: enable, colons: enable}\n')
    one('float-values', '- -.nan\n- +.NaN\n- .nan\n- .NAN\n- .Nan\n- -.inf\n'
        '- .5\n- 5.\n- 1e3\n- 1.e+3\n- .e3\n',
        rule('float-values', forbid_nan=True, forbid_inf=True,
             forbid_scientific_notation=True,
             require_numeral_before_decimal=True))
    one('truthy/version-per-document', '%YAML 1.2\n---\nyes: 1\n---\nyes: 1\n'
        '...\n---\nyes: 1\n',
        rule('truthy', allowed_values=['no', 'false', 'NO']))
    one('truthy/sorted', 'on: 1\n',
        rule('truthy', allowed_values=['yes', 'YES', 'false']))
    one('indentation/sequences', 'a:\n- b\n-  c\n',
        rule('indentation', indent_sequences=True))
    table('indentation', rule('indentation', indent_sequences='consistent'), {
        'consistent-in': 'a:\n  - b\nc:\n- d\n',
        'consistent-out': 'a:\n- b\nc:\n  - d\n'})
    one('octal-values', '- 010\n- 0o10\n', rule('octal-values'))
    one('commas', '---\n[a\n, b\n ,c\n  ,  d]\n')
    one('shebang', '#!a\n#!b\n#\u00a0c\n#')
    one('new-lines/crlf', 'é: 1\r\n')
    one('new-lines/dos', 'é中: 1\n', rule('new-lines', type='dos'))
    one('comments/not-ascii', '---\né: 1 #中\n[中, #é\n b]\n')
    one('empty-lines/crlf', 'a: 1\r\n\r\n\r\nb: 1\r\n\r\n',
        rule('empty-lines', max=0, max_end=0))
    one('empty/all', '', DEFAULT + 'rules: {document-start: enable, '
        'document-end: enable, empty-lines: enable}\n')
    one('empty/document-start', '', START)
    one('empty/shorter-than-nothing', '', rule('line-length', max=-1))
    # The order of findings at one place, and of rules in the config.
    one('order/rules', 'a:  yes #b\n', 'rules: {truthy: enable, '
        'colons: enable, document-start: enable, comments: enable, '
        'anchors: enable}\n')
    one('order/extended', 'a:  yes #b  \n', DEFAULT +
        'rules: {truthy: {level: error}, trailing-spaces: enable, '
        'colons: {max-spaces-after: 1}, quoted-strings: enable}\n')
    # Two findings about the second a, at the same place.
    twice = 'b: 1\na: 1\na: 2\n'
    one('order/same-place', twice,
        'rules: {key-ordering: enable, key-duplicates: enable}\n')
    one('order/same-place-extended', twice,
        DEFAULT + 'rules: {key-ordering: enable}\n')
    one('order/levels', '---\na:  1 # x\n', DEFAULT + 'rules: {comments: '
        '{level: error}, truthy: disable, colons: enable}\n')
    table('order/syntax', DEFAULT, {
        'before': '---\na:  1\n b: [x\n',
        'between': '---\na: 1 #x\n  c: 2 \nd:  3\n',
        'same-line': '---\na:   b: c\n'})


def directives():
    two = 'rule:colons rule:truthy'
    for i, text in enumerate((
            f'# yamllint disable {two}\na:  yes\n'
            '# yamllint enable rule:truthy rule:colons\na:  yes\n',
            f'---\na:  yes  # yamllint disable-line {two}\nb:  yes\n',
            f'---\n# yamllint disable-line {two}\na:  yes\nb:  yes\n',
            '---\n# yamllint disable rule:nope\na:  yes\n',
            '---\n# yamllint disable rule:nope rule:colons\na:  yes\n'
            '# yamllint enable rule:nope\nb:  1\n',
            '---\n# x # yamllint disable\na:  yes\n',
            '---\na:  1  # yamllint disable\nb:  2\n',
            '---\n# yamllint disable-line\t\na:  1\n',
            '---\n#  yamllint disable\na:  1\n',
            '---\n# yamllint disable  rule:colons\na:  1\n',
            '---\n# yamllint disable rule:colons\u00a0\na:  1\n',
            '---\n# yamllint disable\r\na:  1\r\n',
            '---\n# yamllint disable-line rule:colons\n# x\na:  1\n',
            '---\n[a,b] : 1  # yamllint disable rule:commas\n')):
        one(f'disable/{i}', text)
    for i, text in enumerate((
            '#yamllint disable-file\n', '#\tyamllint disable-file\n',
            '#   yamllint disable-file  \n', '# yamllint disable-file\r\n',
            '# yamllint disable-file', '# yamllint disable-file\u00a0\n',
            '\ufeff# yamllint disable-file\n',
            '---\n# yamllint disable-file\n', ' # yamllint disable-file\n',
            '# yamllint disable-file x\n', '# yamllint disable-file\r')):
        one(f'disable-file/{i}', text + BAD)
        one(f'disable-file/{i}-utf8', (text + BAD).encode() + b'\xff')


# Config

SUPPORTED_REGEX = {    # name: (key, pattern)
    'dollar': ('b\\n', 'b$'), 'dollar-two': ('b\\n\\n', 'b$'),
    'caret': ('c\\nb', '^b'), 'digit': ('b٣', r'\d'),
    'mark': ('\\u0301', r'\w'), 'word': ('bé', r'^\w+$'),
    'number': ('²', r'^\w$'), 'space': ('\\x1c', r'\s'),
    'nel': ('\\x85', r'\s'), 'dot': ('\\n', '.'), 'dot-cr': ('\\r', '.'),
    'boundary': ('é b', r'\bb'), 'boundary-mark': ('a\\u0301b', r'\bb'),
    'not-a-repeat': ('a{x}', 'a{x}'), 'at-most': ('a{,2}', '^a{,2}$'),
    'at-most-2': ('a', '^a{,2}$'), 'set-and': ('a&&b', '[a&&b]{4}'),
    'set-range': ('-', '[+--]'), 'set-class': ('a', '[[:alpha:]]'),
    'bracket': ('b', ']a|b'), 'set-not': ('\\n', '[^a]'),
    'not-digit': ('\\n', r'\D'), 'empty-side': ('b', '|z'),
    'start': ('b', r'\Ab'), 'hex': ('b', r'\x62'),
    'repeat-1000': ('b', 'b{0,1000}'), 'escaped': ('-', r'\-'),
    'emoji': ('😀', '^.$'), 'emoji-range': ('😀', '^[😀-😂]$'),
    'case': ('ß', '[ẞ]'), 'empty': ('b', ''), 'lazy': ('bb', '^b+?$'),
    'set-dash': ('-', '[a-]'), 'set-tilde': ('~', '[a~~b]'),
    'size-nested': ('b', '(b{20}|a){50}|b'), 'size-sum': ('b', 'a{500}b*|b{500}'),
    'size-kept': ('b', '(a{1000}){0}b'), 'group': ('b', '(?:b)'), 'surrogate': ('\\ud800', r'\ud800'),
    'nested': ('b', '(' * 50 + 'b' + ')+' * 50),
    'nested-lazy': ('b', '(?:' * 50 + 'b' + '){1,}?' * 50),
    'nested-maybe': ('ab', 'a' + '(' * 50 + 'b' + ')?' * 50 + '$'),
    'nested-counts': ('aaaaa', '^((a{2,}){1,3}){2}$'),
    'nested-counts-more': ('aaaa', '^((a{2,}){1,3}){2}$')}
UNSUPPORTED_REGEX = {
    'flag': '(?i)B', 'ahead': 'b(?=c)', 'not-ahead': 'b(?!c)',
    'behind': '(?<=a)b', 'atomic': '(?>b)', 'end': r'b\Z', 'class': r'\pL',
    'named': '(?P<n>b)', 'possessive': 'b*+', 'twice': 'b**',
    'repeat-1001': 'b{1001}', 'repeat-nested': '(b{40}){40}',
    'size-sum': r'\w{600}\w{600}', 'size-sides': 'a{600}|b{600}',
    'size-optional': 'a{1000}(b{2})?', 'size-inside': '(a{10}b{11}){50}',
    'escaped-letter': r'\é', 'closed': 'b)', 'open': '(b',
    'range': '[b-a]', 'range-dash': '[a--]', 'not-boundary': r'\B', 'back': r'(b)\1',
    'comment': '(?#x)b', 'nothing': '*b', 'set-boundary': r'[\b]',
    'too-deep': '(' * 51 + 'b' + ')' * 51}


def regexes():
    for name, (key, pattern) in SUPPORTED_REGEX.items():
        one(f'regex/{name}', f'"m": 1\n"{key}": 1\n',
            rule('key-ordering', ignored_keys=[pattern]))
    for name, pattern in UNSUPPORTED_REGEX.items():
        # The original prints Python's own error, or accepts it.
        one(f'regex-error/{name}', '"m": 1\n"b": 1\n',
            rule('key-ordering', ignored_keys=[pattern]), differs=REGEX)
    one('regex/quoted', '---\n- "e\u0301"\n- \'é\'\n- e\u0301\n- "ab"\n- a-\n'
        '- "٣"\n', rule('quoted-strings', required='only-when-needed',
                        extra_allowed=[r'^\w+$'], extra_required=[r'[^\w]$']))
    # The first bad one is reported.
    one('regex-error/order', BAD, 'rules: {key-ordering: {ignored-keys: '
        '["(?i)c"]}, quoted-strings: {required: only-when-needed, '
        'extra-allowed: ["(?i)b"], extra-required: ["(?i)a"]}}\n', differs=REGEX)


CONFIG_ERRORS = {    # one or more for each row of the table in D24
    'no-mapping': '- a\n', 'empty': '', 'rules-list': 'rules: [a]\n',
    'control': 'rules: \x07\n', 'utf8': None, 'syntax': 'rules: {a\n',
    'alias': 'rules: *a\n', 'anchor-twice': 'a: &a 1\nb: &a 2\n',
    'documents': 'rules: {}\n---\na\n', 'unhashable': '{[a]: 1}\n',
    'python-tag': 'a: !!python/x y\n', 'date': 'a: 2020-13-45\n',
    'int': 'a: !!int x\n', 'base64': 'a: !!binary "é"\n',
    'extends-list': 'extends: [default]\n', 'extends-number': 'extends: 1\n',
    'extends-nul': 'extends: "a\\0b"\n', 'extends-itself': 'extends: '
    f'{CASE_DIR}/case-config\n', 'rule-number': 'rules: {1: enable}\n',
    'option-number': 'rules: {colons: {1: 2}}\n',
    'unknown-rule': 'rules: {nope: enable}\n',
    'unknown-option': 'rules: {colons: {nope: 1}}\n',
    'rule-value': 'rules: {colons: yes}\n', 'level':
    'rules: {colons: {level: bad}}\n', 'type':
    'rules: {colons: {max-spaces-after: "a"}}\n', 'choice':
    'rules: {quoted-strings: {quote-type: none}}\n', 'type-or-choice':
    'rules: {indentation: {spaces: x}}\n', 'list':
    'rules: {truthy: {allowed-values: [maybe]}}\n', 'together':
    'rules: {quoted-strings: {required: true, extra-required: [a]}}\n',
    'pattern': 'ignore: ["!"]\n', 'pattern-range': 'ignore: "[z-a]"\n',
    'yaml-files': 'yaml-files: 1\n', 'yaml-files-pattern':
    'yaml-files: ["!"]\n', 'ignore-type': 'ignore: 1\n', 'ignore-both':
    'ignore: a\nignore-from-file: b\n', 'ignore-file-missing':
    'ignore-from-file: "it\'s"\n', 'ignore-file-type':
    'ignore-from-file: 1\n', 'rule-ignore': 'rules: {colons: {ignore: 1}}\n',
    'locale-type': 'locale: 1\n',
    # Two problems: the order in D31 decides.
    'order-compat': 'compat: 1\nrules: {nope: enable}\n',
    'order-ignore': 'ignore: 1\nyaml-files: 1\nlocale: 1\n',
    'order-extends': 'extends: nope\nignore: 1\n',
    'order-regex': 'rules: {key-ordering: {ignored-keys: ["(?i)"]}, '
                   'colons: {nope: 1}}\n'}


BIG = [sign + str(n) for sign in ('', '-') for n in (
    10 ** 9, 10 ** 9 + 1, 2 ** 31, 2 ** 63 - 1, 2 ** 63, 2 ** 63 + 1, 2 ** 64,
    10 ** 18 - 1, 10 ** 18, 10 ** 18 + 1, 10 ** 19 + 7, 10 ** 27 + 10 ** 9,
    10 ** 36 - 1, 10 ** 36)] + [
    '-0xde0b6b3a7640001', '-0b' + '1' * 65, '-0' + '7' * 22,
    '-1_000_000_000_000_000_001', '-190:00:00:00:00:00:00:00:00:00:01']
DATES = [    # as yamllint, so PyYAML, reads them
    '1900-02-29', '2000-02-29', '2100-02-29', '2023-02-29', '2024-02-29',
    '2024-02-30', '2024-04-31', '2024-12-31', '2024-00-01', '2024-13-01',
    '2024-01-00', '0000-01-01', '0001-01-01', '0004-02-29', '2024-1-1',
    '9999-12-31', *(f'2020-01-01 {time}' for time in (
        '00:00:00', '23:59:59', '24:00:00', '00:60:00', '00:00:60', '0:00:00',
        '00:00:00.1234567', '00:00:00.', '00:00:00Z', '00:00:00 +23:59',
        '00:00:00 -23:59', '00:00:00 +24:00', '00:00:00 -24:00',
        '00:00:00 +24', '00:00:00 +23:60', '00:00:00 +22:99', '00:00:00 +99',
        '00:00:00 +0', '00:00:00 -00:00', '00:00:00 +1:30')),
    '1900-02-29T00:00:00Z', '1900-02-29 00:00:00 +24:00',
    '0001-01-01 00:00:00 +23:59', '9999-12-31 23:59:59 -23:59']
MERGED = [    # two keys can be one node, or only look the same
    '<<: [{&k colons: enable}, {*k : disable}]',
    '<<: [{&k colons: disable}, {*k : enable}]',
    '<<: [{colons: enable}, {colons: disable}]',
    '<<: [{colons: disable}, {colons: enable}]',
    '<<: {&k colons: enable, *k : disable}',
    '<<: {&k colons: enable}, *k : disable',
    '&k colons: enable, <<: {*k : disable}',
    '&k colons: enable, *k : disable',
    '<<: [&m {colons: enable}, {colons: disable}, *m ]',
    '<<: [&m {colons: enable}, *m , {colons: disable}]',
    '<<: [{&k colons: enable, comments: disable}, {comments: enable}, '
    '{*k : disable}]',
    '<<: {<<: [{&k colons: enable}, {*k : disable}]}',
    '<<: [{<<: {&k colons: enable}}, {<<: {*k : disable}}]',
    '<<: {&k colons: enable}, <<: {*k : disable}',
    '<<: [{&k colons: {level: error}}, {*k : {level: warning}}]']


def configs():
    for name, config in CONFIG_ERRORS.items():
        if config is None:
            many(f'config-error/{name}', {'a.yaml': BAD, 'c': b'rules: \xff\n'},
                 ['-c', 'c', 'a.yaml'])
        elif name.startswith('order-compat'):
            one(f'config-error/{name}', BAD, config, differs=COMPAT_KEY)
        else:
            one(f'config-error/{name}', BAD, config)
    for depth in (490, 491, 492):
        one(f'config-error/nested-{depth}', BAD,
            'a: ' + '[' * (depth - 1) + ']' * (depth - 1) + '\n')

    for count in (490, 491):
        chain = {f'c{i}': f'extends: ./c{i + 1}\n' for i in range(count - 1)}
        many(f'config-error/{count}-extends',
             {'a.yaml': BAD, **chain, f'c{count - 1}': COLONS},
             [*PARSABLE, '-c', 'c0', 'a.yaml'], differs=EXTENDS)
    # Merge keys, up to the limit in reference/DECISIONS.md (D32).
    for depth in (490, 491):
        text = 'm0: &m0 {}\n' + ''.join(
            f'm{i}: &m{i} {{<<: *m{i - 1}}}\n' for i in range(1, depth + 1))
        one(f'config-error/merged-{depth}', BAD, COLONS + text, differs=MERGE)
    one('config-error/merges-itself', BAD, COLONS + 'a: &a {<<: *a}\n',
        differs=MERGE)
    one('config-error/merged', BAD, 'x: &x {max-spaces-after: 3}\n'
        'rules: {colons: {<<: [*x, {max-spaces-before: 1}], level: error}}\n')

    line = '---\n' + 'a b c d e f g h i j\n'
    for i, value in enumerate((
            'true', 'false', '0o17', '017', '0b11', '1:30', '1_0', '15.0',
            '"15"', '+15', '-1', '0xf', '99999999999999999999')):
        one(f'number/{i}', line, f'rules: {{line-length: {{max: {value}}}}}\n')
    # Limits that need more than 64 bits, or more than one group of digits.
    for i, value in enumerate(BIG):
        config = f'max: {value}'
        one(f'big-number/{i}-line', 'a\n',
            f'rules: {{line-length: {{{config}}}}}\n')
        one(f'big-number/{i}-empty', 'a\n\nb\n',
            f'rules: {{empty-lines: {{{config}, max-end: {value}}}}}\n')
        one(f'big-number/{i}-spaces', 'a:\n  b: [1]\n',
            f'rules: {{indentation: {{spaces: {value}}}, '
            f'brackets: {{min-spaces-inside: {value}}}}}\n')
    for i, value in enumerate(DATES):
        one(f'date/{i}', BAD, COLONS + f'x: {value}\n')
    for i, rules in enumerate(MERGED):
        one(f'merged/{i}', 'a:  1 #b\n', f'rules: {{{rules}}}\n')
    for name in ('relaxed', 'default'):
        many(f'built-in/{name}',
             {'a.yaml': '#x\n on:   yes\n# c\n  # d\nk: ' + 'x' * 90 + ' y\n'},
             [*PARSABLE, '-d', name, 'a.yaml'])

    for value in ('true', 'false'):
        one(f'compat/{value}', TAB, DEFAULT + f'compat: {value}\n')
    for i, value in enumerate(('1', '"true"', 'null')):
        one(f'compat/bad-{i}', TAB, DEFAULT + f'compat: {value}\n',
            differs=COMPAT_KEY)
    base = {'base': DEFAULT + 'compat: true\n', 'in.yaml': TAB}
    for name, own in {'inherited': '', 'overruled': 'compat: false\n'}.items():
        many(f'compat/{name}', {**base, 'own': 'extends: ./base\n' + own},
             [*PARSABLE, '-c', 'own', 'in.yaml'])
    many('compat/inherited-twice',
         {**base, 'middle': 'extends: ./base\n', 'own': 'extends: ./middle\n'},
         [*PARSABLE, '-c', 'own', 'in.yaml'])

    one('locale/unknown', WARNING, 'locale: xx_XX\n' + rule('key-ordering'),
        differs=LOCALE)
    one('locale/unused', BAD, 'locale: xx_XX\n' + COLONS, differs=LOCALE)
    one('locale/posix', 'a: 1\nB: 1\n', 'locale: POSIX\n' +
        rule('key-ordering'))

    # Where the config comes from.
    for name in ('.yamllint', '.yamllint.yaml', '.yamllint.yml'):
        many(f'find-config/{name}', {name: COLONS, 's/t/a.yaml': BAD},
             [*PARSABLE, 'a.yaml'], cwd='s/t')
    files, args = {'a.yaml': BAD}, [*PARSABLE, 'a.yaml']
    many('find-config/two', {'.yamllint.yml': COLONS, '.yamllint.yaml': START,
                             **files}, args)
    many('find-config/stops-at-home', {'.yamllint': COLONS,
                                       'h/s/a.yaml': BAD}, args,
         cwd='h/s', env={'HOME': f'{CASE_DIR}/h'})
    many('find-config/xdg', {'x/yamllint/config': COLONS,
                             '.config/yamllint/config': START, **files}, args,
         env={'XDG_CONFIG_HOME': f'{CASE_DIR}/x'})
    many('find-config/user', {'.config/yamllint/config': START, **files}, args)
    many('find-config/variable-and-project',
         {'e': COLONS, '.yamllint': START, **files}, args,
         env={'YAMLLINT_CONFIG_FILE': f'{CASE_DIR}/e'})
    many('find-config/variable-missing', files, args,
         env={'YAMLLINT_CONFIG_FILE': f'{CASE_DIR}/none'})
    many('find-config/variable-tilde', {'e': COLONS, **files}, args,
         env={'YAMLLINT_CONFIG_FILE': '~/e'})
    for name in ('~nobody/e', '~nobody'):
        many(f'find-config/{name}', files, args,
             env={'YAMLLINT_CONFIG_FILE': name}, differs=USER)
        many(f'find-config/{name}-unused', {'.yamllint': START, **files}, args,
             env={'YAMLLINT_CONFIG_FILE': name})
    many('extends/relative-to-cwd', {'c/base': COLONS, 'base': START,
                                     'c/own': 'extends: base\n', **files},
         [*PARSABLE, '-c', 'c/own', 'a.yaml'])
    many('extends/missing', files, args, 'extends: nope\n')
    many('extends/file-named-default', {'default': 'rules: {}\n', **files},
         args, DEFAULT)
    many('extends/config-missing', files, [*PARSABLE, '-c', 'nope', 'a.yaml'])


# Files

THREE = {'d/a.yaml': BAD, 'd/b.yaml': GOOD, 'd/c.yaml': BAD}
TREE = {'d/z.yaml': BAD, 'd/m/b.yaml': BAD, 'd/a.yaml': BAD,
        'd/m/n/c.yaml': BAD, 'd/B.yml': BAD, 'd/k/x.yaml': BAD,
        'd/x.txt': BAD, 'd/.yamllint': BAD, 'd/m/q.YAML': BAD}


def ignores():
    run = [*PARSABLE, 'd']
    for name, (files, args, config) in {
            'named': (THREE, [*PARSABLE, 'd/a.yaml', './d/c.yaml'],
                      '[d/c.yaml, a.yaml]'),
            'dot-slash': (THREE, [*PARSABLE, './d/a.yaml', './d/c.yaml'],
                          '|\n  /d/a.yaml'),
            'dot-slash-twice': (THREE, [*PARSABLE, '././d/a.yaml'],
                                '/d/a.yaml'),
            'not': (THREE, run, '["*.yaml", "!c.yaml"]'),
            'comment': (TREE, run, '|\n  # comment\n  /d/*.yaml\n  d/m/'),
            'globs': (TREE, run, '["d/**/c.yaml", "[a-b].yaml", "z.*", '
                                 '"\\\\!x", "k/"]'),
            'vertical-tab': (THREE, run, '"a.yaml\\vc.yaml"'),
            'crlf': (THREE, run, '"a.yaml\\r\\nc.yaml\\r"'),
            'star-and-slash': (TREE, run, '|\n  /d/*.yaml'),
            'slashes': (TREE, [*run, '.'],
                        '|\n  /a.yaml\n  /m/b.yaml\n  /d/*.yaml'),
            'root': ({'a.yaml': BAD, 'd/a.yaml': BAD}, [*PARSABLE, '.'],
                     '|\n  /a.yaml')}.items():
        many(f'ignore/{name}', files, args, f'{DEFAULT}ignore: {config}\n')
    # A pattern also matches before a newline at the very end of the path.
    odd = {'x.yaml': BAD, 'x.yaml\n': BAD, 'x.yaml\n\n': BAD, 'y.yml\n': BAD,
           'd\n/a.yaml': BAD, 'e/x.yaml\n': BAD, 'e/x\n.yaml': BAD}
    for i, lines in enumerate((
            ['*.yaml'], ['/x.yaml'], ['x.*'], ['x.yaml?'], ['y.yml'], ['d'],
            ['d/'], ['/d/*'], ['e/*.yaml'], ['e/**'], ['**/x.yaml'],
            ['x*'], ['*', '!x.yaml'], ['[x].yaml'], ['x?.yaml'], ['/'])):
        config = f'{COLONS}ignore: {json.dumps(lines)}\n'
        many(f'ignore/newline-{i}', odd, [*PARSABLE, *odd], config)
        many(f'ignore/newline-{i}-walked', odd, [*PARSABLE, '.'],
             config + 'yaml-files: ["*.yaml", "/y.yml"]\n')
    # Which pattern wins for a file in folders that match several.
    deep = {'a/b/c.yaml': BAD, 'a/d.yaml': BAD, 'b/c.yaml': BAD,
            'b/a/d.yaml': BAD, 'a/b/c/d.yaml': BAD, 'c.yaml': BAD}
    for i, lines in enumerate((
            ['a/', '!b/'], ['a/', '!b/', 'c/'], ['!a/', 'b/'], ['b/', '!a/'],
            ['a/', '!a/b/'], ['a/', '!c.yaml'], ['a', '!b'], ['a', '!b/'],
            ['a/', '!b'], ['a/**', '!b/'], ['a/', '!b/*'], ['a/', '!b/**'],
            ['a/', '!a/', 'a/'], ['a/', '!b/', 'c.yaml'], ['*', '!a/'],
            ['*/', '!b/'], ['/a/', '!b/'], ['**/b/', '!a/'], ['!b/', 'a/'],
            ['**/*'], ['**/*/**'], ['*/'], ['**'], ['*/**/*'], ['**/**/c.yaml'],
            ['a/**/c.yaml'], ['a/**/**'], ['/**/b'], ['a//b'], ['**/'])):
        config = f'{COLONS}ignore: {json.dumps(lines)}\n'
        many(f'ignore/order-{i}', deep, [*PARSABLE, *deep], config)
        many(f'ignore/order-{i}-walked', deep, [*PARSABLE, '.'], config)
    many('ignore/stdin', {}, [*PARSABLE, '-'],
         DEFAULT + 'ignore: ["*", stdin]\n', stdin=BAD)
    many('ignore/rule', THREE, run, DEFAULT + 'rules: {colons: {ignore: '
         '[a.yaml]}, document-start: {ignore: "/d/c.yaml"}}\n')
    many('ignore/rule-from-file', {**THREE, 'i': 'c.yaml\n'}, run,
         DEFAULT + 'rules: {colons: {ignore-from-file: i}}\n')
    many('ignore/file-utf16', {**THREE, 'i': '# é\nc.yaml\n'.encode('utf-16')},
         run, DEFAULT + 'ignore-from-file: i\n')
    for name, base, own in (
            ('extended', 'ignore: a.yaml\nyaml-files: ["b.*"]\n', ''),
            ('extended-replaced', 'ignore: a.yaml\n', 'ignore: c.yaml\n'),
            ('extended-rule', 'rules: {colons: {ignore: a.yaml}}\n',
             'rules: {colons: {max-spaces-before: 0}}\n')):
        many(f'ignore/{name}', {**THREE, 'base': DEFAULT + base,
                                'own': 'extends: ./base\n' + own},
             [*PARSABLE, '-c', 'own', 'd'])
    many('yaml-files/path', THREE, run, DEFAULT + 'yaml-files: ["d/*.yaml"]\n')
    many('yaml-files/anchored', TREE, run,
         DEFAULT + 'yaml-files: ["/a.yaml", "*.txt", "!z*"]\n')


def walks():
    for name, paths in {
            'folder': ['d'], 'slash': ['d/'], 'dot': ['.'],
            'dot-slash': ['./d'], 'double-slash': ['d//m', 'd/../d/k'],
            'again': ['d/m', 'd', 'd/a.yaml', './d/a.yaml', 'd/a.yaml'],
            'list': ['--list-files', '.']}.items():
        many(f'walk/{name}', TREE, [*PARSABLE, *paths], DEFAULT)
    many('walk/links', {**TREE, 'e/in.yaml': BAD, 'd/le': {'link': '../e'},
                        'd/lf.yaml': {'link': '../e/in.yaml'},
                        'top.yaml': {'link': 'd'}},
         [*PARSABLE, 'd', 'top.yaml'], DEFAULT)
    # Links to a folder are neither files to lint nor folders to enter, even
    # with a name like a file.
    linked = {'e/in.yaml': BAD, 'd/a.yaml': BAD, 'd/z.yaml': {'link': '../e'},
              'd/m/up.yaml': {'link': '../..'}, 'd/m/plain': {'link': '../../e'},
              'd/two.yaml': {'link': 'z.yaml'}, 'd/file.yaml':
              {'link': '../e/in.yaml'}, 'd/itself.yaml': {'link': 'itself.yaml'}}
    whole = {k: v for k, v in linked.items() if 'itself' not in k}
    for name, files, args in (
            ('walked', whole, ['d']), ('all', whole, ['.']),
            ('listed', whole, ['--list-files', 'd']),
            ('named', whole, ['d/z.yaml']), ('named-slash', whole, ['d/z.yaml/']),
            ('named-inside', whole, ['d/z.yaml/in.yaml', 'd/two.yaml/in.yaml']),
            ('itself', linked, ['d']),
            ('itself-listed', linked, ['--list-files', 'd'])):
        many(f'walk/linked-{name}', files, [*PARSABLE, *args], COLONS)
        many(f'walk/linked-{name}-any', files, [*PARSABLE, *args],
             COLONS + 'yaml-files: ["*"]\nignore: [case-config]\n')
    many('walk/broken-link', {**TREE, 'd/m/bad.yaml': {'link': 'nowhere'}},
         [*PARSABLE, 'd'], DEFAULT)
    many('walk/folder-named-yaml', {**TREE, 'd/dir.yaml/i.yaml': BAD},
         [*PARSABLE, 'd'], DEFAULT)
    many('walk/list-named', {'a.yaml': BAD, 'b.yaml': BAD, 'c.txt': BAD},
         ['--list-files', 'a.yaml', 'b.yaml', 'c.txt', 'none.yaml'],
         DEFAULT + 'ignore: b.yaml\n')
    missing = ['d/a.yaml', 'd/none.yaml', 'd/c.yaml']
    for name in ('standard', 'colored', 'github', 'auto', 'parsable'):
        many(f'format/{name}', THREE, ['-f', name, 'd'], DEFAULT)
        many(f'missing/{name}', THREE, ['-f', name, *missing], DEFAULT)
    # The exit code covers all files, not only the last.
    for name, first, second, args in (
            ('error-clean', BAD, GOOD, []),
            ('error-warning', BAD, WARNING, ['-s']),
            ('warning-clean', WARNING, GOOD, ['-s'])):
        many(f'exit-code/{name}', {'a.yaml': first, 'b.yaml': second},
             [*PARSABLE, *args, 'a.yaml', 'b.yaml'], DEFAULT)

    locked = {**pack(BAD), 'mode': 0}
    for name, paths in {'named': ['d/a.yaml', 'd/b.yaml', 'd/c.yaml'],
                        'walked': ['d'],
                        'listed': ['--list-files', 'd']}.items():
        many(f'unreadable/{name}', {**THREE, 'd/b.yaml': locked},
             [*PARSABLE, *paths], DEFAULT)
    many('unreadable/folder', {**THREE, 'd/m': {'dir': 1, 'mode': 0}},
         [*PARSABLE, 'd'], DEFAULT)
    many('unreadable/folder-with-file',
         {**THREE, 'd/m': {'dir': 1, 'mode': 0}, 'd/m/x.yaml': BAD},
         [*PARSABLE, 'd', 'd/m/x.yaml'], DEFAULT)
    many('unreadable/config', {'a.yaml': BAD, 'c': {**pack(COLONS), 'mode': 0}},
         [*PARSABLE, '-c', 'c', 'a.yaml'])
    many('unreadable/ignore-file', {'a.yaml': BAD, 'i': {**pack('x'),
                                                         'mode': 0}},
         [*PARSABLE, 'a.yaml'], 'ignore-from-file: i\n')


def output_formats():
    long_line = 'k: ' + 'x ' * 7000 + '\n'
    limit = rule('line-length', max=12345)
    one('position-width/standard', 'a:\n' * 1200 + long_line, limit,
        ['-f', 'standard'])
    one('position-width/comments', '#\n' * 1200 + long_line, limit,
        ['-f', 'standard'])
    one('position-width/colored', '#\n' * 1200 + long_line, limit,
        ['-f', 'colored'])
    one('format/auto-terminal', BAD, DEFAULT, [], tty=True)
    for name in ('standard', 'colored', 'github'):
        one(f'format/{name}-syntax', 'a: [\n', DEFAULT, ['-f', name])
    for name in ('GITHUB_ACTIONS', 'GITHUB_WORKFLOW'):
        one(f'format/auto-{name}', BAD, DEFAULT, [], env={name: 'x'})


# Command line

def command_line():
    files = {'a.yaml': 'a: 1\nb:  2\n', 'c': COLONS}
    for name, args in {
            'no': ['--no'], 'no-w': ['--no-w'], 'str': ['--str'],
            'list': ['--list'], 'form': ['--form=parsable'],
            'con': ['--con', 'c'], 'config-f': ['--config-f', 'c'],
            'config': ['--config', 'c'], 'joined': ['-sf', 'parsable'],
            'joined-value': ['-fparsable'], 'bad-format': ['-f', 'xml'],
            'unknown': ['--nope'], 'two-configs': ['-c', 'c', '-d', 'x'],
            'stdin-and-file': ['-'], 'dashes': ['--'],
            'format-twice': ['-f', 'github', '-f', 'parsable'],
            'value-for-flag': ['--strict=x'], 'no-value': ['-c']}.items():
        many(f'arguments/{name}', files, [*args, 'a.yaml'])
    many('arguments/help', files, ['-h'], differs='the ports have their own '
         'name and options (behaviour, section 1)')
    many('arguments/none', files, [])
    # Short flags that are joined, with a dash or a value where none belongs.
    for i, args in enumerate((
            ['-s-'], ['-s-x'], ['-s-s'], ['-s--'], ['-sx'], ['-s='], ['-s=x'],
            ['-ss'], ['-s', '-'], ['-s-f', 'parsable'], ['-s-', '-f', 'parsable'],
            ['-f-'], ['-f='], ['-f=parsable'], ['-f', '-'], ['-f', '--'],
            ['-sf-'], ['-sf=parsable'], ['-c-'], ['-c=c'], ['-cc'], ['-sc', 'c'],
            ['-d-'], ['-d='], ['-d', '-'], ['-d', ''], ['-'], ['---'],
            ['--='], ['--s'], ['--strict='], ['--format='], ['--format', '-s'],
            ['-1'], ['-s1'], ['- s'], ['-s x'], ['--', '-s-'], ['-é'],
            ['-sé'], ['--strict-'], ['-x'], ['-xs'])):
        many(f'arguments/short-{i}', files, [*args, 'a.yaml'])
        many(f'arguments/short-{i}-last', files, ['a.yaml', *args])
    many('arguments/after-dashes', {'a.yaml': BAD},
         ['a.yaml', '-s', '--', '-x.yaml'])
    one('arguments/strict-no-warnings', WARNING, DEFAULT,
        [*PARSABLE, '-s', '--no-warnings'])
    many('arguments/stdin', {}, ['-'], stdin=BAD)
    mixed = {**THREE, 'd/t.yaml': TAB}
    for name, args in {
            'compat': ['--com'], 'no-compat': ['--no-com'],
            'no-c': ['--no-c'], 'no-compat-last': ['--compat', '--no-compat'],
            'compat-last': ['--no-compat', '--compat']}.items():
        many(f'arguments/{name}', mixed, [*PARSABLE, *args, 'd'], DEFAULT,
             differs=NEW_OPTION)


def encodings():
    text = '---\na:  é\n'
    colons = ['-d', 'rules: {colons: enable}', *PARSABLE]
    for name in ('utf-8', 'UTF_8', 'utf-8-sig', 'utf-16', 'utf-16-le',
                 'utf-16-be', 'utf-32', 'utf-32-be'):
        one(f'encoding/{name}', text.encode(name), None, colons,
            env={'YAMLLINT_FILE_ENCODING': name})
    one('encoding/latin-1', text.encode('latin-1'), None, colons,
        env={'YAMLLINT_FILE_ENCODING': 'latin-1'}, differs=ENCODING)
    one('encoding/unknown', text, None, colons,
        env={'YAMLLINT_FILE_ENCODING': 'nope'})
    # It applies to config files too.
    utf16 = {'env': {'YAMLLINT_FILE_ENCODING': 'utf-16'}}
    one('encoding/config-utf8', text.encode('utf-16'), COLONS, **utf16)
    many('encoding/config', {'in.yaml': text.encode('utf-16'),
                             'c': COLONS.encode('utf-16')},
         [*PARSABLE, '-c', 'c', 'in.yaml'], **utf16)
    one('encoding/built-in-config', text.encode('utf-16'), None,
        ['-d', 'extends: default', *PARSABLE], **utf16)
    start = '---\na: x\n'
    table('encoding', DEFAULT, {
        'utf16-emoji': '---\na:  😀 b  # x\n'.encode('utf-16'),
        'utf16-surrogate': start.encode('utf-16-le') + b'\x00\xd8',
        'utf16-odd': start.encode('utf-16') + b'a',
        **{f'utf16-{order}-{name}': b''.join(
            unit.to_bytes(2, order) for unit in (0xfeff, 97, 58, 32, *units, 10))
           for order in ('little', 'big') for name, units in {
               'low': [0xdc00], 'low-low': [0xdc00, 0xdc00],
               'low-high': [0xdc00, 0xd800], 'high-high': [0xd800, 0xd800],
               'high-high-low': [0xd800, 0xd800, 0xdc00], 'high-a': [0xd800, 97],
               'low-last': [0xdfff, 0xdfff], 'high-last': [0xdbff, 0xdfff],
               'high-first': [0xd800, 0xdc00], 'after': [0xe000, 0xe000],
               'before': [0xd7ff, 0xd7ff], 'pair-low':
               [0xd800, 0xdc00, 0xdc00]}.items()},
        'utf32-surrogate': start.encode('utf-32') + b'\x00\xdc\x00\x00',
        'utf32-too-big': start.encode('utf-32') + b'\x00\x00\x11\x00',
        **{f'nul-{n}': b'\0' * n for n in (1, 2, 3, 4)}})


JOBS_REPEAT = 5


def jobs():
    """-j must change nothing, however the files are divided."""
    parallel = {'differs': NEW_OPTION, 'repeat': JOBS_REPEAT}
    sizes = [(37 * i) % 400 + 1 for i in range(28)]
    big = {f'd/f{i:02}.yaml': '---\nk:\n' + ' ' * (2 + i % 3) + '- a\n' +
           BAD * size for i, size in enumerate(sizes)}
    # A big file first, so that all the others finish before it.
    big['d/f00.yaml'] = '---\nk:\n    - a\n' + BAD * 3000
    names = sorted(big)
    middle = [*names[:14], 'd/none.yaml', *names[14:]]
    locked = {**big, names[14]: {**pack(BAD), 'mode': 0}}
    runs = {'folder': (big, ['d']), 'missing': (big, middle),
            'unreadable': (locked, names)}
    for name, (files, paths) in runs.items():
        many(f'jobs/{name}', files, [*PARSABLE, *paths], DEFAULT)
        for n in (1, 2, 8, 64):
            many(f'jobs/{name}-{n}', files,
                 [*PARSABLE, '-j', str(n), *paths], DEFAULT, **parallel)
    small = {**THREE, 'd/t.yaml': TAB}
    for name, args in {
            'zero': ['-j', '0'], 'letter': ['-j', 'x'], 'joined': ['-j3'],
            'negative': ['-j', '-1'], 'huge': ['-j', '99999'],
            'plus': ['-j', '+2'], 'not-ascii': ['-j', '٣'], 'last': ['-j'],
            'list': ['-j', '2', '--list-files']}.items():
        many(f'jobs/{name}', small, [*PARSABLE, *args, 'd'], DEFAULT,
             differs=NEW_OPTION)


def build():
    """All cases, always in the same order."""
    CASES.clear()
    for group in (documents, scanner, rules, directives, regexes, configs,
                  ignores, walks, output_formats, command_line, encodings,
                  jobs):
        group()
    return list(CASES)


if __name__ == '__main__':
    found = build()
    if sys.argv[1:2] == ['--show']:
        found = [c for c in found if c['name'] == sys.argv[2]]
        print(json.dumps(found, indent=1, ensure_ascii=False))
    else:
        print(len(found), 'cases')
