"""Builds the case sets in .cache/cases/. Run it with .cache/ref/bin/python.

  yamllint   yamllint's own tests, captured by running them with hooks
  suite      the YAML test suite, decoded from its visible markers
  corpus     every file of both corpora, plus runs over the whole folders

A set is only written if nothing went wrong. Exit code 1 if something did.
"""

import contextlib
import functools
import io
import locale
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

import yaml

import cases
import run
import yamllint.rules
from yamllint import cli, linter
from yamllint import config as yl_config
from yamllint.rules import new_lines

CORPUS = cases.CORPUS
TMP = os.path.realpath(tempfile.gettempdir())
FLAGS = ('-f', 'parsable')

# Every rule on, with the options that are off by default.
STRICT = '''\
extends: default
rules:
  anchors: {forbid-duplicated-anchors: true, forbid-unused-anchors: true}
  braces: {forbid: non-empty}
  brackets: {min-spaces-inside: 1, max-spaces-inside: 1}
  document-end: enable
  empty-values: enable
  float-values: {require-numeral-before-decimal: true,
                 forbid-scientific-notation: true,
                 forbid-nan: true, forbid-inf: true}
  indentation: {spaces: 2, indent-sequences: consistent,
                check-multi-line-strings: true}
  key-duplicates: {forbid-duplicated-merge-keys: true}
  key-ordering: enable
  line-length: {max: 40, allow-non-breakable-inline-mappings: true}
  octal-values: enable
  quoted-strings: {quote-type: single, required: only-when-needed,
                   check-keys: true}
  truthy: {check-keys: true, level: error}
'''
# What the config tests' configs are tried on.
PROBE = '''\
key:   value
key: [ 1,2 ]
"a" : {b: yes}
list:
- 010
-   .5  # x
#comment
text: "quoted"  \n'''
# Calls that can't become a case. Any other number needs a look.
TESTS = 430
DROPPED = {'input is int, a Python API check': 1,
           'input is list, a Python API check': 1,
           'the test pretends to be on another system': 5,
           'uses a rule that exists only in the test': 31}


class Dropped(Exception):
    """This call can't be turned into a command line."""


class Capture:
    """Turns calls into yamllint, made by its tests, into cases."""

    def __init__(self):
        self.cases = []
        self.dropped = []    # (test, reason)
        self.calls = 0
        self.test = None
        self.per_test = {}   # test: number of cases
        self.busy = False    # inside a call that is already captured
        self.origin = {}     # id(config object): (object, text)

    def add(self, build, expect=None):
        self.calls += 1
        name = f'yamllint/{self.test}/{self.calls}'
        try:
            case = build(name)
        except Dropped as e:
            self.dropped.append((self.test, str(e)))
            return None
        case['expect'] = expect
        self.cases.append(case)
        self.per_test[self.test] += 1
        return case

    @contextlib.contextmanager
    def inside(self):
        old, self.busy = self.busy, True
        try:
            yield
        finally:
            self.busy = old


CAP = Capture()


def source_bytes(source):
    """What to put in a file so that the tool reads the same text."""
    if isinstance(source, io.IOBase):
        position = source.tell()
        source, _ = source.read(), source.seek(position)
    if isinstance(source, bytes):
        return source
    if not isinstance(source, str):
        raise Dropped(f'input is {type(source).__name__}, a Python API check')
    try:
        data = source.encode('utf-8')
    except UnicodeEncodeError:
        raise Dropped('input text cannot be encoded') from None
    if yamllint.decoder.auto_decode(data) != source:
        raise Dropped('input text reads back differently from a file')
    return data


def current_locale(config):
    """Tests set the locale with a Python call. A user does it in config."""
    now = locale.setlocale(locale.LC_COLLATE)
    if now == 'C':
        return config
    return f'locale: {now}\n{config}'


def lint_case(name, source, config):
    if new_lines.linesep != os.linesep:
        raise Dropped('the test pretends to be on another system')
    case = cases.lint(name, source_bytes(source), current_locale(config))
    return relocate(case, [])


def temp_roots(texts):
    """Top-level entries of the temp folder that the texts mention."""
    found = []
    for text in texts:
        for prefix in {TMP, tempfile.gettempdir()}:
            for m in re.finditer(re.escape(prefix) + r'/([\w.-]+)', text):
                if m[1] not in found and os.path.lexists(m[0]):
                    found.append(m[1])
    return found


