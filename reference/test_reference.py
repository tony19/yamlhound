"""Tests for the reference. Run with
.cache/ref/bin/python -m unittest discover -s reference

Numbers like 3 and 5 are sections of docs/specs/behaviour.md. "The original" is
the installed yamllint, unchanged, in a separate process.
"""

import concurrent.futures
import multiprocessing
import os
import random
import re
import subprocess
import sys
import tempfile
import unittest
import warnings

import yaml

import ref_regex
import yamlhound_ref as ref

HERE = os.path.dirname(os.path.abspath(__file__))
REFERENCE = [sys.executable, os.path.join(HERE, 'yamlhound_ref.py')]
ORIGINAL = [sys.executable, '-m', 'yamllint']
OK, CRASH = 'ok', 'crash'
FALLBACK = 'ok, with compat rules'      # fixed mode alone would reject it
TAB = r"found character '\t' that cannot start any token"
BOM = '\ufeff'
NO_KEY = 'mapping values are not allowed here'
NO_ENTRY = 'sequence entries are not allowed here'
NO_START = "expected '<document start>', but found "


def original_syntax(text):
    from yamllint import linter
    try:
        problem = linter.get_syntax_error(text)
    except Exception:
        return CRASH
    return describe(problem)


def original_lint(text, rules):
    from yamllint import linter
    from yamllint.config import YamlLintConfig
    try:
        return [str(p) for p in
                linter.run(text, YamlLintConfig(f'rules: {rules}'))]
    except Exception:
        return CRASH


def describe(problem):
    if problem is None:
        return OK
    return f'{problem.line}:{problem.column} {problem.desc[14:-9]}'


def syntax(text, compat=False):
    ref.install()
    ref.Active.compat = compat
    ref.Active.start_file()
    try:
        found = describe(ref.get_syntax_error(text))
    except ref.BadCharacter as e:
        return describe(e.args[0])
    if not compat and not ref.Active.fixed():
        return FALLBACK if found == OK else f'compat rules, but {found}'
    return found


def tokens(text):
    """What fixed mode reads: values, or token names in < >."""
    ref.install()
    loader, found = ref.FixedLoader(text), []
    while token := loader.get_token():
        found.append(getattr(token, 'value', None) or f'<{token.id}>')
    return found[1:-1]


def lint(text, rules, compat=False):
    ref.install()
    ref.Active.compat = compat
    return [str(p) for p in ref.linter.run(text, ref.Config(f'rules: {rules}'))]


class Case(unittest.TestCase):
    maxDiff = None

    @classmethod
    def setUpClass(cls):
        # "spawn", so that the original really is unchanged.
        cls.pool = concurrent.futures.ProcessPoolExecutor(
            1, mp_context=multiprocessing.get_context('spawn'))
        cls.addClassCleanup(cls.pool.shutdown)

    def original(self, text):
        return self.pool.submit(original_syntax, text).result()

    def check(self, *cases):
        """Each case: input, the original's result, fixed mode's result.

        A result that isn't OK, CRASH or FALLBACK is the start of the problem.
        """
        for text, original, fixed in cases:
            with self.subTest(text=text):
                self.starts(self.original(text), original)
                if original != CRASH:
                    self.starts(syntax(text, compat=True), original)
                self.starts(syntax(text), fixed)

    def starts(self, found, expected):
        if expected in (OK, CRASH, FALLBACK):
            self.assertEqual(found, expected)
        else:
            self.assertEqual(found[:len(expected)], expected)


