"""Proves that the runner catches problems. Fast, needs no case sets.

.cache/ref/bin/python -m unittest discover -s tests -p 'test_*.py'
"""

import contextlib
import glob
import importlib
import io
import os
import re
import shutil
import sys
import tempfile
import time
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import cases      # noqa: E402
import check      # noqa: E402
import execute    # noqa: E402
import extra      # noqa: E402
import fuzz       # noqa: E402
import growth     # noqa: E402
import run        # noqa: E402

# Prints one finding per input line that has a tab, and exits 1 if any.
GOOD = r'''
import sys, time, os
lines = open('in.yaml', 'rb').read().split(b'\n')
out = [b'in.yaml:%d:1: tab\n' % n for n, x in enumerate(lines, 1)
       if b'\t' in x]
code = 1 if out else 0
CHANGE
sys.stdout.buffer.write(b''.join(out))
sys.stdout.flush()
sys.exit(code)
'''
TRACEBACK = ('sys.stdout.buffer.write(b"".join(out[:1])); '
             'raise ValueError("x")')


class Harness(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix='yamlhound-harness-')
        self.addCleanup(shutil.rmtree, self.dir)
        self.allowlist = self.path('allowlist.txt', '')
        self.good = self.fake('good')
        self.addCleanup(setattr, run, 'FAILURES', run.FAILURES)
        run.FAILURES = os.path.join(self.dir, 'failures')
        self.addCleanup(setattr, cases, 'CASES', cases.CASES)
        cases.CASES = self.dir
        self.sets = os.path.join(self.dir, 'cases.jsonl')
        cases.save(self.sets, [
            cases.lint('t/none', 'a: 1\n', None),
            cases.lint('t/one', 'a: 1\n\tb\n', None),
            cases.lint('t/three', 'x\n\ta\n\tb\nx\n\tc\nx\n', None),
        ])

    def path(self, name, text):
        path = os.path.join(self.dir, name)
        with open(path, 'w', encoding='utf-8') as f:
            f.write(text)
        return path

    def fake(self, name, change='pass'):
        path = self.path(name, f'#!{sys.executable}' +
                         GOOD.replace('CHANGE', change))
        os.chmod(path, 0o700)
        return path

    def compare(self, right, *options, left=None, main=run.main):
        """Returns (exit code, what was printed)."""
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = main([
                left or self.good, right, '--sets', self.sets, '--jobs', '2',
                '--allowlist', self.allowlist, *options])
        return code, out.getvalue()

    def entry(self, bad, name, reason='known'):
        """The allowlist line for this case, made from all.txt."""
        self.path('allowlist.txt', '')
        self.compare(bad)
        newest = max(glob.glob(os.path.join(run.FAILURES, '*', 'all.txt')),
                     key=os.path.getmtime)
        with open(newest, encoding='utf-8') as f:
            for line in f:
                words = line.split()
                if words[1] == name:
                    return ' '.join([*words[:4], reason]) + '\n'
        return self.fail(f'{name} does not differ')

    def assert_caught(self, change, kind, failing, *options, **more):
        code, out = self.compare(self.fake('bad', change), *options, **more)
        self.assertEqual(code, 1, out)
        self.assertIn(f'{len(failing)} different ({len(failing)} {kind})', out)
        for name in failing:
            self.assertIn(f'\n  t/{name}  (', out)

    def test_same(self):
        code, out = self.compare(self.fake('copy'))
        self.assertEqual(code, 0, out)
        self.assertIn('3 same, 0 different', out)

    def test_one_byte(self):
        self.assert_caught('out = [x.replace(b"5:1", b"5:2") for x in out]',
                           'output', ['three'])

    def test_exit_code(self):
        self.assert_caught('code = 2 if code else 0', 'exit',
                           ['one', 'three'])

    def test_order(self):
        self.assert_caught('out.reverse()', 'output', ['three'])

    def test_missing_last_line(self):
        self.assert_caught('out = out[:-1]', 'output', ['one', 'three'])

    def test_missing_last_newline(self):
        self.assert_caught('out[-1:] = [x[:-1] for x in out[-1:]]', 'output',
                           ['one', 'three'])

    def test_extra_line(self):
        self.assert_caught('out.append(b"x\\n")', 'output',
                           ['none', 'one', 'three'])

    def test_hang(self):
        self.assert_caught('len(out) > 1 and time.sleep(99)', 'hang',
                           ['three'], '--timeout', '1')

    def test_crash_by_signal(self):
        self.assert_caught('len(out) > 1 and os.abort()', 'crash', ['three'])

    def test_crash_by_exit_code(self):
        self.assert_caught('code = 101 if code else 0', 'crash',
                           ['one', 'three'])

    def test_both_crash_in_the_same_way(self):
        bad = self.fake('left', 'len(out) > 1 and os.abort()')
        self.assert_caught('len(out) > 1 and os.abort()', 'crash', ['three'],
                           left=bad)

    def test_prefix_rule(self):
        def outputs(left, right):
            done = {'stderr': b'', 'error': None, 'exit': 1}
            return [{**done, 'stdout': left, 'stderr':
                     b'x\nTraceback (most recent call last):\n  y\n'},
                    {**done, **right}]

        original = run.Program.__new__(run.Program)
        original.kind = 'original'
        port = run.Program.__new__(run.Program)
        port.kind = 'port'
        for left, right, check, good in (
                (b'a\n', {'stdout': b'a\nb\n'}, 'original', True),
                (b'a\n', {'stdout': b'a\n', 'exit': 0}, 'original', True),
                (b'', {'stdout': b''}, 'original', True),
                (b'a\n', {'stdout': b'b\na\n'}, 'original', False),
                (b'a\n', {'stdout': b''}, 'original', False),
                (b'a\n', {'stdout': b'a\nb\n'}, 'exact', False),
                (b'a\n', {'stdout': b'a\n', 'exit': -6}, 'original', False),
                (b'a\n', {'stdout': b'a\n', 'error': 'timeout'}, 'original',
                 False),
                (b'a\n', {'stdout': b'a\n', 'stderr':
                          b'Traceback (most recent call last):\n'},
                 'original', False)):
            with self.subTest(left=left, right=right, check=check):
                found = run.compare([original, port], outputs(left, right),
                                    check)
                self.assertEqual(found is None, good, found)

    def test_prefix_rule_needs_a_traceback(self):
        # Extra output is wrong if the original finished normally.
        self.assert_caught('out.append(b"x\\n")', 'output',
                           ['none', 'one', 'three'], '--check', 'original')

    def test_traceback_in_a_port(self):
        self.assert_caught(f'if len(out) > 1: {TRACEBACK}', 'crash',
                           ['three'])

    def test_stderr(self):
        change = 'print("x", file=sys.stderr)'
        self.assertEqual(self.compare(self.fake('bad', change))[0], 0)
        self.assert_caught(change, 'stderr', ['none', 'one', 'three'],
                           '--stderr')

    def test_allowlist(self):
        bad = self.fake('bad', 'out.reverse()')
        entry = self.entry(bad, 't/three')
        self.path('allowlist.txt', '# x\n' + entry)
        code, out = self.compare(bad)
        self.assertEqual(code, 0, out)
        self.assertIn('2 same, 1 allowed, 0 different', out)
        # Entries of other comparisons don't count.
        self.assertEqual(self.compare(bad, '--mode', 'fixed')[0], 1)

        # It accepts one output, and one version of the case.
        worse = self.fake('bad', 'out.reverse(); out.append(b"x")')
        code, out = self.compare(worse, '--only', 't/three')
        self.assertEqual(code, 1)
        self.assertIn('the output is not the one that was accepted', out)
        scope, name, _hash, *rest = entry.split()
        self.path('allowlist.txt', ' '.join([scope, name, 'x', *rest]))
        code, out = self.compare(self.fake('bad', 'out.reverse()'))
        self.assertEqual(code, 1)
        self.assertIn('the case has changed', out)

        self.path('allowlist.txt', entry + entry)
        with self.assertRaisesRegex(run.Unusable, 'here twice'):
            self.compare(bad)
        self.path('allowlist.txt', entry.replace('known', ''))
        with self.assertRaisesRegex(run.Unusable, 'a reason'):
            self.compare(bad)

    def test_unused_allowlist_entries(self):
        self.path('allowlist.txt', 'port-compat t/three x y known\n')
        code, out = self.compare(self.fake('copy'))
        self.assertEqual(code, 1)
        self.assertIn('line 1: unused, t/three', out)

        self.path('allowlist.txt', 'port-compat t/gone x y known\n')
        os.rename(self.sets, os.path.join(self.dir, 'yamllint.jsonl'))
        with mock.patch.object(run, 'SETS', ('yamllint',)), \
                mock.patch.object(run, 'MINIMUM', {'yamllint': 3}):
            self.sets = 'yamllint'
            code, out = self.compare(self.fake('copy'))
        self.assertEqual(code, 1)
        self.assertIn('no case is named t/gone', out)

    def test_allowlist_does_not_hide_crashes(self):
        bad = self.fake('bad', 'len(out) > 1 and os.abort()')
        self.path('allowlist.txt', self.entry(bad, 't/three'))
        self.assertEqual(self.compare(bad)[0], 1)

    def test_case_that_may_differ_from_the_original(self):
        fine = {'stdout': b'a', 'stderr': b'', 'exit': 0, 'error': None}
        judge = run.Judge.expected
        for failure, field, good in (
                (('output', ''), {'differs': 'x'}, True),
                (('output', ''), {}, False),
                (('crash', ''), {'differs': 'x'}, False)):
            found = judge(field, failure)
            self.assertEqual(found[0] == 'by the spec', good)
        self.assertIsNone(judge({'differs': 'x'}, None))
        # The reference never gets that exception.
        programs = [mock.Mock(kind=k) for k in ('reference', 'port')]
        judge = run.Judge(programs, [run.Comparison('', 0, 1, '', 'exact')])
        self.assertTrue(judge({'differs': 'x'},
                              [fine, {**fine, 'stdout': b'b'}]))

    def test_missing_empty_or_small_sets(self):
        with self.assertRaisesRegex(run.Unusable, 'does not exist'):
            self.compare(self.good, '--sets', 'yamllint')
        for name, count in ('yamllint', 1), ('suite', 0):
            cases.save(os.path.join(self.dir, name + '.jsonl'),
                       cases.load(self.sets)[:count])
            with self.assertRaisesRegex(run.Unusable, f'has {count} cases'):
                self.compare(self.good, '--sets', name)
        cases.save(self.sets, [])
        with self.assertRaisesRegex(run.Unusable, 'has 0 cases'):
            self.compare(self.good)

    def test_each_run_has_its_own_failures(self):
        bad = self.fake('bad', 'out.reverse()')
        self.compare(bad)
        self.compare(bad)
        self.assertEqual(len(os.listdir(run.FAILURES)), 2)

    def test_repeated_case(self):
        # Fails at the third run only.
        change = """
seen = os.path.join(os.environ['COUNT'])
with open(seen, 'a') as f: f.write('x')
if os.path.getsize(seen) == 3: out.append(b'x')
"""
        cases.save(self.sets, [
            cases.lint('t/race', '\t\n', None, repeat=5,
                       env={'COUNT': os.path.join(self.dir, 'count')})])
        self.assert_caught(change, 'unstable', ['race'])

    @unittest.skipIf(os.geteuid() == 0, 'root can read everything')
    def test_permissions(self):
        locked = {**cases.pack('\t'), 'mode': 0}
        cases.save(self.sets, [cases.make(
            't/locked', {'d/in.yaml': locked,
                         'd': {'dir': 1, 'mode': 0o500}}, args=['x'])])
        change = """
try: open('d/in.yaml')
except PermissionError: out.append(b'locked')
"""
        with open(os.path.join(self.dir, 'cases.jsonl'), 'rb') as f:
            self.assertIn(b'"mode": 0', f.read())
        simple = self.path('simple', f'#!{sys.executable}\nimport os, sys\n'
                           f'out = []{change}\nprint(out)\n')
        os.chmod(simple, 0o700)
        other = self.path('other', f'#!{sys.executable}\nprint([b"locked"])')
        os.chmod(other, 0o700)
        code, out = self.compare(simple, left=other)
        self.assertEqual(code, 0, out)
        with mock.patch.object(os, 'geteuid', return_value=0), \
                self.assertRaisesRegex(run.Unusable, 'no cases'):
            self.compare(simple, left=other)

    def test_old_files_only(self):
        old, new = self.path('old', ''), self.path('new', '')
        os.utime(old, (0, time.time() - 8 * 86400))
        execute.remove_old(os.path.join(self.dir, '*'))
        self.assertFalse(os.path.exists(old))
        self.assertTrue(os.path.exists(new))

    def test_policy_rule(self):
        error = '1:2: [error] syntax error: x (syntax)\n'
        for text, names in (
                ('a.yaml:' + error, {b'a.yaml'}),
                ('a.yaml:1:2: [error] syntax errors (x)\n', set()),
                ('a.yaml:1:2: [warning] x: syntax error: y\n', set()),
                ('a.yaml\n  1:1  warning  x  (y)\n'
                 '  1:2       error    syntax error: x (syntax)\n\n'
                 'b.yaml\n  1:1       error    x  (y)\n', {b'a.yaml'}),
                ('\x1b[4ma.yaml\x1b[0m\n  \x1b[2m1:2\x1b[0m       '
                 '\x1b[31merror\x1b[0m    syntax error: x (syntax)\n',
                 {b'a.yaml'}),
                ('::group::a.yaml\n::error file=a.yaml,line=1,col=2::1:2 '
                 'syntax error: x (syntax)\n::endgroup::\n', {b'a.yaml'}),
                # A key with newlines in a message, before a syntax error.
                ('a.yaml:1:1: [error] key "x\n\n\'" in mapping (a-b)\n'
                 'a.yaml:' + error, {b'a.yaml'}),
                ('a.yaml\n  1:1       error    key "x\n\n\'" in mapping  '
                 '(a-b)\n  1:2       error    syntax error: x (syntax)\n\n'
                 'b.yaml\n  1:2       error    syntax error: x (syntax)\n\n',
                 {b'a.yaml', b'b.yaml'}),
                ('::group::a.yaml\n::error file=a.yaml,line=1,col=1::1:1 '
                 '[a-b] key "x\n\n\'" in mapping\n::error file=a.yaml,line=1,'
                 'col=2::1:2 syntax error: x (syntax)\n', {b'a.yaml'})):
            with self.subTest(text=text):
                self.assertEqual(run.syntax_errors(text.encode()), names)
        self.assert_caught(
            'if "--no-compat" in sys.argv and code: '
            f'out = [b"""in.yaml:{error}"""]',
            'policy', ['one', 'three'], '--check', 'policy')

    def test_check_two_ports(self):
        self.assertEqual(self.compare(
            self.fake('copy'), main=check.main)[0], 0)
        for flag, title in (('"--compat" in sys.argv', '--compat'),
                            ('"--no-compat" in sys.argv', '--no-compat'),
                            ('len(sys.argv) == 4', 'neither')):
            code, out = self.compare(self.fake(
                'bad', f'{flag} and print("x", file=sys.stderr)'),
                main=check.main)
            self.assertEqual(code, 1, out)
            self.assertEqual(re.findall(r'FAIL .*, (\S+) \(T5\): 0 same', out),
                             [title])

    def test_terminal(self):
        def output(change, timeout=60):
            worker = execute.Worker([], tempfile.mkdtemp(dir=self.dir), timeout)
            return worker.run_tty(execute.Program(self.fake('tty', change)), [],
                                  {}, self.dir, self.path('in.yaml', ''))

        # More than a terminal holds, so it must be read all the time.
        found = output('out = [b"x" * 300_000, b"\\n"]; code = 3')
        self.assertEqual(found, {'exit': 3, 'stdout': b'x' * 300_000 + b'\r\n',
                                 'stderr': b'', 'error': None})
        found = output('print(sys.stdout.isatty(), flush=True); time.sleep(99)',
                       timeout=1)
        self.assertEqual((found['stdout'], found['error']),
                         (b'True\r\n', 'hang'))

    def test_growth(self):
        # Work that is linear, then quadratic, in the size of the input.
        for power, good in (1, True), (2, False):
            port = self.path('slow', f'#!{sys.executable}\nimport sys, os\n'
                             'n = os.path.getsize(sys.argv[-1]) / 250_000\n'
                             f'sum(range(int(3e6 * n ** {power})))\n')
            os.chmod(port, 0o700)
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                self.assertEqual(growth.check(port, ['keys']), good)
            self.assertIn('2 checks, 0' if good else '2 failed', out.getvalue())

    def test_nothing_to_compare(self):
        with self.assertRaises(run.Unusable):
            self.compare(self.good, '--only', 'nope')
        with self.assertRaises(run.Unusable):
            self.compare(os.path.join(self.dir, 'missing'))

    def test_shrink(self):
        noise = ''.join(f'line {i}\n' for i in range(40))
        cases.save(self.sets, [cases.lint(
            't/big', f'{noise}\tone\n{noise}\ttwo\n{noise}',
            'rules: {}\nextends: default\n')])
        code, out = self.compare(self.fake('bad', 'out.reverse()'),
                                 '--shrink', 't/big')
        self.assertEqual(code, 1)
        small = cases.load(glob.glob(
            os.path.join(run.FAILURES, '*', 'shrunk.jsonl'))[0])[0]
        self.assertEqual(cases.get_input(small), b'\t\n\t', out)
        self.assertEqual(small['config'], '')

    def test_flags_and_modes(self):
        change = 'out = [repr(sys.argv[1:]).encode()]'
        for mode, flag in (('compat', '--compat'), ('fixed', '--no-compat')):
            self.fake('bad', change)
            _, out = self.compare(self.fake('bad', change), '--mode', mode,
                                  '--right-args=-j 4')
            self.assertIn(f"['{flag}', '-j', '4', '-f', 'parsable', "
                          "'in.yaml']", out)


