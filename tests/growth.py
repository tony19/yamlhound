"""Checks that the time of a port grows no faster than its input.

  .cache/ref/bin/python tests/growth.py PORT [NAME...]

check.py does this too. Each input repeats something that once took quadratic
time, or could. It is made in a small and a FACTOR times bigger version. The
time grows by about FACTOR if all is well, and by FACTOR squared if the work is
quadratic, so the limit is in the middle. It is CPU time, and the best of up to
TRIES runs, because a busy machine makes single runs slower.
"""

import os
import signal
import subprocess
import sys
import tempfile

import cases

SMALL = 250_000    # bytes
FACTOR = 4
LIMIT = 8          # times the time of the small version
RUNS, TRIES = 2, 4
TIMEOUT = 10
# Under this, it's the start of the program that is measured.
SHORTEST = 0.05

CONFIG = '''\
rules:
  anchors: {forbid-duplicated-anchors: true, forbid-unused-anchors: true}
  braces: enable
  brackets: enable
  colons: enable
  commas: enable
  comments: enable
  comments-indentation: enable
  document-end: enable
  document-start: enable
  empty-lines: enable
  empty-values: enable
  float-values: {require-numeral-before-decimal: true}
  hyphens: enable
  indentation: {check-multi-line-strings: true}
  key-duplicates: enable
  key-ordering: {ignored-keys: ["x+y$"]}
  line-length: {allow-non-breakable-inline-mappings: true}
  new-lines: enable
  octal-values: enable
  quoted-strings: {required: only-when-needed, extra-allowed: ["x+y$"]}
  trailing-spaces: enable
  truthy: enable
'''


def around(before, unit, after=''):
    """The unit as often as it fits. %d in it is the number of the copy."""
    def make(size):
        count = size // len(unit.encode())
        middle = (''.join(unit % i for i in range(count)) if '%d' in unit
                  else unit * count)
        return before + middle + after
    return make