def relocate(case, extra):
    """Copy temp files the case mentions into it, and rewrite the paths."""
    texts = [case['config'] or '', *case['args'], *case['env'].values()]
    roots, todo = [], temp_roots([*extra, *texts])
    files = dict(case['files'])
    while todo:
        root = todo.pop(0)
        if root in roots:
            continue
        roots.append(root)
        label = f'r{len(roots)}'
        top = os.path.join(TMP, root)
        new = snapshot(top, label)
        files.update(new)
        todo += temp_roots([c['t'] for c in new.values() if 't' in c])

    def sub(text):
        for i, root in enumerate(roots):
            for prefix in (TMP, tempfile.gettempdir()):
                text = text.replace(f'{prefix}/{root}',
                                    f'{cases.CASE_DIR}/r{i + 1}')
        return text

    case['files'] = {
        p: {k: sub(v) if k in ('t', 'link') else v for k, v in c.items()}
        for p, c in files.items()}
    case['config'] = case['config'] and sub(case['config'])
    case['args'] = [sub(a) for a in case['args']]
    case['env'] = {k: sub(v) for k, v in case['env'].items()}
    case['_sub'] = sub
    return case


def snapshot(top, label):
    if not os.path.isdir(top):
        with open(top, 'rb') as f:
            return {label: cases.pack(f.read())}
    files = {label: {'dir': 1}}
    for folder, dirs, names in os.walk(top):
        for name in dirs + names:
            path = os.path.join(folder, name)
            key = os.path.join(label, os.path.relpath(path, top))
            if os.path.islink(path):
                if name != 'tests':    # our own link, see run_tests
                    files[key] = {'link': os.readlink(path)}
            elif name in dirs:
                files[key] = {'dir': 1}
            else:
                with open(path, 'rb') as f:
                    files[key] = cases.pack(f.read())
    return files


ENV_NAMES = ('HOME', 'XDG_CONFIG_HOME', 'YAMLLINT_CONFIG_FILE',
             'YAMLLINT_FILE_ENCODING', 'GITHUB_ACTIONS', 'GITHUB_WORKFLOW')


def cli_case(name, argv, start_env):
    argv = list(argv)
    env = {k: os.environ[k] for k in ENV_NAMES
           if k in os.environ and os.environ[k] != start_env.get(k)}
    stdin = None
    if '-' in argv and sys.stdin is not sys.__stdin__:
        raw = sys.stdin.buffer
        stdin = cases.pack(raw.read())
        raw.seek(0)
    cwd = os.getcwd()
    case = cases.make(name, args=argv, env=env, stdin=stdin,
                      tty=sys.stdout.isatty())
    relocate(case, [cwd])
    case['cwd'] = case['_sub'](cwd).replace(cases.CASE_DIR + '/', '')
    if case['cwd'].startswith('/'):
        raise Dropped('runs outside the temp folder')
    return case


def install_hooks(start_env):
    from tests.common import RuleTestCase    # yamllint's, not ours

    real_check = RuleTestCase.check
    real_run, real_cli = linter.run, cli.run
    real_init = yl_config.YamlLintConfig.__init__
    real_validate = yl_config.validate_rule_conf
    real_output = subprocess.check_output

    def check(self, source, conf, **problems):
        config = yaml.safe_dump({
            'extends': 'default',
            'rules': {} if conf is None else yaml.safe_load(conf)})
        expect = sorted([p[0], p[1], p[2] if len(p) > 2 else self.rule_id]
                        for p in problems.values())
        CAP.add(lambda name: lint_case(name, source, config),
                {'problems': expect})
        with CAP.inside():
            return real_check(self, source, conf, **problems)

    @functools.wraps(real_run)
    def run(source, conf, filepath=None):
        if not CAP.busy:
            def build(name):
                if id(conf) not in CAP.origin:
                    raise Dropped('config object with no known text')
                return lint_case(name, source, CAP.origin[id(conf)][1])
            CAP.add(build)
        return real_run(source, conf, filepath)

    @functools.wraps(real_init)
    def init(self, content=None, file=None):
        if CAP.busy:
            return real_init(self, content, file)

        def build(name):
            if isinstance(content, str):
                text = content
            elif file is not None:
                with open(file, 'rb') as f:
                    text = f.read().decode()
            else:
                raise Dropped('config is not text')
            CAP.origin[id(self)] = (self, text)
            case = cases.lint(name, PROBE, text)
            return relocate(case, [os.getcwd()] if 'from-file' in text
                            else [])
        case = CAP.add(build)
        if case and 'r1' in case['files'] and 'from-file' in case['config']:
            # Names in ignore-from-file are relative to the current folder.
            case['cwd'] = 'r1'
            case['args'][-1] = '../in.yaml'
        try:
            with CAP.inside():
                real_init(self, content, file)
        except yl_config.YamlLintConfigError:
            if case:
                case['expect'] = {'exit': 255, 'stdout': ''}
            raise

    @functools.wraps(real_validate)
    def validate(rule, conf):
        if not CAP.busy:
            def build(name):
                if rule not in yamllint.rules._RULES.values():
                    raise Dropped('uses a rule that exists only in the test')
                text = yaml.safe_dump({'rules': {rule.ID: conf}})
                return cases.lint(name, PROBE, text)
            CAP.add(build)
        return real_validate(rule, conf)

    @functools.wraps(real_cli)
    def run_cli(argv=None):
        case = CAP.add(lambda name: cli_case(name, argv, start_env))
        captured = isinstance(sys.stdout, io.StringIO)
        before = len(sys.stdout.getvalue()) if captured else 0
        try:
            with CAP.inside():
                real_cli(argv)
        except SystemExit as e:
            if case and captured:
                text = sys.stdout.getvalue()[before:]
                case['expect'] = {'exit': (e.code or 0) & 255,
                                  'stdout': case['_sub'](text)}
            raise

    @functools.wraps(real_output)
    def check_output(command, **kwargs):
        if command[1:3] == ['-m', 'yamllint']:
            CAP.add(lambda name: cli_case(name, command[3:], start_env))
        return real_output(command, **kwargs)

    RuleTestCase.check = check
    linter.run = run
    cli.run = run_cli
    yl_config.YamlLintConfig.__init__ = init
    yl_config.validate_rule_conf = validate
    subprocess.check_output = check_output