class Fixes(Case):
    """Section 3."""

    def test_f1_tabs_between_tokens(self):
        self.check(
            ('key:\tv\n', '1:5 ' + TAB, OK),
            ('a: b\t# note\n', '1:5 ' + TAB, OK),
            ('a: 1\n\t\nb: 2\n', '2:1 ' + TAB, OK),
            ('a: 1\n \t \n', '2:2 ' + TAB, OK),
            ('a: 1\n\t', '2:1 ' + TAB, OK),
            ('\t# note\na: 1\n', '1:1 ' + TAB, OK),
            ('-\ta\n', '1:2 ' + TAB, OK),
            ('-\t-1\n', '1:2 ' + TAB, OK),
            ('-\t[a]\n', '1:2 ' + TAB, OK),
            ('---\ta\n', '1:4 ' + TAB, OK),
            ('?\ta\n:\tb\n', '1:2 ' + TAB, OK),
            ('"a"\t:\tb\n', '1:4 ' + TAB, OK),
            ('{\n\t"a":\t1\t,\n\tb: [\t2\t]\n}\n', '2:1 ' + TAB, OK),
            ('a:\n \tb\n', '2:2 ' + TAB, OK),
            # Tab indentation is still an error.
            ('a:\n\tb: 1\n', '2:1 ' + TAB, '2:1 ' + TAB),
            ('a:\n\tb\n', '2:1 ' + TAB, '2:1 ' + TAB),
            ('a:\n\t- b\n', '2:1 ' + TAB, '2:1 ' + TAB),
            ('a:\n  b: 1\n\tc: 2\n', '3:1 ' + TAB, '3:1 ' + TAB),
            ('a:\n \tb: 1\n', '2:2 ' + TAB, '2:4 ' + NO_KEY),
            ('a:\n \t- b\n', '2:2 ' + TAB, '2:3 ' + NO_ENTRY),
            ('\ta: 1\n', '1:1 ' + TAB, '1:3 ' + NO_KEY),
            ('- [\n\ta]\n', '2:1 ' + TAB, '2:1 ' + TAB),
            ('-\t- a\n', '1:2 ' + TAB, '1:3 ' + NO_ENTRY),
            ('- \t- a\n', '1:3 ' + TAB, '1:4 ' + NO_ENTRY),
            ('-\ta: 1\n', '1:2 ' + TAB, '1:4 ' + NO_KEY),
            ('?\t- a\n', '1:2 ' + TAB, '1:3 ' + NO_ENTRY),
            ('?\ta: 1\n', '1:2 ' + TAB, '1:4 ' + NO_KEY),
            ('? a\n:\t- b\n', '2:2 ' + TAB, '2:3 ' + NO_ENTRY),
            # After a block scalar, the spec wants spaces.
            ('a: |\n\t\nb: 1\n', '2:1 ' + TAB, '2:1 ' + TAB),
            ('a: |\n  x\n\t# c\nb: 1\n', '3:1 ' + TAB, '3:1 ' + TAB),
            # But not after a comment that has no tab before it.
            ('key: |\n  a\n # c\n\t\nb: 1\n', '4:1 ' + TAB, OK),
            # Tabs that already worked.
            ('a: "\tb\t"\n', OK, OK),
            ('a: |\n  \tb\n', OK, OK),
            ('a: 1 #\tb\n', OK, OK))

    def test_f2_tabs_in_plain_scalars(self):
        self.check(
            ('a: x\ty\n', '1:5 ' + TAB, OK),
            ('a: x\t\n', '1:5 ' + TAB, OK),
            ('a: x \t y\n', '1:6 ' + TAB, OK),
            ('a\tb: 1\n', '1:2 ' + TAB, OK),
            ('a\t: 1\n', '1:2 ' + TAB, OK),
            ('a: x\n  \ty\n', '2:3 ' + TAB, OK),
            ('a: x\n\t\n  y\n', '2:1 ' + TAB, OK),
            ('a\n\tb\n', '2:1 ' + TAB, OK),
            ('[a\tb,\tc]\n', '1:3 ' + TAB, OK),
            ('a: x\n\ty\n', '2:1 ' + TAB, '2:1 ' + TAB),
            ('a: x\ty: z\n', '1:5 ' + TAB, '1:7 ' + NO_KEY),
            ('? a\n  \t: b\n', '2:3 ' + TAB, '2:4 ' + NO_KEY))
        self.assertEqual(tokens('x\t y\t\n'), ['x\t y'])
        self.assertEqual(tokens('x\t\n\t\n \ty\n'), ['x\ny'])

    def test_f3_tabs_after_tags_directives_and_headers(self):
        self.check(
            ('a: |\t\n  x\n', '1:5 expected chomping', OK),
            ('a: >-\t# c\n  x\n', '1:6 expected chomping', OK),
            ('a: | \t\n  x\n', '1:6 expected a comment', OK),
            ('!!str\ta\n', "1:6 expected ' '", OK),
            ('!\ta\n', "1:2 expected ' '", OK),
            ('!<t:x>\ta\n', "1:7 expected ' '", OK),
            ('%YAML\t1.2\n---\n', '1:6 expected alphabetic', OK),
            ('%YAML 1.2\t# c\n---\n', "1:10 expected a digit or ' '", OK),
            ('%TAG\t!\tt:x\t\n---\n', '1:5 expected alphabetic', OK),
            ('%X\ty\n---\n', '1:3 expected alphabetic', OK),
            ('a: |\tx\n', '1:5 expected chomping', '1:6 expected a comment'),
            ('a: |#c\n x\n', '1:5 expected chomping', '1:5 expected chomping'))

    def test_f4_unicode_line_breaks(self):
        self.check(
            ('a: "x\x85y\u2028z\u2029"\n', OK, OK),
            ('a: x\x85y\n', "3:1 could not find expected ':'", OK),
            ('a: 1 # x\u2028y\n', "3:1 could not find expected ':'", OK),
            # Later line numbers.
            ('# \x85\na: ]\n', '3:4 ', '2:4 '),
            ('# \u2028\u2029\na: ]\n', '4:4 ', '2:4 '),
            # A lone CR is still a line break.
            ('a: 1\rb: ]\n', '2:4 ', '2:4 '),
            # The fix would break these, so they get compat rules (policy 2).
            ('a: 1\x85b: 2\n', OK, FALLBACK),
            ('a: |\u2028  x\n', OK, FALLBACK),
            ('"a"\u2029\n', OK, FALLBACK))
        self.assertEqual(tokens('x\x85y\u2028 z\u2029\n'), ['x\x85y\u2028 z\u2029'])
        for char in '\x85\u2028\u2029':
            self.assertEqual(tokens(f'- {char}x\n')[2], char + 'x')

    def test_f5_question_mark_inside_flow_scalars(self):
        self.check(
            ('[http://x/?a=1]\n', "1:11 expected ',' or ']'", OK),
            ('{a?b: c?}\n', "1:3 expected ',' or '}'", OK),
            ('[a ?b, a ? b]\n', "1:4 expected ',' or ']'", OK),
            ('{? a: b}\n', OK, OK),
            ('a?b: c?\n', OK, OK))
        self.assertEqual(tokens('[a?b]')[1], 'a?b')

    def test_f6_colon_and_question_mark_in_flow(self):
        self.check(
            ('[::1]\n', '1:2 expected the node content', OK),
            ('[:a, {b: :c}]\n', '1:2 expected the node content', OK),
            ('{"a":1}\n', OK, OK),
            ("{'a':1, [b]:2, {c: d}:3, \"e\" :4}\n", OK, OK),
            ('[?]\n', OK, OK),
            ('[?a]\n', OK, OK),
            ('{? a : b, ?}\n', OK, OK),
            ('{a:, b: }\n', OK, OK),
            ('[: a]\n', '1:2 expected the node', '1:2 expected the node'),
            ('{"a"\n:b}\n', "2:1 expected ',' or '}'", OK),
            # The fix would break these, so they get compat rules (policy 2).
            ('[?"a: b: c"]\n', OK, FALLBACK),
            ('{&x :"a: b: c"}\n', OK, FALLBACK),
            ('{? a #c\n:b}\n', OK, FALLBACK),
            ('[?a\n: b]\n', OK, FALLBACK))
        self.assertEqual(tokens('[?a, ::1]')[1::2], ['?a', '::1'])
        self.assertEqual(tokens('{"a"::b}')[-2], ':b')
        # The value isn't part of the key, whatever the key is.
        for text, key in (('{[b]:2}', ['<[>', 'b', '<]>']),
                          ('{{b: 1}:2}', ['<{>', '<?>', 'b', '<:>', '1', '<}>']),
                          ("{'a':2}", ['a']), ('{"a":2}', ['a']),
                          ('{*a :2}', ['a']), ('{*a:2}', ['a'])):
            with self.subTest(text=text):
                self.assertEqual(tokens(text),
                                 ['<{>', '<?>', *key, '<:>', '2', '<}>'])
        # A lone '?' is an empty pair, not text.
        self.assertEqual(tokens('[?]'), ['<[>', '<?>', '<]>'])
        self.assertEqual(tokens('[a, ?]'), ['<[>', 'a', '<,>', '<?>', '<]>'])
        self.assertEqual(tokens('{?}'), ['<{>', '<?>', '<}>'])

    def test_f7_anchor_names(self):
        self.check(
            ('&a.b x\n', '1:3 expected alphabetic', OK),
            ('- &é/#! x\n- *é/#!\n', '1:4 expected alphabetic', OK),
            ('*.txt\n', '1:2 expected alphabetic', OK),
            ('- &x a\n- *x: 2\n', OK, OK),
            ('- &x a\n- {*x:b}\n', OK, OK),
            ('&a: 1\n', OK, OK),
            ('&a:: b\n', OK, OK),
            ('{&a: 1, &b : 2}\n', OK, OK),
            ('&a:b: c\n', OK, OK),
            ('&a[b]\n', '1:3 expected alphabetic', '1:3 expected alphabetic'),
            ('&a' + BOM + ' x\n', '1:3 expected alpha', '1:3 expected alpha'),
            ('& a\n', '1:2 expected alphabetic', '1:2 expected alphabetic'),
            ('&: a\n', '1:2 expected alphabetic', '1:2 expected alphabetic'),
            # The fix would break these, so they get compat rules (policy 2).
            ('{&a:"b: c: d"}\n', OK, FALLBACK),
            ('&a:b - c\n', OK, FALLBACK),
            # Known, not fixed: test suite case 2SXE.
            ('&a: key: &a value\n', '1:8 ' + NO_KEY, '1:8 ' + NO_KEY))
        self.assertEqual(tokens('&a:b c'), ['a:b', 'c'])
        self.assertEqual(tokens('*x:y')[0], 'x:y')
        self.assertEqual(tokens('{*x:y}')[2:5], ['x', '<:>', 'y'])
        self.assertEqual(tokens('[*a.b,c]')[1], 'a.b')

    def test_f8_tags_in_flow(self):
        self.check(
            ('{a: !!str}\n', "1:10 expected ' '", OK),
            ('[!!str]\n', "2:1 expected ',' or ']'", OK),
            ('[!a,!b]\n', "1:4 expected '!'", OK),
            ('[!, !]\n', "1:5 expected ',' or ']'", OK),
            ('[!]\n', "2:1 expected ',' or ']'", OK),
            ('[!<t:,x>, a]\n', "1:9 expected ' '", OK),
            ('!If[x, y]\n', OK, OK),
            ('a: !If[x, y]\n', OK, OK),
            ('[!a b, !!str c]\n', OK, OK),
            # The fix would break these, so they get compat rules (policy 2).
            ('[!a[b] c]\n', OK, FALLBACK),
            ('{a: !!str, , b}\n', OK, FALLBACK))
        self.check(
            ('![x] y\n', OK, OK),
            ('!a} b\n', "1:3 expected ' '", "1:3 expected ' '"))
        self.assertEqual(tokens('!If[x] y'), [('!', 'If[x]'), 'y'])
        self.assertEqual(tokens('!a, b'), [('!', 'a,'), 'b'])
        self.assertEqual(tokens('[!a,!b x]'),
                         ['<[>', ('!', 'a'), '<,>', ('!', 'b'), 'x', '<]>'])

    def test_f9_hash_in_tags(self):
        self.check(
            ('!a#b c\n', "1:3 expected ' '", OK),
            ('!<t:a#b> c\n', "1:6 expected '>'", OK),
            ('%TAG ! t:x#y\n---\n!a b\n', "1:11 expected ' '", OK),
            ('!a #b\n', OK, OK),
            ('%TAG ! t:x #y\n---\n!a b\n', OK, OK))

    def test_f10_byte_order_marks(self):
        self.check(
            ('a: 1\n...\n' + BOM + 'b: 2\n', '3:1 ' + NO_START, OK),
            ('a: 1\n' + BOM + '---\nb: 2\n', "3:1 could not find", OK),
            ('- "a"\n' + BOM + '# c\n\n---\nb\n', '4:1 could not find', OK),
            ('"a"\n' + BOM + '---\nb\n', '2:1 ' + NO_START, OK),
            ('a: 1\n' + BOM, "2:1 could not find", OK),
            (BOM + 'a: 1\n', OK, OK),
            ('a\n' + BOM + '---\nb\n', OK, OK),
            ('a: x' + BOM + 'y\n', OK, OK),
            # The fix would break this, so it gets compat rules (policy 2).
            ('\n' + BOM + '%a', OK, FALLBACK),
            # Not the start of a document: still part of the text.
            ('a: 1\n' + BOM + 'b: 2\n', OK, OK),
            ('a: 1\n' + BOM + 'b\n', "3:1 could not find", "3:1 could not find"))
        self.assertEqual(tokens('a\n' + BOM + '---\nb\n'),
                         ['a', '<<document start>>', 'b'])
        self.assertEqual(tokens('a: 1\n' + BOM + 'b: 2\n')[-4], BOM + 'b')
        # At the start of a document it isn't part of the key.
        self.assertEqual(tokens('\n' + BOM + 'a: 1\n')[2], 'a')
        self.assertEqual(tokens('a\n...\n' + BOM + 'b: 2\n')[4], 'b')
        self.assertEqual(tokens('[\n' + BOM + 'a]\n')[1], BOM + 'a')
        # In these places it is text.
        self.check(('%YAML 1.2\n' + BOM + '---\na\n', '2:1 ' + NO_START,
                    '2:1 ' + NO_START))
        self.assertEqual(tokens(' ' + BOM + 'a\n'), [BOM + 'a'])
        self.assertEqual(tokens('[a\n' + BOM + '---\n]\n'),
                         ['<[>', 'a ' + BOM + '---', '<]>'])

    def test_f11_content_after_document_end(self):
        self.check(
            ('a: 1\n...\nb: 2\n', '3:1 ' + NO_START, OK),
            ('...\n', '1:1 expected the node content', OK),
            ('...\n...\na\n...\n# c\nb\n', '1:1 expected the node content', OK),
            ('a\n...\n---\nb\n', OK, OK),
            ('a\n... # c\n', OK, OK),
            ('a\n... b\n', '2:5 ' + NO_START, '2:5 ' + NO_START),
            ('... b\n', '1:1 expected the node', '1:5 ' + NO_START),
            ('"a"\nb\n', '2:1 ' + NO_START, '2:1 ' + NO_START),
            # Only the document right after '...' can do without '---'.
            ('"a"\n...\n"b"\n"c"\n', '3:1 ' + NO_START, '4:1 ' + NO_START))

    def test_f12_long_keys_in_flow_mappings(self):
        long_key = '"' + 'k' * 1030 + '"'
        self.check(
            ('{"a"\n: b}\n', "2:1 expected ',' or '}'", OK),
            ('{a\n b\n : c}\n', "3:2 expected ',' or '}'", OK),
            ('{[a,\n b]: c}\n', "2:4 expected ',' or '}'", OK),
            ('{' + long_key + ': b}\n', "1:1034 expected ',' or '}'", OK),
            ('[{"a"\n: b}]\n', "2:1 expected ',' or '}'", OK),
            # Every line must be indented more than the enclosing block.
            ('k: {a\n b\n : c}\n', "3:2 expected ','", OK),
            ('k: {"a\n\n b"\n# note\n\n : c}\n', "6:2 expected ','", OK),
            ('k:\n  - {a\n   b\n   : c}\n', "4:4 expected ','", OK),
            ('k: {a\n# note\n : c}\n', "3:2 expected ','", OK),
            ('k: {a\nb\n : c}\n', "3:2 expected ','", "3:2 expected ','"),
            ('k: {"a\nb"\n : c}\n', "3:2 expected ','", "3:2 expected ','"),
            ("k: {'a\r\n\tb'\n : c}\n", "3:2 expected ','",
             "3:2 expected ','"),
            ('k:\n  - {a\n b\n    : c}\n', "4:5 expected ','",
             "4:5 expected ','"),
            ('k: {[a,\nb,\n c]: d}\n', "3:4 expected ','", "3:4 expected ','"),
            ('k: {["a\nb"]: d}\n', "2:4 expected ','", "2:4 expected ','"),
            ('k: {\nk\n : v}\n', "3:2 expected ','", "3:2 expected ','"),
            ('k: {"a"\n: v}\n', "2:1 expected ','", "2:1 expected ','"),
            ('k: {\na: b, c\n : d}\n', "3:2 expected ','", "3:2 expected ','"),
            ('k: {\n' + long_key + ': b}\n', '2:1033 expected',
             '2:1033 expected'),
            ('k: {"a\rb"\r : c}\r', "3:2 expected ','", "3:2 expected ','"),
            # Lines before the key don't matter.
            ('k: {\nx: y,\n a\n : b}\n', "4:2 expected ','", OK),
            # PyYAML always accepted keys on one line, indented or not.
            ('k: {\na: b}\n', OK, OK),
            ('k: {x: y\n, a: b}\n', OK, OK),
            # The limits stay everywhere else.
            ('["a"\n: b]\n', "2:1 expected ',' or ']'", "2:1 expected ',' or ']'"),
            ('[' + long_key + ': b]\n', "1:1034 expected", "1:1034 expected"),
            ('{x: ["a"\n: b]}\n', "2:1 expected ','", "2:1 expected ','"),
            (long_key + ': b\n', '1:1033 ' + NO_KEY, '1:1033 ' + NO_KEY),
            ('"a"\n: b\n', '2:1 ' + NO_START, '2:1 ' + NO_START),
            ('a: 1\n[b,\nc]\n', "3:1 could not find expected ':'",
             "3:1 could not find expected ':'"),
            ('k: {\nk\n:\nv\n}\n', "3:1 expected ',' or '}'",
             "3:1 expected ',' or '}'"))

    def test_f13_unindented_block_scalar(self):
        self.check(
            ('--- |\nfoo\n', '2:1 ' + NO_START, OK),
            ('--- >-\n\nfoo\n bar\n---\nb: 1\n', '3:1 ' + NO_START, OK),
            ('|\n\tfoo\n', '2:1 ' + TAB, OK),
            ('--- |\n  foo\n', OK, OK),
            ('--- |\n---\na\n', OK, OK),
            ('--- |\n# c\n', OK, OK),
            ('--- |1\n foo\n', OK, OK),
            ('a: |\nfoo\n', "3:1 could not find", "3:1 could not find"),
            ('- |\nfoo\n', '3:1 could not find', '3:1 could not find'),
            # The fix would break this, so it gets compat rules (policy 2).
            ('|\n%TAG !e! t:x\n---\n!e!a b\n', OK, FALLBACK))
        self.assertEqual(
            tokens('--- |\nfoo\n bar: 1\n# c\n...\n')[1], 'foo\n bar: 1\n# c\n')

    def test_f14_control_characters(self):
        bad = 'unacceptable character #x'
        self.check(
            ('"a\x7f\x80"\n', CRASH, OK),
            ("'\x9f'\n", CRASH, OK),
            ('a: b\x7f\n', CRASH, f'1:5 {bad}007f'),
            ('a: 1 # \x80\n', CRASH, f'1:8 {bad}0080'),
            ('a: |\n  x\x9f\n', CRASH, f'2:4 {bad}009f'),
            ('&\x7f a\n', CRASH, f'1:2 {bad}007f'),
            ('"\x07"\n', CRASH, f'1:2 {bad}0007'),
            ('"\\x7f"\n', OK, OK),
            ('"\x85\xa0"\n', OK, OK))

    def test_f15_directive_names(self):
        self.check(
            ('%a.b c\n---\n', '1:3 expected alphabetic', OK),
            ('%é\n---\n', '1:2 expected alphabetic', OK),
            ('%YAML1.2\n---\n', '1:7 expected alphabetic', OK),
            ('%FOO bar\n---\n', OK, OK),
            ('% a\n---\n', '1:2 expected alphabetic', '1:2 expected alphabetic'),
            ('%YAML 1.1#\n---\n', '1:10 expected a digit', '1:10 expected a digit'))

    def test_known_not_fixed(self):
        self.check(
            ('{: b}\n', '1:2 expected the node', '1:2 expected the node'),
            (': b\n', '1:1 expected <block end>', '1:1 expected <block end>'))