@unittest.skipUnless(os.path.exists(run.PYTHON), 'no reference environment')
class WithOriginal(unittest.TestCase):
    """The parts that need the original yamllint."""

    CASES = [
        cases.lint('o/fine', '---\na: 1\n', 'extends: default\n'),
        cases.lint('o/crash', '---\na:  1\n}\n', 'extends: default\n'),
        cases.lint('o/bad-config', 'a: 1\n', 'rules: {nope: enable}\n'),
        cases.lint('o/stdin', '', None, stdin=cases.pack('a:  1')),
        cases.lint('o/tty', 'a:  1', 'extends: default\n', args=[], tty=True),
        cases.lint('o/locale', 'é: 1\nz: 2\n',
                   'rules: {key-ordering: enable}\n',
                   env={'LC_ALL': 'en_US.UTF-8', 'PYTHONUTF8': '0'}),
        cases.make('o/paths', {'d/b.yaml': cases.pack('a:  1\n'),
                               'd/a.yml': cases.pack('a:  1\n')},
                   args=['-f', 'parsable', cases.CASE_DIR + '/d']),
    ]
    CASES[3]['args'][-1] = '-'

    def setUp(self):
        self.addCleanup(setattr, execute, 'RESULTS', execute.RESULTS)
        execute.RESULTS = tempfile.mkdtemp(prefix='yamlhound-harness-')
        self.addCleanup(shutil.rmtree, execute.RESULTS)

    def test_batched_single_and_cached_are_the_same(self):
        single = run.run_all(self.CASES, [
            run.Program('original', single=True)], 2)
        batched = run.run_all(self.CASES, [run.Program('original')], 2)
        cached = run.run_all(self.CASES, [run.Program('original')], 2)
        self.assertEqual(single, batched)
        self.assertEqual(batched, cached)
        out = {name: value[0] for name, value in single.items()}
        self.assertEqual(out['o/fine']['exit'], 0)
        self.assertTrue(run.has_traceback(out['o/crash']))
        self.assertIn(b'in.yaml:2:4:', out['o/crash']['stdout'])
        self.assertEqual(out['o/bad-config']['exit'], 255)
        self.assertIn(b'stdin:1:4:', out['o/stdin']['stdout'])
        self.assertIn(b'\x1b[4m', out['o/tty']['stdout'])
        self.assertIn(b'@@CASE@@/d/b.yaml:1:4:', out['o/paths']['stdout'])

    def test_one_time_traceback_is_not_kept(self):
        fine = {'stdout': b'', 'stderr': b'', 'exit': 0, 'error': None}
        bad = {**fine, 'stderr': b'Traceback (most recent call last):\n'}
        program = mock.Mock(kind='original')
        worker = execute.Worker([], execute.RESULTS, 9)
        for results, expected in (([bad, fine, fine], fine),
                                  ([bad, bad], bad),
                                  ([bad, fine, bad, fine],
                                   {**fine, 'error': 'unstable'})):
            with mock.patch.object(worker, 'start', side_effect=results):
                self.assertEqual(worker.settled(program, {}, None, None),
                                 expected)

    def test_version_covers_the_interpreter(self):
        program = run.Program('original')
        real = execute.subprocess.run

        def other(*args, **options):
            done = real(*args, **options)
            done.stdout += 'x'
            return done

        with mock.patch.object(execute.subprocess, 'run', other):
            self.assertNotEqual(program.version, program.find_version())
        self.assertEqual(program.version, program.find_version())

    def test_full_check_of_the_reference_and_of_a_bad_port(self):
        folder = tempfile.mkdtemp(prefix='yamlhound-harness-')
        self.addCleanup(shutil.rmtree, folder)
        sets = os.path.join(folder, 'cases.jsonl')
        cases.save(sets, [*self.CASES[:4],
                          cases.lint('o/tab', 'a:\tb\n', 'rules: {}\n')])
        with open(execute.SCRIPTS['reference'], encoding='utf-8') as f:
            text = f.read()
        path = os.path.dirname(execute.SCRIPTS['reference'])
        start = f'import sys; sys.path.insert(0, {path!r})\n'
        self.assertIn('__main__', text)
        for change, failing in (
                ('', 0),
                # Fixes on by default: only the run without a flag sees it.
                ('sys.argv += ["--compat"] * '
                 'all("compat" not in a for a in sys.argv)', 1),
                ('sys.stderr.write("x")', 3),
                ('"--no-compat" in sys.argv and print('
                 '"in.yaml:1:1: [error] syntax error: x (syntax)")', 2)):
            port = os.path.join(folder, f'port{failing}.py')
            with open(port, 'w', encoding='utf-8') as f:
                f.write(f'{start}{change}\nimport yamlhound_ref\n'
                        'yamlhound_ref.main()\n')
            out = io.StringIO()
            with contextlib.redirect_stdout(out), \
                    mock.patch.object(run, 'FAILURES', folder + '/f'):
                code = check.main([port, '--sets', sets, '--jobs', '2'])
            with self.subTest(change=change):
                self.assertEqual(code, 1 if failing else 0, out.getvalue())
                self.assertEqual(out.getvalue().count('FAIL '), failing,
                                 out.getvalue())

    def test_extract_reports_problems(self):
        import extract
        with mock.patch.object(extract, 'yamllint_cases',
                               lambda: ([], ['a test failed'])), \
                mock.patch.object(extract, 'suite_cases', list), \
                mock.patch.object(extract, 'corpus_cases', list), \
                mock.patch.object(cases, 'save') as save, \
                contextlib.redirect_stdout(io.StringIO()) as out:
            self.assertEqual(extract.main(), 1)
        save.assert_not_called()
        self.assertIn('a test failed', out.getvalue())

    def test_cache_key_covers_input_config_and_arguments(self):
        case = self.CASES[0]
        changed = [case, {**case, 'config': 'extends: relaxed\n'},
                   {**case, 'args': ['in.yaml']}, {**case, 'env': {'A': '1'}},
                   cases.with_input(case, b'b: 1\n')]
        self.assertEqual(len({cases.digest(c) for c in changed}), 5)
        self.assertEqual(cases.digest(case),
                         cases.digest({**case, 'name': 'x', 'expect': 1}))

    def test_fuzz_config_covers_every_option(self):
        found = {}
        folder = os.path.join(os.path.dirname(os.path.dirname(run.PYTHON)),
                              'lib')
        for where, _dirs, names in os.walk(folder):
            if where.endswith('yamllint/rules'):
                for name in names:
                    if not name.endswith('.py'):
                        continue
                    with open(os.path.join(where, name),
                              encoding='utf-8') as f:
                        text = f.read()
                    rule = re.search(r"^ID = '(.*)'", text, re.M)
                    if rule:
                        conf = re.search(r'^CONF = \{(.*?)\}', text,
                                         re.M | re.S)
                        found[rule[1]] = set(re.findall(
                            r"'([\w-]+)':", conf[1])) if conf else set()
        self.assertEqual(len(found), 23)
        self.assertEqual({k: set(v) for k, v in fuzz.OPTIONS.items()}, found)