class Result(unittest.TextTestResult):
    def startTest(self, test):
        super().startTest(test)
        CAP.test = test.id().removeprefix('tests.').removeprefix('rules.')
        CAP.per_test[CAP.test] = 0


def run_tests():
    """Run yamllint's tests with hooks. Returns the unittest result."""
    source = os.path.join(CORPUS, 'yamllint-src')
    sys.path.append(source)    # after the installed yamllint
    # Settings of whoever runs this would change what the tests expect.
    # GitHub sets GITHUB_ACTIONS, which selects another output format.
    for name in ENV_NAMES:
        if name != 'HOME':
            os.environ.pop(name, None)
    start = os.getcwd()
    streams = sys.stdin, sys.stdout, sys.stderr    # some tests lose them
    # Outside the repository, because yamllint looks for config in parent
    # folders. The spec examples are read through a relative path.
    work = tempfile.mkdtemp(prefix='yamlhound-extract-')
    os.symlink(os.path.join(source, 'tests'), os.path.join(work, 'tests'))
    os.chdir(work)
    try:
        loader = unittest.TestLoader()
        tests = loader.discover(os.path.join(source, 'tests'),
                                top_level_dir=source)
        install_hooks(dict(os.environ))
        return unittest.TextTestRunner(
            stream=io.StringIO(), resultclass=Result,
            warnings='ignore').run(tests)
    finally:
        sys.stdin, sys.stdout, sys.stderr = streams
        os.chdir(start)
        shutil.rmtree(work)
        locale.setlocale(locale.LC_ALL, 'C')


def verify(captured):
    """Run each case on the original and compare with what its test says."""
    program = run.Program('original')
    outputs = run.run_all(captured, [program], jobs=os.cpu_count())
    wrong, checked = [], 0
    for case in captured:
        expect = case['expect']
        if expect is None:
            continue
        checked += 1
        out = outputs[case['name']][0]
        if 'problems' in expect:
            found = re.findall(rb'^in\.yaml:(\d+):(\d+): \[\w+\] '
                               rb'(?:.*\(([\w-]+)\))?', out['stdout'], re.M)
            got = [[int(a), int(b), c.decode()] for a, b, c in found]
            want = [[a, b, c or 'syntax'] for a, b, c in expect['problems']]
            good = sorted(got) == sorted(want) and not out['error']
        else:
            # Tests that list folders sort the output before comparing.
            good = (out['exit'] == expect['exit'] and
                    sorted(out['stdout'].split(b'\n')) ==
                    sorted(expect['stdout'].encode().split(b'\n')))
        if not good:
            wrong.append((case['name'], expect, out))
    return checked, wrong