def both(first, second):
    return lambda size: first(size // 2) + second(size // 2)


INPUTS = {
    'keys': around('', 'k%d: 1\n'),
    'keys-falling': around('z: 1\n', 'k%d: 1\n'),
    'same-key': around('', 'a: 1\n'),
    'sequence': around('a:\n', '- b\n'),
    'documents': around('', '---\na: 1\n'),
    'versions': around('', '%%YAML 1.2\n---\na%d: yes\n...\n'),
    'tag-directives': both(around('', '%%TAG !e%d! x\n', '--- a\n'),
                           around('', '---\na\n')),
    'anchors': around('', '- &a%d x\n- *a1\n'),
    'anchors-documents': both(around('', '- &a%d x\n'),
                              around('', '---\n- &a x\n')),
    'flow-line': around('[', 'a, ', ']\n'),
    'flow-lines': around('[', 'a,\n ', ']\n'),
    'flow-keys': around('{', 'k%d: v, ', '}\n'),
    'flow-no-colon': around('{', 'a b\n ', ': c}\n'),
    'flow-low': around('k:\n  {', 'a b\nc: d, ', '}\n'),
    'flow-then-comments': both(around('[', 'a, ', 'a]\n'), around('', '# c\n')),
    'stray': around('a\n', ']'),
    'stray-then-sequence': around('- a\n]\n', '- a\n'),
    'comments': around('', '# x\n'),
    'comments-after-spaces': both(around('a:', ' ', 'b\n'), around('', ' # x\n')),
    'comments-cr': around('', 'a: b\r# c\r'),
    'hashes': around('', '#', '\n'),
    'disable': around('', '# yamllint disable rule:colons\r'),
    'disable-rules': around('# yamllint disable', ' rule:braces', '\n'),
    'blank': around('a: b\n', '\n', 'c: d\n'),
    'blank-crlf': around('a: b\n', '\r\n\n', 'c: d\n'),
    'blank-cr': around('a: b\n', '\r', '\n'),
    'spaces': around('a', ' ', '\n'),
    'tabs': around('a:', ' \t', 'b\n'),
    'tab-lines': around('a: b\n', '\t\n'),
    'bom-lines': around('a\n', '\ufeff\n', 'x'),
    'bom-in-word': around('', 'a\ufeff'),
    'words': around('a: ', 'x ', '\n'),
    'plain-lines': around('a: b\n', '  b\n'),
    'quoted-lines': around('a: "b\n', '  b\n', '"\n'),
    'quoted-escapes': around('a: "', '\\\\\\n', '"\n'),
    'quoted-many': around('', '- "a b"\n'),
    'block-lines': around('a: |\n', '  x\n'),
    'block-blank': around('a: |\n', '  \n', ' x\n'),
    'block-many': around('', '- |\n  a\n'),
    'not-ascii': around('é: "', 'é ', '"\n'),
    'fallback': around('', '- a\n', 'a: 1\u0085b: 2\n'),
    'colons': around('a', ':', '\n'),
    'digits': around('- ', '1', '\n'),
    'tag': around('!', '%41', ' a\n'),
}


def cpu_time(command, cwd):
    """Returns (seconds, problem or None)."""
    process = subprocess.Popen(command, cwd=cwd, stdin=subprocess.DEVNULL,
                               stdout=subprocess.DEVNULL,
                               stderr=subprocess.DEVNULL)
    timer = signal.signal(signal.SIGALRM, lambda *_: process.kill())
    signal.setitimer(signal.ITIMER_REAL, TIMEOUT)
    _, status, usage = os.wait4(process.pid, 0)
    signal.setitimer(signal.ITIMER_REAL, 0)
    signal.signal(signal.SIGALRM, timer)
    process.returncode = code = os.waitstatus_to_exitcode(status)
    problem = None if code in (0, 1) else (
        f'more than {TIMEOUT} s' if code == -signal.SIGKILL else
        f'exit code {code}')
    return usage.ru_utime + usage.ru_stime, problem


def check_input(port, name, flag, folder):
    """Returns (small seconds, big seconds, problem or None)."""
    commands = []
    for size in (SMALL, SMALL * FACTOR):
        path = os.path.join(folder, str(size))
        with open(path, 'w', encoding='utf-8', newline='') as f:
            f.write(INPUTS[name](size))
        commands.append([port, flag, '-c', 'config', '-f', 'parsable',
                         str(size)])
    best = [TIMEOUT, TIMEOUT]
    for count in range(1, TRIES + 1):
        for i, command in enumerate(commands):
            seconds, problem = cpu_time(command, folder)
            if problem:
                return *best, problem
            best[i] = min(best[i], seconds)
        if best[1] < SHORTEST or (
                count >= RUNS and best[1] < LIMIT * best[0]):
            return *best, None
    return *best, f'takes {best[1] / best[0]:.1f} times as long'


def check(port, names=(), verbose=False):
    """Prints what grows too fast. Returns whether all is well."""
    failed = []
    with tempfile.TemporaryDirectory(prefix='yamlhound-') as folder:
        with open(os.path.join(folder, 'config'), 'w', encoding='utf-8') as f:
            f.write(CONFIG)
        for name in names or INPUTS:
            for flag in '--compat', '--no-compat':
                small, big, problem = check_input(
                    os.path.abspath(port), name, flag, folder)
                text = (f'{name} {flag}: {small:.3f} s, and {big:.3f} s for '
                        f'{FACTOR} times the input')
                if problem:
                    failed.append(f'{text}: {problem}')
                elif verbose:
                    print(f'       {text}')
    print(f'  {"FAIL" if failed else "ok  "} port, time grows with the input: '
          f'{2 * len(names or INPUTS)} checks, {len(failed)} failed')
    for text in failed:
        print(f'       {text}')
    return not failed


if __name__ == '__main__':
    sys.exit(0 if check(sys.argv[1], sys.argv[2:], verbose=True) else 1)