class Rules(Case):
    """Section 4."""

    def both(self, text, rules, compat, fixed, fallback=False):
        with self.subTest(text=text, rules=rules):
            original = self.pool.submit(original_lint, text, rules).result()
            self.assertEqual(original, compat)
            if compat != CRASH:
                self.assertEqual(lint(text, rules, compat=True), compat)
            self.assertEqual(lint(text, rules), fixed)
            self.assertEqual(ref.Active.fixed(), not fallback)

    def test_a_tab_counts_as_one_character(self):
        def tab_error(at):
            return [f'{at}: syntax error: {TAB} (syntax)']
        self.both('key:\t\tv\n', '{colons: enable}', tab_error('1:5'),
                  ['1:6: too many spaces after colon (colons)'])
        self.both('key:\tv\n', '{colons: enable}', tab_error('1:5'), [])
        self.both('a: b\t# note\n', '{comments: enable}', tab_error('1:5'),
                  ['1:6: too few spaces before comment: expected 2 (comments)'])
        self.both('a: b\t\t# note\n', '{comments: enable}', tab_error('1:5'), [])

    def test_tab_lines_do_not_set_the_indent_width(self):
        rules = '{indentation: enable}'
        first = f'2:1: syntax error: {TAB} (syntax)'
        self.both('{\n\ta: 1,\n\tb: 2\n}\n---\nc:\n    d: 1\n', rules,
                  [first], [])
        self.both('a:\n   \tb\nc:\n  d: 1\n', rules,
                  [first.replace('2:1', '2:4')], [])
        # The same for block scalars, by their first column (D13).
        rules = '{indentation: {check-multi-line-strings: true}}'
        self.both('--- |\n\tx\n---\nc:\n    d: 1\n', rules, [first], [])
        # Without tabs, the first width counts.
        wrong = '4:3: wrong indentation: expected 3 but found 2 (indentation)'
        self.both('a:\n   b\nc:\n  d: 1\n', rules, [wrong], [wrong])

    def test_unindented_block_scalars_are_indented_correctly(self):
        learn = '{indentation: {check-multi-line-strings: true}}'
        two = '{indentation: {spaces: 2, check-multi-line-strings: true}}'
        for start in ('--- |\n# c\n', '|\n# note\n', '|\n%x\n'):
            for more in ('---\na:\n  b: 1\n', '---\na:\n  b:\n    - 1\n'):
                for rules in (learn, two):
                    self.both(start + more, rules, [], [])
        no_start = ["2:1: syntax error: expected '<document start>', but found "
                    "'<scalar>' (syntax)"]
        self.both('--- |\nx\n\ny\n---\na:\n   b: 1\n', learn, no_start, [])
        self.both('--- >\nx\n  y\n', learn, no_start,
                  ['3:3: wrong indentation: expected 0 but found 2 '
                   '(indentation)'])
        # Indented ones still set the width, or must fit it.
        found = ['4:4: wrong indentation: expected 2 but found 3 (indentation)']
        self.both('--- |\n# c\n--- |\n   x\n', two, found, found)
        wrong = '{}: wrong indentation: expected {} but found {} (indentation)'
        found = [wrong.format('5:4', 2, 3)]
        self.both('--- |\n  x\n---\na:\n   b: 1\n', learn, found, found)
        found = [wrong.format('2:4', 2, 3)]
        self.both('--- |\n   x\n', two, found, found)

    def test_quoted_strings_keeps_needed_quotes(self):
        rules = '{quoted-strings: {required: only-when-needed}}'
        redundant = ['1:4: string value is redundantly quoted with any quotes '
                     '(quoted-strings)']
        self.both('a: "x\ty"\n', rules, [], [])
        self.both("a: 'x\ty'\n", rules, [], [])
        self.both("a: 'x\\ty'\n", rules, redundant, redundant)
        self.both('a: "x\\ty"\n', rules, [], [])
        # The original reads this one as a line break, and so as a space.
        self.both("a: 'x\x85y'\n", rules, redundant, [])
        for char in '\u2028\u2029':
            self.both(f"a: 'x{char}y'\n", rules, [], [])
        # The original already gets a byte order mark wrong. Section 4 fixes it.
        self.both(f"a: 'x{BOM}y'\n", rules, redundant, [])
        self.both("a: 'x y'\n", rules, redundant, redundant)

    def test_rescans_use_the_active_mode(self):
        rules = '{quoted-strings: {required: only-when-needed}}'
        redundant = ['1:4: string value is redundantly quoted with any quotes '
                     '(quoted-strings)']
        self.both("a: '&a.b c'\n", rules, [], [])
        self.both("a: '!a#b c'\n", rules, [], [])
        self.both("a: 'x?y'\n", rules, redundant, redundant)
        # With PyYAML's own rules this would crash, and so report nothing.
        self.both("a: 'x\x7f'\n", '{quoted-strings: {quote-type: double, '
                  'required: only-when-needed}}', CRASH,
                  ['1:4: string value is not quoted with double quotes '
                   '(quoted-strings)'])
        rules = '{line-length: {max: 9, allow-non-breakable-inline-mappings: true}}'
        self.both('a:\tbbbbbbbbbbbb\n', rules,
                  [f'1:3: syntax error: {TAB} (syntax)'], [])
        self.both('a: |\n  b:\tccccccccc c\n', rules,
                  ['2:10: line too long (16 > 9 characters) (line-length)'],
                  ['2:10: line too long (16 > 9 characters) (line-length)'])
        self.both('a: |\n  b c:\tccccccccc\n', rules,
                  ['2:10: line too long (16 > 9 characters) (line-length)'], [])

    def test_files_with_compat_rules_use_them_everywhere(self):
        text = f"a: 1\x85b: 'x{BOM}y'\n"
        rules = '{quoted-strings: {required: only-when-needed}}'
        found = ['2:4: string value is redundantly quoted with any quotes '
                 '(quoted-strings)']
        self.both(text, rules, found, found, fallback=True)

    def test_fixed_rules_return_when_compat_fails_too(self):
        rules = '{quoted-strings: {required: only-when-needed}}'
        redundant = ('1:4: string value is redundantly quoted with any quotes '
                     '(quoted-strings)')
        error = "2:1: syntax error: expected <block end>, but found ']' (syntax)"
        self.both("a: 'x\x85y'\n]\n", rules,
                  [redundant,
                   error.replace('2:1', '3:1')],
                  [error])


