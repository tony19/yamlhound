"""Compares two programs over the case sets. See README.md.

check.py does every comparison a port must pass. This does one, and can shrink
a failing case. Run it with .cache/ref/bin/python. Exit code: 0 all good, 1
differences or allowlist problems, 2 it could not run.
"""

import argparse
import collections
import dataclasses
import fnmatch
import os
import random
import re
import shlex
import shutil
import sys
import tempfile
import time

import cases
import execute
from execute import (    # noqa: F401  (others use these through run)
    PYTHON, Program, Unusable, Worker, has_traceback, run_all, sha)

FAILURES = os.path.join(cases.CACHE, 'failures')
ALLOWLIST = os.path.join(os.path.dirname(os.path.abspath(__file__)),
                         'allowlist.txt')
SETS = ('yamllint', 'suite', 'corpus', 'extra', 'fuzz')
# Fewer cases than this means that something went wrong when making them.
MINIMUM = {'yamllint': 1452, 'suite': 812, 'corpus': 2594, 'extra': 1620}
GOOD_EXITS = (0, 1, 2, 255)
MODES = {'compat': ['--compat'], 'fixed': ['--no-compat'], 'none': []}
JOBS = os.cpu_count()


# Comparing

@dataclasses.dataclass
class Comparison:
    """What must hold between two of the programs of a run."""
    title: str
    left: int           # indexes in the list of programs
    right: int
    scope: str          # the name that allowlist entries use
    rule: str           # original, exact or policy
    stderr: bool = False
    again: tuple = ()   # arguments of run.py for this comparison alone


def broken(program, out):
    """A hang or crash that is wrong whatever the other program does."""
    if out['error']:
        return out['error']         # hang, or unstable
    if out['exit'] < 0:
        return 'crash'
    # Only the original is allowed to stop with a traceback.
    if program.kind != 'original' and (has_traceback(out) or
                                       out['exit'] not in GOOD_EXITS):
        return 'crash'
    return None


NEVER_ALLOWED = ('hang', 'crash', 'unstable', 'policy')


def compare(programs, outputs, rule, stderr=False):
    """Returns None if fine, or (kind, description)."""
    for side, program, out in zip(('left', 'right'), programs, outputs,
                                  strict=True):
        if kind := broken(program, out):
            return kind, (f'{side} program: {kind}, exit code {out["exit"]}, '
                          f'stderr ends with {out["stderr"][-200:]!r}')
    left, right = outputs
    if rule == 'policy':
        new = syntax_errors(right['stdout']) - syntax_errors(left['stdout'])
        return new and ('policy', 'syntax errors only in fixed mode: ' +
                        ', '.join(map(repr, sorted(new)))) or None
    if rule == 'original' and has_traceback(left):
        if right['stdout'].startswith(left['stdout']):
            return None
        return 'output', ('after a traceback, stdout is not a prefix: ' +
                          difference(left['stdout'], right['stdout']))
    if left['stdout'] != right['stdout']:
        return 'output', difference(left['stdout'], right['stdout'])
    if left['exit'] != right['exit']:
        return 'exit', f'exit code {left["exit"]} | {right["exit"]}'
    if stderr and left['stderr'] != right['stderr']:
        return 'stderr', 'stderr, ' + difference(left['stderr'],
                                                 right['stderr'])
    return None


COLOR = re.compile(rb'\x1b\[\d*m')
# A message can have newlines, because it can quote a key.
FINDING = re.compile(rb'^(?:([^\n]*?):| +)\d+:\d+(?:: \[| +)(?:error|warning)'
                     rb'(?:\] | +)(syntax error: )?.*? \([a-z-]+\)$',
                     re.M | re.S)
GITHUB = re.compile(rb'^::error file=([^\n]*?),line=\d+,col=\d+::\d+:\d+ '
                    rb'syntax error: ', re.M)


def syntax_errors(stdout):
    """The files with a syntax error, in any output format."""
    text = COLOR.sub(b'', stdout.replace(b'\r\n', b'\n'))
    found, name, end = set(GITHUB.findall(text)), None, 0
    for match in FINDING.finditer(text):
        # What is between two findings is the name of the next file.
        name = text[end:match.start()].strip(b'\n') or name
        end = match.end()
        if match[2]:
            found.add(name if match[1] is None else match[1])
    return found