class Fuzz(unittest.TestCase):
    BASES = [fuzz.SNIPPETS, [b'a:\n  - b: [1, 2]\n  - "c"  # d\n']]

    def test_same_seed_gives_the_same_cases(self):
        def build(seed):
            return [fuzz.build_one(seed, i, self.BASES) for i in range(500)]
        first = build(1)
        importlib.reload(fuzz)
        self.assertEqual(first, build(1))
        self.assertNotEqual([c['files'] for c in first],
                            [c['files'] for c in build(2)])

    def test_every_kind_of_case_is_made(self):
        found = [fuzz.build_one(1, i, self.BASES) for i in range(5000)]
        texts = [c['config'] or '' for c in found]
        texts += [v.get('t', '') for c in found for v in c['files'].values()]
        folders = [c for c in found if len(c['files']) > 1]
        self.assertGreater(len(folders), 200)
        for pattern in (r'extends: \./base2', r'ignore: .*!', r'ignore: .*\*\*',
                        r'disable rule:\S+ rule:\S+', '😀{1020}',
                        r'ignored-keys: \[".*\[', r'"b(\((\?:)?){20}',
                        r'(?m)^a: !t\n- !t'):
            self.assertTrue(any(re.search(pattern, t) for t in texts), pattern)


class Extra(unittest.TestCase):
    def test_cases_are_different_and_complete(self):
        found = extra.build()
        self.assertEqual(len({c['name'] for c in found}), len(found))
        self.assertGreaterEqual(len(found), run.MINIMUM['extra'])
        self.assertEqual(found, extra.build())


if __name__ == '__main__':
    unittest.main()