class CommandLine(unittest.TestCase):
    """Sections 1, 5 and 7, through the real command line."""
    maxDiff = None

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = folder.name

    def write(self, name, data):
        with open(os.path.join(self.folder, name), 'wb') as f:
            f.write(data if isinstance(data, bytes) else data.encode())

    def run_it(self, program, *args, stdin=b'', env=None):
        result = subprocess.run(
            [*program, *args], cwd=self.folder, input=stdin,
            capture_output=True, env={
                'PATH': '/usr/bin:/bin', 'HOME': self.folder, **(env or {})})
        return (result.returncode, result.stdout, result.stderr.decode())

    def reference(self, *args, **kwargs):
        code, out, err = self.run_it(REFERENCE, *args, **kwargs)
        self.assertNotIn('Traceback', err)
        return code, out.decode('utf-8', 'surrogateescape'), err

    def lints(self, data, rules='{}', **kwargs):
        """Output lines for one file on stdin."""
        if isinstance(data, str):
            data = data.encode()
        code, out, _ = self.reference('-f', 'parsable', '-d',
                                      f'rules: {rules}', '-',
                                      stdin=data, **kwargs)
        return code, out.splitlines()

    def crashes(self, *args, **kwargs):
        code, _, err = self.run_it(ORIGINAL, *args, **kwargs)
        self.assertEqual(code, 1)
        self.assertIn('Traceback', err)

    # Section 1

    def test_mode_choice(self):
        self.write('a.yaml', 'a:\tb\n')
        self.write('on', 'compat: true\nrules: {}\n')
        self.write('off', 'compat: false\nrules: {}\n')
        self.write('none', 'rules: {}\n')
        self.write('inherits', 'extends: ./on\n')
        self.write('deeper', 'extends: ./inherits\n')
        self.write('overrides', 'extends: ./on\ncompat: false\n')
        self.write('turns-on', 'extends: ./off\ncompat: yes\n')
        for config, args, compat in (
                ('none', [], False), ('on', [], True), ('off', [], False),
                ('inherits', [], True), ('deeper', [], True),
                ('overrides', [], False), ('turns-on', [], True),
                ('none', ['--compat'], True), ('off', ['--compat'], True),
                ('on', ['--no-compat'], False),
                ('inherits', ['--no-compat'], False),
                ('none', ['--compat', '--no-compat'], False),
                ('none', ['--no-compat', '--compat'], True)):
            with self.subTest(config=config, args=args):
                code, _, _ = self.reference('-c', config, *args, 'a.yaml')
                self.assertEqual(code, int(compat))
        self.assertEqual(self.run_it(ORIGINAL, '-c', 'on', 'a.yaml')[0], 1)

    def test_bad_compat_values(self):
        for value in ('1', 'null', '"true"', '[]'):
            with self.subTest(value=value):
                code, out, err = self.reference(
                    '-d', f'{{compat: {value}, rules: {{}}}}', '-')
                self.assertEqual((code, out, err), (
                    255, '', 'invalid config: compat should be true or false\n'))

    def test_config_files_follow_compat_rules(self):
        self.write('config', 'rules:\t{}\n')
        code, _, err = self.reference('-c', 'config', '-')
        self.assertEqual(code, 255)
        self.assertIn("found character '\\t'", err)

    def test_version(self):
        for args in (['--version'], ['-v'], ['--v']):
            self.assertEqual(self.reference(*args),
                             (0, 'yamlhound 0.1.0\n', ''))
        code, out, err = self.reference('--help')
        self.assertEqual((code, err), (0, ''))
        self.assertNotIn('yamllint', out)
        for option in ('--compat', '--no-compat', '-j N'):
            self.assertIn('\n  ' + option, out)

    def test_shortened_options(self):
        self.write('a.yaml', 'a: 1\n')
        for args in (['--no'], ['--n'], ['--no-'], ['--no-w'], ['--s'],
                     ['--config-d', 'rules: {}'], ['--li'], ['--form=parsable'],
                     ['-sfparsable'], ['--c'], ['--co'], ['--con']):
            with self.subTest(args=args):
                code, out, _ = self.run_it(ORIGINAL, *args, 'a.yaml')
                self.assertEqual(self.run_it(REFERENCE, *args, 'a.yaml')[:2],
                                 (code, out))
        self.write('tab.yaml', '---\na:\tb\n')
        self.assertEqual(self.reference('--com', 'tab.yaml')[0], 1)
        self.assertEqual(self.reference('--compat', '--no-c', 'tab.yaml')[0], 0)

    def test_jobs(self):
        self.write('a.yaml', 'a: 1 \n')
        plain = self.reference('a.yaml')
        for args in (['-j', '4'], ['-j1'], ['-sj4'], ['-j', '007']):
            with self.subTest(args=args):
                self.assertEqual(self.reference(*args, 'a.yaml'), plain)
        for value in ('0', '-1', 'x', '1.5', '', '１'):
            with self.subTest(value=value):
                self.assertEqual(self.reference('-j', value, 'a.yaml')[0], 2)

    # Section 5

    def test_bad_encoding(self):
        for data, line in (
                (b'a: 1\nb: \xc3\xa9\xff\n',
                 '2:5: [error] syntax error: file is not valid '
                 'UTF-8 (syntax)'),
                (b'a: \xc3', '1:4: [error] syntax error: file is not '
                 'valid UTF-8 (syntax)'),
                (b'\xff\xfea\0\n\0b', '2:1: [error] syntax error: file is '
                 'not valid UTF-16 (syntax)')):
            with self.subTest(data=data):
                self.crashes('-d', 'rules: {}', '-', stdin=data)
                self.assertEqual(self.lints(data, '{trailing-spaces: enable}'),
                                 (1, ['stdin:' + line]))

    def test_bad_characters(self):
        self.crashes('-d', 'rules: {}', '-', stdin=b'a: 1 \nb: \x07')
        text = '1:4: [error] syntax error: unacceptable character #x%s: ' \
               'special characters are not allowed (syntax)'
        for char, code in (('\x07', '0007'), ('\0', '0000'),
                           ('\ufffe', 'fffe'), ('\x7f', '007f')):
            for args in ('--compat', '--no-compat'):
                with self.subTest(char=char, args=args):
                    # The only problem, though ']' and ' ' are wrong too.
                    _, out, _ = self.reference(
                        args, '-f', 'parsable', '-', stdin=f'a: {char} \n]\n'.encode())
                    self.assertEqual(out, 'stdin:' + text % code + '\n')

    def test_positions_count_like_the_active_mode(self):
        for compat, places in ((True, ('2:2', '1:2', '4:1')),
                               (False, ('1:4', '1:2', '2:3'))):
            option = '--compat' if compat else '--no-compat'
            for bad in (b'\x07', b'\xff'):
                for text, place in zip(
                        ('a\u2028b', f'a{BOM}', '\r\n\x85\x85'), places):
                    with self.subTest(compat=compat, bad=bad, text=text):
                        _, out, _ = self.reference(
                            option, '-f', 'parsable', '-d', 'rules: {}', '-',
                            stdin=text.encode() + bad)
                        self.assertTrue(out.startswith(f'stdin:{place}: '), out)

    def test_disable_file_comes_first(self):
        for data in (b'# yamllint disable-file\n\xff', b'# yamllint disable-file\n\x07'):
            self.assertEqual(self.lints(data), (0, []))
        first = '# yamllint disable-file\n'
        for data in (b'\xff\xfe' + first.encode('utf-16-le') + b'\0\xdc',
                     b'\xfe\xff' + first.encode('utf-16-be') + b'\xdc\0',
                     BOM.encode() + first.encode() + b'\xff'):
            self.assertEqual(self.lints(data), (0, []))
        # The first line itself is bad.
        self.assertEqual(self.lints(b'# yamllint disable-file\xff\n')[0], 1)

    def test_escape_above_unicode(self):
        data = b'a: 1 \nb: "\\U00110000"\n'
        self.crashes('-d', 'rules: {}', '-', stdin=data)
        self.assertEqual(self.lints(data, '{trailing-spaces: enable}')[1], [
            'stdin:1:5: [error] trailing spaces (trailing-spaces)',
            'stdin:2:7: [error] syntax error: found escape sequence for a '
            'character above U+10FFFF (syntax)'])
        self.assertEqual(self.lints('"\\UFFFFFFFF"\n')[0], 1)
        self.assertEqual(self.lints('"\\U0010FFFF"\n'), (0, []))

    def test_huge_version_number(self):
        data = b'%YAML 1.' + b'1' * 5000 + b'\n---\n'
        self.crashes('-d', 'rules: {}', '-', stdin=data)
        self.assertEqual(self.lints(data), (0, []))

    def test_rules_that_crash_say_nothing(self):
        for data, rules in ((']\n', '{indentation: enable}'),
                            ('a: 1\n}\n', '{indentation: enable}'),
                            (']\n', '{key-ordering: enable}'),
                            ('"a": 1\n"b\\0": 2\n', '{key-ordering: enable}'),
                            ('#' * 90, '{line-length: enable}')):
            with self.subTest(data=data, rules=rules):
                self.crashes('-d', f'rules: {rules}', '-', stdin=data.encode())
                found = self.lints(data, rules)[1]
                self.assertEqual([f for f in found if '(syntax)' not in f], [])
        # Linting continues after the crash.
        found = self.lints('"b\\0": 1\n"c": 2\n"a": 3 \n',
                           '{key-ordering: enable, trailing-spaces: enable}')
        self.assertEqual(found[1], [
            'stdin:3:7: [error] trailing spaces (trailing-spaces)'])

    def test_state_after_a_crash(self):
        # ']' isn't the first token of its line for the rule, so 'd' is.
        self.assertEqual(self.lints('  ] c\n  ] d\n', '{indentation: enable}')[1][1:], [
            'stdin:2:5: [error] wrong indentation: expected 0 but found 4 '
            '(indentation)'])
        # A key that crashed isn't remembered, but those before it are.
        self.assertEqual(self.lints('b: 1\n"c\\0": 2\na: 3\nb: 4\n',
                                    '{key-ordering: enable}')[1], [
            'stdin:3:1: [error] wrong ordering of key "a" in mapping '
            '(key-ordering)'])

    def test_lone_surrogates_are_printed_as_escapes(self):
        data = b'"\\ud800": 1\n"\\ud800": 1\n'
        rules = '{key-duplicates: enable}'
        self.crashes('-d', f'rules: {rules}', '-', stdin=data)
        self.assertEqual(self.lints(data, rules)[1], [
            'stdin:2:1: [error] duplication of key "\\ud800" in mapping '
            '(key-duplicates)'])
        # Python prints these as raw bytes.
        data = data.replace(b'd800', b'dc80')
        args = ['-f', 'parsable', '-d', f'rules: {rules}', '-']
        expected = self.run_it(ORIGINAL, *args, stdin=data)
        self.assertIn(b'"\x80"', expected[1])
        self.assertEqual(self.run_it(REFERENCE, *args, stdin=data), expected)

    def test_config_problems(self):
        self.write('loop', 'extends: ./loop\n')
        self.write('latin', b'# \xff\nrules: {}\n')
        for args in (['-c', 'missing'], ['-c', 'latin'],
                     ['-c', '.'], ['-d', 'extends: missing'],
                     ['-d', 'extends: [a]'], ['-d', 'extends: 1'],
                     ['-d', '{ignore-from-file: missing, rules: {}}'],
                     ['-d', '{ignore: "!", rules: {}}'],
                     ['-d', '{rules: {colons: {ignore-from-file: missing}}}']):
            with self.subTest(args=args):
                self.crashes(*args, '-')
                code, out, err = self.reference(*args, '-')
                self.assertEqual((code, out), (255, ''))
                self.assertTrue(err.startswith('invalid config: '), err)
        # The original handles this one.
        self.assertEqual(self.run_it(ORIGINAL, '-c', 'loop', '-')[0], 255)
        self.assertEqual(self.reference('-c', 'loop', '-')[0], 255)

    def test_config_messages(self):
        """DECISIONS.md D24."""
        self.write('bad-regex', 'rules: {key-ordering: {ignored-keys: ["(?i)"]}}\n')
        self.write('bad-locale', 'locale: nonsense\nrules: {key-ordering: enable}\n')
        self.write('list-locale', 'locale: []\nrules: {}\n')
        self.write('two', 'extends: ./bad-regex\nrules: {nope: enable}\n')
        self.write('late', 'extends: ./bad-regex\nrules: 1\n')
        self.write('off', 'extends: ./bad-regex\nrules: {key-ordering: disable}\n')
        self.write('latin', b'rules: {}\n# \xff\n')
        regex = ('option "ignored-keys" of "key-ordering": unsupported regular '
                 'expression "(?i)"')
        for config, message in (
                ('extends: 1', 'extends should be a string'),
                ('a: [', "syntax error at 1:5: expected the node content, but "
                         "found '<stream end>'"),
                ('rules: *x', "syntax error at 1:8: found undefined alias 'x'"),
                ('a: \x07', 'unacceptable character #x0007'),
                ('a: 2020-13-45', 'a value is not valid'),
                ('a: !!binary é', 'a value is not valid'),
                ('extends: ./latin', 'file is not valid UTF-8'),
                ('extends: ./nope',
                 "[Errno 2] No such file or directory: './nope'"),
                ('{rules: {}, ignore: [a, "!"]}', 'invalid file pattern "!"'),
                ('{rules: {}, ignore: "[z-a]"}', 'invalid file pattern "[z-a]"'),
                ('rules: {nope: enable}', 'no such rule: "nope"'),
                ('rules: {1.0: enable}', 'rule names should be strings'),
                ('rules: {colons: {1: 1}}', 'option names should be strings'),
                ('rules: {braces: {forbid: 3}}', 'option "forbid" of "braces" '
                 "should be in (<class 'bool'>, 'non-empty')"),
                # The base file is checked first and completely.
                ('extends: ./two', regex),
                ('extends: ./off', regex),
                ('extends: ./late', 'rules should be a mapping'),
                ('extends: ./list-locale', 'locale should be a string')):
            with self.subTest(config=config):
                self.assertEqual(
                    self.reference('-d', config, '-'),
                    (255, '', f'invalid config: {message}\n'))
        # Not inherited, so the value doesn't matter.
        self.assertEqual(self.reference('-d', 'extends: ./bad-locale', '-')[0], 0)

    def test_config_limits(self):
        def nested(depth):
            return '{rules: {}, a: ' + '[' * depth + ']' * depth + '}'
        self.assertEqual(self.reference('-d', nested(490), '-')[0], 0)
        self.assertEqual(self.reference('-d', nested(491), '-'),
                         (255, '', 'invalid config: nested too deeply\n'))
        self.write('c0', 'rules: {}\n')
        for i in range(1, 491):
            self.write(f'c{i}', f'extends: ./c{i-1}\n')
        self.assertEqual(self.reference('-c', 'c489', '-')[0], 0)
        self.assertEqual(self.reference('-c', 'c490', '-'),
                         (255, '', 'invalid config: too many extends\n'))

    def merges(self, depth):
        lines = ['rules: {}', 'm0: &m0 {k: 1}']
        lines += [f'm{i}: &m{i} {{<<: *m{i-1}}}' for i in range(1, depth + 1)]
        return '\n'.join(lines) + '\n'

    def test_merge_depth(self):
        error = (255, '', 'invalid config: merged too deeply\n')
        value = (255, '', 'invalid config: a value is not valid\n')
        lazy = 'rules: {}\nm0: &m0 {}\nlist:\n' + ''.join(
            f'- &m{i} {{<<: *m{i-1}}}\n' for i in range(1, 491))
        for text, expected in (
                (self.merges(490), (0, '', '')),
                (self.merges(491), error),
                (self.merges(20000), error),
                # '<<: []' counts as 1.
                (self.merges(489).replace('{k: 1}', '{<<: []}'), (0, '', '')),
                (self.merges(490).replace('{k: 1}', '{<<: []}'), error),
                # The top level is built before what it merges.
                (lazy + '<<: *m489\n', (0, '', '')),
                (lazy + '<<: *m490\n', error),
                (lazy + '<<: [*m0, *m490, *m1]\n', error),
                # Only the last << counts.
                (lazy + '<<: *m490\n<<: *m0\n', (0, '', '')),
                ('{rules: {}, a: {<<: []}}', (0, '', '')),
                # A mapping that merges itself.
                ('{rules: {}, a: &a {<<: *a}}', error),
                ('{rules: {}, a: &a {<<: {<<: [*a]}}}', error),
                ('{rules: {}, a: &a {b: {<<: *a}}}', (0, '', '')),
                # Which error is first.
                ('{rules: {}, a: 2020-13-45, b: &b {<<: *b}}', value),
                ('{rules: {}, b: &b {<<: *b}, a: 2020-13-45}', value),
                ('{rules: {}, a: {c: 2020-13-45}, b: &b {<<: *b}}', value),
                ('{rules: {}, b: &b {<<: *b}, a: {c: 2020-13-45}}', error),
                ('{rules: {}, b: &b {<<: [1, *b]}}', error)):
            with self.subTest(text=text[-60:]):
                self.write('config', text)
                self.assertEqual(self.reference('-c', 'config', '-'), expected)

    def test_config_of_another_user(self):
        def result(value, *args, **env):
            return self.reference(*args, '-', env={
                'YAMLLINT_CONFIG_FILE': value, **env})
        self.write('mine', 'rules: 1\n')
        used = (255, '', 'invalid config: rules should be a mapping\n')
        self.assertEqual(result('~/mine'), used)
        self.assertEqual(result('mine'), used)
        for value in ('~', '~/none', '/~root', 'a~b'):
            self.assertEqual(result(value), (0, '', ''))
        for value in ('~root', '~root/mine', '~nobody-at-all/a/b'):
            message = value.partition('/')[0] + \
                ' in YAMLLINT_CONFIG_FILE is not supported\n'
            for args in ([], ['--compat'], ['--no-compat']):
                with self.subTest(value=value, args=args):
                    self.assertEqual(result(value, *args), (255, '', message))
        # Not used.
        self.assertEqual(result('~root/x', '-d', 'rules: {}'), (0, '', ''))
        # The encoding is checked first.
        self.assertEqual(
            result('~root', YAMLLINT_FILE_ENCODING='x')[2],
            'unsupported YAMLLINT_FILE_ENCODING "x"\n')
        self.write('.yamllint', 'rules: {}\n')
        self.assertEqual(result('~root/x'), (0, '', ''))

    def test_disable_comment_inside_an_unindented_block_scalar(self):
        rules = '{trailing-spaces: enable}'
        found = 'stdin:{}: [error] trailing spaces (trailing-spaces)'
        self.assertEqual(self.lints('--- |\n# yamllint disable\nx \n', rules)[1],
                         [found.format('3:2')])
        self.assertEqual(self.lints('---\n# yamllint disable\nx \n', rules)[1], [])

    def test_encoding_warning(self):
        self.assertEqual(
            self.reference('-d', 'rules: {}', '-',
                           env={'YAMLLINT_FILE_ENCODING': 'utf-8'}),
            (0, '', 'YAMLLINT_FILE_ENCODING is meant for temporary workarounds\n'))

    def test_usage_errors(self):
        for args, message in (
                ([], 'one of the arguments FILE_OR_DIR - is required'),
                (['--bad', 'x'], 'unrecognized arguments: --bad'),
                (['-j', '0', 'x'], 'argument -j: expected a whole number above 0'),
                (['-f', 'standrd', 'x'], "argument -f/--format: invalid choice: "
                 "'standrd' (choose from 'parsable', 'standard', 'colored', "
                 "'github', 'auto')")):
            with self.subTest(args=args):
                code, out, err = self.reference(*args)
                self.assertEqual((code, out), (2, ''))
                self.assertTrue(err.startswith('usage: yamlhound [-h] '))
                self.assertTrue(err.endswith(f'yamlhound: error: {message}\n'), err)

    def test_regex_options(self):
        for rule, option, more in (
                ('quoted-strings', 'extra-required', 'required: false, '),
                ('quoted-strings', 'extra-allowed', 'required: only-when-needed, '),
                ('key-ordering', 'ignored-keys', '')):
            with self.subTest(option=option):
                rules = f'{{{rule}: {{{more}{option}: ["^a", "(?=b)"]}}}}'
                code, out, err = self.reference('-d', f'rules: {rules}', '-')
                self.assertEqual((code, out, err), (
                    255, '', f'invalid config: option "{option}" of "{rule}": '
                    'unsupported regular expression "(?=b)"\n'))
        self.assertEqual(self.lints('b: 1\na: 1\n', '{key-ordering: {ignored-keys: ["^a$"]}}'),
                         (0, []))

    def test_locale(self):
        for name, rules, code in (
                ('C', '{key-ordering: enable}', 0),
                ('POSIX', '{key-ordering: enable}', 0),
                ('en_US.UTF-8', '{key-ordering: enable}', 255),
                ('nonsense', '{key-ordering: enable}', 255),
                ('nonsense', '{key-ordering: disable}', 0),
                ('nonsense', '{}', 0)):
            with self.subTest(name=name, rules=rules):
                self.assertEqual(self.reference(
                    '-d', f'{{locale: {name}, rules: {rules}}}', '-')[0], code)

    def test_encoding_variable(self):
        def result(name, data):
            return self.lints(data, env={'YAMLLINT_FILE_ENCODING': name})[0]
        for name in sorted(ref.ENCODINGS) + ['UTF-8', 'Utf-16LE']:
            with self.subTest(name=name):
                python = name.replace('-', '_')
                self.assertEqual(result(name, 'a: é\n'.encode(python)), 0)
        for name in ('latin-1', 'cp1252', 'nonsense', '', 'utf-7'):
            with self.subTest(name=name):
                self.assertEqual(result(name, b'a: 1\n'), 255)

    # Section 7

    def limited(self, *args, size=100):
        """Runs it with stdout in a file that can't grow past size."""
        import resource
        path = os.path.join(self.folder, 'out')
        with open(path, 'wb') as out:
            result = subprocess.run(
                [*REFERENCE, *args], cwd=self.folder, stdout=out,
                stderr=subprocess.PIPE, stdin=subprocess.DEVNULL,
                env={'PATH': '/usr/bin:/bin', 'HOME': self.folder},
                preexec_fn=lambda: resource.setrlimit(
                    resource.RLIMIT_FSIZE, (size, size)))
        return result.returncode, os.path.getsize(path), result.stderr.decode()

    def test_failed_write(self):
        self.write('small.yaml', 'a: 1 \n' * 5)
        self.write('large.yaml', 'a: 1 \n' * 5000)
        full = (255, 100, '[Errno 27] File too large\n')
        rules = ['-d', 'rules: {trailing-spaces: enable}']
        for args in (['small.yaml'], ['large.yaml'], ['-j', '4', 'large.yaml'],
                     # Only the first error is printed.
                     ['small.yaml', 'missing.yaml'],
                     ['--list-files', *['small.yaml'] * 20]):
            with self.subTest(args=args):
                self.assertEqual(self.limited(*rules, *args), full)
        self.assertEqual(self.limited('--help'), full)
        self.assertEqual(self.limited('--version', size=5),
                         (255, 5, '[Errno 27] File too large\n'))
        # Closed from the start: ignored, as in the original.
        for program in (ORIGINAL, REFERENCE):
            result = subprocess.run(
                ['/bin/sh', '-c', 'exec "$@" >&-', 'sh', *program, *rules,
                 'small.yaml'], cwd=self.folder, capture_output=True)
            self.assertEqual((result.returncode, result.stdout, result.stderr),
                             (1, b'', b''))

    def test_unreadable_file(self):
        self.write('a.yaml', 'a: 1 \n')
        args = ('-f', 'parsable', '-d', 'rules: {trailing-spaces: enable}',
                'a.yaml', 'missing.yaml', 'a.yaml')
        expected = self.run_it(ORIGINAL, *args)
        self.assertEqual(expected[0], 255)
        self.assertEqual(self.run_it(REFERENCE, *args), expected)
        self.assertEqual(self.run_it(REFERENCE, '-j', '3', *args), expected)