def difference(left, right):
    a, b = left.splitlines(True), right.splitlines(True)
    n = 0
    while n < min(len(a), len(b)) and a[n] == b[n]:
        n += 1

    def show(lines):
        return repr(lines[n].decode('utf-8', 'backslashreplace')
                    )[:300] if n < len(lines) else '(no more lines)'
    return (f'line {n + 1}\n      left:  {show(a)}\n      right: {show(b)}')


def output_hash(out, stderr):
    """Identifies the output that an allowlist entry accepts."""
    parts = [out['stdout'], out['exit'], out['stderr'] if stderr else None]
    return sha(repr(parts).encode())[:12]


class Judge:
    """Makes all comparisons for one case. Runs in the workers."""

    def __init__(self, programs, comparisons):
        self.programs = programs
        self.comparisons = comparisons

    def __call__(self, case, outputs):
        """Returns a list of (comparison index, kind, text, output hash)."""
        found = []
        for i, c in enumerate(self.comparisons):
            both = [outputs[c.left], outputs[c.right]]
            failure = compare([self.programs[c.left], self.programs[c.right]],
                              both, c.rule, c.stderr)
            if c.rule == 'original':
                failure = self.expected(case, failure)
                if has_traceback(both[0]):
                    found.append((i, 'traceback', '', ''))
            if failure:
                found.append((i, *failure, output_hash(both[1], c.stderr)))
        return found

    @staticmethod
    def expected(case, failure):
        """Some cases may differ from the original, by the spec."""
        if failure and failure[0] not in NEVER_ALLOWED and case.get('differs'):
            return 'by the spec', case['differs']
        return failure


# Allowlist

@dataclasses.dataclass
class Allowed:
    line: int
    case_hash: str
    output_hash: str
    reason: str


def read_allowlist(path):
    """Returns {(scope, case name): entry}."""
    entries = {}
    with open(path, encoding='utf-8') as f:
        for number, line in enumerate(f, 1):
            if not line.strip() or line.startswith('#'):
                continue
            parts = line.split(None, 4)
            if len(parts) < 5:
                raise Unusable(f'{path}:{number}: needs a comparison, a case, '
                               'two hashes and a reason')
            if tuple(parts[:2]) in entries:
                raise Unusable(f'{path}:{number}: {parts[1]} is here twice')
            entries[tuple(parts[:2])] = Allowed(number, *parts[2:4],
                                                parts[4].strip())
    return entries


def case_hash(case):
    return cases.digest(case)[:12]


# Choosing cases

def set_path(name):
    if os.path.sep in name:
        return name
    return os.path.join(cases.CASES, name + '.jsonl')


def load_sets(names, seed, count):
    selected = []
    for name in names:
        if name == 'fuzz':
            import fuzz
            found = fuzz.load_or_build(seed, count)
            least = max(1, count)
        elif name == 'extra':
            import extra
            found, least = extra.build(), MINIMUM['extra']
        else:
            path = set_path(name)
            if not os.path.exists(path):
                raise Unusable(f'{path} does not exist. Run tests/extract.py '
                               'first.')
            found, least = cases.load(path), MINIMUM.get(name, 1)
        if len(found) < least:
            raise Unusable(f'set {name} has {len(found)} cases, but should '
                           f'have at least {least}')
        selected += found
    doubled = [n for n, k in collections.Counter(
        c['name'] for c in selected).items() if k > 1]
    if doubled:
        raise Unusable(f'case names used twice: {doubled[:3]}')
    return selected


def add_case_options(parser):
    add = parser.add_argument
    add('--sets', default=','.join(SETS),
        help='case sets, or paths of case files (default: %(default)s)')
    add('--fuzz', default='1:20000', metavar='SEED:COUNT')
    add('--only', metavar='PATTERN', help='only cases with a matching name')
    add('--sample', type=int, metavar='N', help='only N random cases')
    add('--jobs', type=int, default=JOBS)
    add('--timeout', type=float, default=60)
    add('--show', type=int, default=5, help='failures to print')
    add('--allowlist', default=ALLOWLIST)