def yamllint_cases():
    """Returns (cases, problems)."""
    result = run_tests()
    print(f'yamllint: ran {result.testsRun} tests, '
          f'{len(result.failures) + len(result.errors)} failed, '
          f'{len(result.skipped)} skipped')
    for test, trace in result.failures + result.errors:
        print(f'  FAILED {test.id()}: {trace.splitlines()[-1]}')
    captured = CAP.cases
    for case in captured:
        case.pop('_sub', None)
    print(f'  {CAP.calls} checks call yamllint, {len(captured)} captured, '
          f'{len(CAP.dropped)} not:')
    reasons = {}
    for _test, reason in CAP.dropped:
        reasons[reason] = reasons.get(reason, 0) + 1
    for reason, count in sorted(reasons.items()):
        print(f'    {count:4} {reason}')
    empty = [t for t, n in CAP.per_test.items() if n == 0]
    print(f'  {len(empty)} tests gave no case at all:')
    for test in empty:
        print(f'         {test}')
    checked, wrong = verify(captured)
    print(f'  {checked} have an expected result, and the original gives a '
          f'different one for {len(wrong)}')
    for name, expect, out in wrong[:10]:
        print(f'    {name}\n      expected {expect}\n      got {out}')
    problems = []
    if not result.wasSuccessful() or result.testsRun != TESTS:
        problems.append(f"yamllint's own tests: expected {TESTS} to run and "
                        'none to fail')
    if reasons != DROPPED:
        problems.append(f'dropped {reasons}, expected {DROPPED}')
    if wrong:
        problems.append(f'{len(wrong)} cases do not do what their test says')
    return captured, problems


def unique(items):
    seen, kept = set(), []
    for case in items:
        key = cases.digest(case)
        if key not in seen:
            seen.add(key)
            kept.append(case)
    return kept


def decode_markers(text):
    """See "Special Characters" in the test suite's ReadMe.md."""
    text = text.replace('␣', ' ')
    text = re.sub('—*»', '\t', text)
    text = text.replace('←', '\r').replace('⇔', '\ufeff').replace('↵', '')
    return re.sub('∎\n\\Z', '', text)


def suite_documents():
    """Yields (id, document text, whether it is invalid YAML)."""
    folder = os.path.join(CORPUS, 'yaml-test-suite', 'src')
    for file in sorted(os.listdir(folder)):
        with open(os.path.join(folder, file), encoding='utf-8') as f:
            tests = yaml.safe_load(f)
        text = None
        for i, test in enumerate(tests):
            text = test.get('yaml') or text    # later tests can inherit it
            name = file.removesuffix('.yaml')
            if len(tests) > 1:
                name += f'-{i:02}'
            yield name, decode_markers(text), 'fail' in test


def suite_cases():
    for name, text, invalid in suite_documents():
        for label, config in (('default', 'extends: default\n'),
                              ('strict', STRICT)):
            yield cases.lint(f'suite/{name}:{label}', text, config,
                             expect={'invalid': invalid})


def corpus_cases():
    for corpus in ('kube-prometheus', 'community.general'):
        root = os.path.join(CORPUS, corpus)
        for folder, dirs, names in os.walk(root):
            dirs[:] = sorted(d for d in dirs if d != '.git')
            for name in sorted(names):
                path = os.path.join(folder, name)
                if (not name.endswith(('.yaml', '.yml', '.yamllint')) or
                        os.path.islink(path)):
                    continue
                with open(path, 'rb') as f:
                    data = f.read()
                short = f'{corpus}/{os.path.relpath(path, root)}'
                for label, config in (('default', 'extends: default\n'),
                                      ('strict', STRICT)):
                    yield cases.lint(f'corpus/{short}:{label}', data, config)
        tree = functools.partial(cases.make, root=f'corpus/{corpus}')
        yield tree(f'tree/{corpus}:own-config', args=[*FLAGS, '.'])
        yield tree(f'tree/{corpus}:standard', args=['-s', '.'],
                   config='extends: relaxed\n')
        yield tree(f'tree/{corpus}:list', args=['--list-files', '.'],
                   config='{ignore: [tests/, "!tests/*.yml"]}\n')


def main():
    good = True
    for name, build in (('yamllint', yamllint_cases),
                        ('suite', lambda: (suite_cases(), [])),
                        ('corpus', lambda: (corpus_cases(), []))):
        found, problems = build()
        found = list(found)
        kept = unique(found)
        print(f'{name}: {len(kept)} cases'
              f' ({len(found) - len(kept)} duplicates dropped)')
        if len(kept) < run.MINIMUM[name]:
            problems.append(f'expected at least {run.MINIMUM[name]} cases')
        if problems:
            good = False
            for problem in problems:
                print(f'  PROBLEM, so {name} is not saved: {problem}')
        else:
            cases.save(os.path.join(cases.CASES, name + '.jsonl'), kept)
    return 0 if good else 1


if __name__ == '__main__':
    sys.exit(main())