class Regex(unittest.TestCase):
    """The subset in REGEX.md."""

    ACCEPTED = ['', 'a', '^http://', r'^\{\{.*\}\}$', '^{{', '{', 'a{', 'a{x}',
                'a{}', '[]a]', '[^]a]', '[a-]', '[-a]', '[a-z0-9_.-]+', '(a|b)*',
                '(?:a|)+?', r'\d{2,4}', 'a{,3}', 'a{2,}', 'a{,}', '()', '|',
                r'\.\*\+\?\(\)\[\]\{\}\|\^\$\\\/\-\#\ ', r'\bfoo\b', r'[\w\s-]',
                r'[^\d\]]', r'\t\n\r\f\v', '}', ']', '[[]', '[&&]', '(^a)*',
                r'\A', r'\Aa', r'a|\A', r'(\A)*', r'\x41', r'\x4aA', r'\u0041',
                r'\u00e9+', r'[\x41-\u005A]', r'[\x5d\x2d-\x2F]', r'\x2a',
                r'\ud800', r'\x0a{2}',
                'a{2,1000}', 'a{1000,}', '(a{20}){50}', '(ab{20}c){50}',
                '(a{20}|b){50}', '(a*b+){1000}', 'a{500}b*c{500}', '(a{1000})?',
                '(a{1000}){,}', '(a{1000}){0}', '(a{1000}){1}', 'a{1000}b{1}c{0,1}',
                '(a{1000}){1,}?', 'a{500}|b{500}|', '(){1000}',
                'a{1000}', 'é', '[à-ü]', ' ', '^%.*%$', ';$', '^', '$', '[$^.]']
    REJECTED = ['(?i)a', '(?=a)', '(?!a)', '(?<=a)', '(?P<n>a)', '(?>a)',
                r'(a)\1', r'\0', r'\x4', r'\x4g', r'\u004', r'\u 041',
                r'\U00000041', r'\A*', r'\A{2}', r'[\A]', r'[\u0041-\x40]', r'\x٤1',
                r'\Z', r'\B', r'\N',
                r'\p{L}', r'[\b]', 'a**', 'a*+', 'a++', 'a?+', 'a{2}{3}', 'a{2}+',
                'a*??', '*', '+a', '?', '{2}', '(*)', 'a|*', '^*', '$+', r'\b?',
                '(', ')', '(a', 'a)', '[', '[]', '[^]', '[a', '[z-a]', r'[\w-z]',
                r'[a-\d]', '\\', 'a{3,2}', 'a{1001}', '(a{100}){11}', r'\é',
                r'\w{600}\w{600}', 'a{600}|b{600}', 'a{1000}(b{2})?',
                '(a{10}b{11}){50}', '(a{501}){2}', '(a{1000}|b{2})*', 'a{1000}b{,2}', 'a{1000,}b{2,}',
                '(a{999}b{2}){0}', '((a{10}){10}){10}b{2}', '(){1000}(){2}',
                '(' * 51 + ')' * 51, 'a{99999999999}', '(?', '(?:', '(?#c)']

    def test_accepted(self):
        for pattern in self.ACCEPTED:
            with self.subTest(pattern=pattern), warnings.catch_warnings():
                warnings.simplefilter('ignore')
                self.assertTrue(ref_regex.is_supported(pattern))
                re.compile(pattern)

    def test_rejected(self):
        for pattern in self.REJECTED:
            with self.subTest(pattern=pattern):
                self.assertFalse(ref_regex.is_supported(pattern))

    def test_same_answers_as_python(self):
        """Random patterns, matched by the small matcher below."""
        rng = random.Random(1)
        parts = ['a', 'b', '.', '^', '$', '|', '(', ')', '(?:', '*', '+', '?',
                 '{2}', '{1,2}', '{,1}', '{1,}', '{', '}', '[ab]', '[^a]', '[]-]',
                 r'\w', r'\W', r'\d', r'\D', r'\s', r'\S', r'\b', r'\.', '-', ',',
                 r'[\w-]', '[a-c1-3]', '1', ' ', r'\n', r'\A', r'\x61', r'\u0062',
                 r'[\x61-\u0063]', r'[^\x0a1]', r'\x7B']
        texts = ['', 'a', 'b', 'ab', 'aab', 'a\n', '\n', 'a\nb', '1', '٣', 'é_',
                 ' a', '\x85', '\x1c', '-', ']', '{', 'a{', '.', 'ba1 ,}', '²', 'Ⅷ']
        used = 0
        with warnings.catch_warnings():
            warnings.simplefilter('ignore')
            for _ in range(80000):
                pattern = ''.join(rng.choices(parts, k=rng.randint(1, 7)))
                try:
                    tree = ref_regex.parse(pattern)
                except ref_regex.Unsupported:
                    continue
                used += 1
                python = re.compile(pattern)
                for text in texts:
                    self.assertEqual(search(tree, text),
                                     bool(python.search(text)), (pattern, text))
        self.assertGreater(used, 10000)