def choose(args):
    """Returns (selected cases, all cases of the sets)."""
    args.jobs = max(1, min(args.jobs, JOBS))
    seed, count = map(int, args.fuzz.split(':'))
    everything = load_sets(args.sets.split(','), seed, count)
    selected = everything
    if args.only:
        selected = [c for c in selected if c['name'] == args.only or
                    fnmatch.fnmatchcase(c['name'], args.only)]
    if args.sample:
        selected = random.Random(seed).sample(
            selected, min(args.sample, len(selected)))
    if os.geteuid() == 0:
        locked = [c for c in selected if cases.needs_permissions(c)]
        if locked:
            print(f'SKIPPED {len(locked)} cases about permissions, because '
                  'root can read everything')
            selected = [c for c in selected if c not in locked]
    if not selected:
        raise Unusable('no cases selected')
    return selected, everything


# Reporting

def shell_command(program, case, folder):
    argv, env, cwd, stdin = cases.materialize(case, folder)
    words = [f'{k}={v}' for k, v in env.items()]
    words += [*program.command(), *program.flags, *argv]
    return (f'cd {shlex.quote(os.path.normpath(cwd))} && env -i '
            f'{shlex.join(words)} < {shlex.quote(stdin)}')


def run_py(*arguments):
    return shlex.join([os.path.relpath(PYTHON), os.path.relpath(__file__),
                       *arguments])


class Report:
    """Collects what the judge found and prints it."""

    def __init__(self, programs, comparisons, selected, everything, args):
        self.programs = programs
        self.comparisons = comparisons
        self.cases = {c['name']: c for c in selected}
        self.known = {c['name'] for c in everything}
        self.args = args
        self.allowlist = read_allowlist(args.allowlist)
        self.folder = None

    def show(self, results):
        """Prints everything. Returns whether all is well."""
        counts = [collections.Counter() for _ in self.comparisons]
        failures, used, wrong = [], set(), []
        for name, found in results.items():
            for i, kind, text, accepted in found:
                scope = self.comparisons[i].scope
                entry = self.allowlist.get((scope, name))
                if kind in ('traceback', 'by the spec'):
                    counts[i][kind] += 1
                elif entry and kind not in NEVER_ALLOWED:
                    used.add((scope, name))
                    problem = self.check_entry(entry, name, accepted)
                    if problem:
                        wrong.append(f'line {entry.line}: {name}: {problem}')
                        failures.append((name, i, kind, text, accepted))
                    else:
                        counts[i]['allowed'] += 1
                else:
                    failures.append((name, i, kind, text, accepted))
        wrong += self.unused(used, results)
        for name, i, kind, _text, _accepted in failures:
            counts[i]['different'] += 1
            counts[i]['kind ' + kind] += 1

        groups = collections.Counter(n.split('/')[0] for n in results)
        print(f'{len(results)} cases: ' +
              ', '.join(f'{n} {k}' for k, n in sorted(groups.items())))
        for c, count in zip(self.comparisons, counts, strict=True):
            self.show_counts(c, count, len(results))
        failures.sort(key=lambda f: (cases.size(self.cases[f[0]]), f[1]))
        if failures:
            self.show_failures(failures)
        for text in wrong:
            print(f'ALLOWLIST {os.path.relpath(self.args.allowlist)} {text}')
        return not failures and not wrong

    @staticmethod
    def show_counts(comparison, count, total):
        same = total - count['different'] - count['allowed'] - count[
            'by the spec']
        text = [f'{same} same']
        if count['allowed']:
            text.append(f'{count["allowed"]} allowed')
        if count['by the spec']:
            text.append(f'{count["by the spec"]} differ as the spec says')
        text.append(f'{count["different"]} different')
        kinds = [f'{n} {k.removeprefix("kind ")}'
                 for k, n in count.items() if k.startswith('kind ')]
        if kinds:
            text[-1] += f' ({", ".join(kinds)})'
        if count['traceback']:
            text.append(f'{count["traceback"]} checked only up to the '
                        "original's traceback")
        mark = 'FAIL' if count['different'] else 'ok  '
        print(f'  {mark} {comparison.title}: {", ".join(text)}')

    def check_entry(self, entry, name, accepted):
        if entry.case_hash != case_hash(self.cases[name]):
            return 'the case has changed since the entry was added'
        if entry.output_hash != accepted:
            return 'the output is not the one that was accepted'
        return None

    def unused(self, used, ran):
        """Entries that do nothing. Needs all cases to find stale names."""
        scopes = {c.scope for c in self.comparisons}
        complete = self.args.sets == ','.join(SETS)
        for (scope, name), entry in self.allowlist.items():
            if scope not in scopes or (scope, name) in used:
                continue
            if name in ran:
                yield (f'line {entry.line}: unused, {name} does not differ '
                       'or may not be allowed')
            elif complete and name not in self.known:
                yield f'line {entry.line}: no case is named {name}'

    def show_failures(self, failures):
        execute.remove_old(os.path.join(FAILURES, '*'))
        os.makedirs(FAILURES, exist_ok=True)
        self.folder = tempfile.mkdtemp(
            prefix=time.strftime('%m%d-%H%M%S-'), dir=FAILURES)
        names = os.path.join(self.folder, 'all.txt')
        with open(names, 'w', encoding='utf-8') as f:
            for name, i, kind, _text, accepted in failures:
                # The first four words are what an allowlist entry needs.
                f.write(f'{self.comparisons[i].scope} {name} '
                        f'{case_hash(self.cases[name])} {accepted} {kind}\n')
        shown = {}
        for name, *rest in failures:
            if len(shown) < self.args.show or name in shown:
                shown.setdefault(name, []).append(rest)
        print(f'All failures are in {os.path.relpath(names)}. '
              f'The {len(shown)} smallest cases:')
        for number, (name, found) in enumerate(shown.items()):
            self.show_case(number, name, found)

    def show_case(self, number, name, found):
        case = self.cases[name]
        print(f'\n  {name}  ({cases.size(case)} bytes)')
        folder = os.path.join(self.folder, str(number))
        for i, kind, text, _accepted in found:
            c = self.comparisons[i]
            print(f'    {c.title}\n      {kind}: {text}')
        c = self.comparisons[found[0][0]]
        commands = []
        for program in (self.programs[c.left], self.programs[c.right]):
            cases.remove(folder, case if os.path.exists(folder) else None)
            commands.append(shell_command(program, case, folder))
        print('    ' + '\n    '.join(dict.fromkeys(commands)))
        options = [*c.again]
        if name.startswith('fuzz/'):
            options += ['--sets', 'fuzz', '--fuzz', self.args.fuzz]
        elif os.path.sep in self.args.sets:
            options += ['--sets', self.args.sets]
        print(f'    again:  {run_py(*options, "--only", name)}')
        print(f'    shrink: {run_py(*options, "--shrink", name)}')