def is_word(char):
    import unicodedata
    return char == '_' or unicodedata.category(char)[0] in 'LN'


def in_escape(letter, char):
    import unicodedata
    if letter in 'wW':
        found = is_word(char)
    elif letter in 'dD':
        found = unicodedata.category(char) == 'Nd'
    else:
        found = char in ('\t\n\v\f\r\x1c\x1d\x1e\x1f \x85\xa0\u1680\u2028\u2029'
                         '\u202f\u205f\u3000') or '\u2000' <= char <= '\u200a'
    return found == letter.islower()


def search(tree, text):
    """REGEX.md's meaning, written with sets of positions, not backtracking."""
    def one(item, char):
        kind = item[0]
        if kind == 'char':
            return char == item[1]
        if kind == 'dot':
            return char != '\n'
        if kind == 'escape':
            return in_escape(item[1], char)
        return item[1] != any(
            in_escape(m[1], char) if m[0] == 'escape' else m[1] <= char <= m[2]
            for m in item[2])

    def step(item, places):
        kind = item[0]
        if kind == 'any':
            out = set()
            for branch in item[1]:
                reached = places
                for part in branch:
                    reached = step(part, reached)
                out |= reached
            return out
        if kind == 'repeat':
            _, inner, least, most = item
            for _ in range(least):
                places = step(inner, places)
            out, count = set(places), least
            while places and (most is None or count < most):
                places = step(inner, places) - out
                out |= places
                count += 1
            return out
        if kind == 'start':
            return places & {0}
        if kind == 'end':
            return {p for p in places if p == len(text) or
                    p == len(text) - 1 and text[p] == '\n'}
        if kind == 'boundary':
            return {p for p in places
                    if (p > 0 and is_word(text[p-1])) !=
                    (p < len(text) and is_word(text[p]))}
        return {p + 1 for p in places if p < len(text) and one(item, text[p])}

    return bool(step(tree, set(range(len(text) + 1))))


if __name__ == '__main__':
    unittest.main()