# Shrinking

def ddmin(items, fails):
    """The usual delta debugging: drop chunks while the failure stays."""
    parts = 2
    while len(items) >= 2:
        step = max(1, len(items) // parts)
        for start in range(0, len(items), step):
            smaller = items[:start] + items[start + step:]
            if fails(smaller):
                items, parts = smaller, max(parts - 1, 2)
                break
        else:
            if step == 1:
                break
            parts = min(len(items), parts * 2)
    return [] if len(items) == 1 and fails([]) else items


def shrink(case, programs, comparison, timeout):
    """Smallest version of the case that fails in the same way.

    Returns (case, failure, number of tries).
    """
    if cases.main_input(case)[0] is None:
        raise Unusable('this case has no input file to shrink')
    folder = tempfile.mkdtemp(prefix='yamlhound-shrink-')
    worker = Worker(programs, os.path.realpath(folder), timeout)
    tries = 0

    def failure(candidate):
        nonlocal tries
        tries += 1
        return compare(programs, worker.run(candidate)[0], comparison.rule,
                       comparison.stderr)

    def same_kind(candidate):
        found = failure(candidate)
        return found is not None and found[0] == kind

    try:
        first = failure(case)
        if first is None:
            raise Unusable(f'{case["name"]} does not fail')
        kind = first[0]
        while True:
            before = cases.size(case)
            data = cases.get_input(case)
            data = b''.join(ddmin(
                data.splitlines(True), lambda part: same_kind(
                    cases.with_input(case, b''.join(part)))))
            data = bytes(ddmin(list(data), lambda part: same_kind(
                cases.with_input(case, bytes(part)))))
            case = cases.with_input(case, data)
            if case['config']:
                lines = ddmin(
                    case['config'].splitlines(True), lambda part: same_kind(
                        {**case, 'config': ''.join(part)}))
                case = {**case, 'config': ''.join(lines)}
            if cases.size(case) == before:
                break
        final = failure(case)
    finally:
        worker.close()
        shutil.rmtree(folder, ignore_errors=True)
    return {**case, 'name': 'shrunk/' + case['name']}, final, tries


def shrink_named(args, programs, comparison):
    everything = choose(args)[1]
    found = [c for c in everything if c['name'] == args.shrink]
    if not found:
        raise Unusable(f'no case named {args.shrink}')
    small, failure, tries = shrink(found[0], programs, comparison,
                                   args.timeout)
    os.makedirs(FAILURES, exist_ok=True)
    path = os.path.join(tempfile.mkdtemp(
        prefix=time.strftime('%m%d-%H%M%S-'), dir=FAILURES), 'shrunk.jsonl')
    cases.save(path, [small])
    print(f'Shrunk in {tries} tries, saved in {os.path.relpath(path)}')
    print(f'  input:  {cases.get_input(small)!r}')
    print(f'  config: {small["config"]!r}')
    print(f'  args:   {small["args"]}')
    print(f'  {failure[0]}: {failure[1]}')
    print(f'  again:  {run_py(*comparison.again)} --sets {path}')


# The command

def parse_args(argv):
    parser = argparse.ArgumentParser(
        description=__doc__.partition('\n')[0], epilog='Programs: '
        '"original", "reference", or the path of a binary.')
    add = parser.add_argument
    add('left')
    add('right')
    add('--mode', choices=MODES, default='compat',
        help='flag for every program except the original')
    add('--check', choices=('exact', 'original', 'policy'),
        help='default: "original" if only the left one is the original. '
        '"policy" runs the left one in compat and the right one in fixed '
        'mode, and looks for new syntax errors')
    add('--stderr', action='store_true', help='compare stderr too')
    add('--right-args', default='', help='more flags, such as "-j 4"')
    add('--single', action='store_true',
        help="one process per case for the right program, without the cache")
    add('--fresh', action='store_true',
        help="don't read cached results for the right program")
    add('--shrink', metavar='CASE')
    add_case_options(parser)
    return parser.parse_args(argv)


def pair(args):
    """The two programs and the comparison that the options ask for."""
    left_flags = right_flags = MODES[args.mode]
    scope = args.mode
    if args.check == 'policy':
        left_flags, right_flags, scope = ['--compat'], ['--no-compat'], 'policy'

    def program(spec, flags, extra=(), **options):
        flags = [] if spec == 'original' else flags
        return Program(spec, [*flags, *extra], **options)

    left = program(args.left, left_flags)
    right = program(args.right, right_flags, shlex.split(args.right_args),
                    single=args.single, fresh=args.fresh)
    if right.same_as(left):
        right.fresh = True    # or it would compare the cache with itself
    rule = args.check or ('original' if left.kind == 'original' !=
                          right.kind else 'exact')
    again = [args.left, args.right, '--mode', args.mode]
    if args.check:
        again += ['--check', args.check]
    if args.right_args:
        again.append(f'--right-args={args.right_args}')
    again += [f'--{name}' for name in ('stderr', 'single', 'fresh')
              if getattr(args, name)]
    title = f'{args.left} | {args.right}, {scope}, {rule}'
    return [left, right], Comparison(title, 0, 1, f'{left.kind}-{scope}',
                                     rule, args.stderr, tuple(again))


def main(argv=None):
    args = parse_args(sys.argv[1:] if argv is None else argv)
    started = time.monotonic()
    programs, comparison = pair(args)
    if args.shrink:
        shrink_named(args, programs, comparison)
        return 1
    selected, everything = choose(args)
    report = Report(programs, [comparison], selected, everything, args)
    results = run_all(selected, programs, args.jobs, args.timeout,
                      Judge(programs, [comparison]))
    good = report.show(results)
    print(f'{"passed" if good else "FAILED"} in '
          f'{time.monotonic() - started:.1f}s')
    return 0 if good else 1


def start(function):
    try:
        sys.exit(function())
    except Unusable as error:
        print(f'{os.path.basename(sys.argv[0])}: {error}', file=sys.stderr)
        sys.exit(2)


if __name__ == '__main__':
    start(main)
