"""The benchmarks of docs/specs/benchmarks.md. Writes raw times and a summary.

  bench/build.sh OUT                     builds everything that is timed
  .cache/ref/bin/python bench/measure.py OUT [--quick]

Writes OUT/results.json and OUT/summary.md. Close other programs first. All tools
take turns, in an order that changes with every round.
"""
import argparse
import hashlib
import json
import math
import os
import pathlib
import platform
import random
import statistics
import subprocess
import sys
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
CORPORA = {'community.general': 20, 'kube-prometheus': 50}  # repeats per run
CONFIGS = ('default', 'quiet')
PORTS = ('rust', 'blood')
EXTRA = ('rust-unchecked', 'rust-memchr')
ENV = {'PATH': '/usr/bin:/bin', 'HOME': '/var/empty', 'LC_ALL': 'C.UTF-8',
       'PYTHONHASHSEED': '0'}
MB = 1 if sys.platform == 'darwin' else 1024  # ru_maxrss: bytes or KiB


def run_once(command):
    """Wall and CPU time in ms, and peak memory in MB."""
    start = time.perf_counter()
    child = subprocess.Popen(command, stdin=subprocess.DEVNULL, env=ENV,
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    _, status, used = os.wait4(child.pid, 0)
    wall = time.perf_counter() - start
    child.returncode = os.waitstatus_to_exitcode(status)
    if child.returncode not in (0, 1):
        sys.exit(f'exit code {child.returncode}: {command}')
    return {'wall': wall * 1000, 'cpu': (used.ru_utime + used.ru_stime) * 1000,
            'memory': used.ru_maxrss * MB / 1e6}


def turns(commands, rounds):
    """Runs all commands in every round, after one round that doesn't count."""
    names = list(commands)
    found = {name: [] for name in names}
    rng = random.Random(1)
    for i in range(rounds + 1):
        rng.shuffle(names)
        for name in names:
            result = run_once(commands[name])
            if i:
                found[name].append(result)
    return found


def in_process(commands, rounds, passes):
    """Runs of the in-process benchmarks. One value for each run: its median pass."""
    names = list(commands)
    found = {name: [] for name in names}
    rng = random.Random(1)
    for _ in range(rounds):
        rng.shuffle(names)
        for name in names:
            head, *rest = commands[name]
            text = subprocess.run([head, str(passes), *rest], env=ENV, text=True,
                                  capture_output=True, check=True).stdout
            rows = [line.split() for line in text.splitlines()[2:]]
            columns = [statistics.median(float(row[i]) for row in rows) for i in range(6)]
            found[name].append(dict(zip(
                ('output', 'wall', 'cpu', 'instructions', 'allocations', 'bytes'),
                columns)))
    lengths = {run['output'] for runs in found.values() for run in runs}
    if len(lengths) != 1:
        sys.exit(f'the outputs differ in length: {lengths}')
    return found


def middle(runs, key='wall'):
    return statistics.median(run[key] for run in runs)


def ratio(top, bottom, key='wall', samples=5000):
    """Ratio of the medians, with a 95% interval from resampling."""
    a, b = [r[key] for r in top], [r[key] for r in bottom]
    rng = random.Random(1)
    many = sorted(statistics.median(rng.choices(a, k=len(a)))
                  / statistics.median(rng.choices(b, k=len(b))) for _ in range(samples))
    return (statistics.median(a) / statistics.median(b),
            many[int(samples * .025)], many[int(samples * .975)])


def linter(program, config, mode, jobs, targets):
    options = [] if program.name == 'yamllint' else [f'--{mode}', '-j', str(jobs)]
    return [str(program), *options, '-c', str(ROOT / f'bench/{config}.yaml'),
            '-f', 'parsable', *map(str, targets)]


def about(programs):
    def output(*command):
        try:
            return subprocess.run(command, capture_output=True, text=True).stdout.strip()
        except OSError:
            return ''
    files = {name: {'sha256': hashlib.sha256(path.read_bytes()).hexdigest(),
                    'bytes': path.stat().st_size}
             for name, path in programs.items()}
    return {'system': platform.platform(), 'cpu': output('sysctl', '-n', 'machdep.cpu.brand_string'),
            'commit': output('git', '-C', str(ROOT), 'rev-parse', 'HEAD'),
            'changes': output('git', '-C', str(ROOT), 'status', '--porcelain', 'impl'),
            'load_before': os.getloadavg(), 'programs': files}


def measure(out, quick):
    programs = {name: out / name for name in (*PORTS, *EXTRA)}
    original = ROOT / '.cache/ref/bin/yamllint'
    corpora = {name: ROOT / '.cache/corpus' / name for name in CORPORA}
    rounds = 5 if quick else 40
    results = {'about': about(programs), 'runs': {}}
    runs = results['runs']

    def step(name, found):
        runs[name] = found
        print(name, {k: round(middle(v), 2) for k, v in found.items()}, flush=True)

    for corpus, path in corpora.items():
        commands = {'original': linter(original, 'default', 'compat', 1, [path])}
        commands |= {p: linter(programs[p], 'default', 'compat', 1, [path]) for p in PORTS}
        step(f'original/{corpus}', turns(commands, 2 if quick else 5))
    for mode in ('no-compat', 'compat'):
        for config in CONFIGS:
            for corpus, path in corpora.items():
                repeats = 2 if quick else CORPORA[corpus]
                commands = {p: linter(programs[p], config, mode, 1, [path] * repeats)
                            for p in programs}
                found = turns(commands, rounds)
                for values in found.values():
                    for value in values:
                        value['wall'] /= repeats
                        value['cpu'] /= repeats
                step(f'program/{mode}/{config}/{corpus}', found)
    for jobs in (2, 6, 18):
        for corpus, path in corpora.items():
            commands = {p: linter(programs[p], 'default', 'no-compat', jobs, [path])
                        for p in PORTS}
            step(f'threads/{jobs}/{corpus}', turns(commands, rounds))
    tiny = out / 'tiny.yaml'
    tiny.write_text('---\na: 1\n')
    commands = {p: linter(programs[p], 'default', 'no-compat', 1, [tiny]) for p in PORTS}
    step('tiny', turns(commands, 20 if quick else 300))
    for mode in ('no-compat', 'compat'):
        for config in CONFIGS:
            for corpus, path in corpora.items():
                commands = {p: linter(out / f'{p}-inprocess', config, mode, 1, [path])
                            for p in PORTS}
                step(f'inprocess/{mode}/{config}/{corpus}',
                     in_process(commands, 3 if quick else 15, 5 if quick else 20))
    results['about']['load_after'] = os.getloadavg()
    return results


def headline(runs):
    """Blood's time divided by Rust's: the geometric mean of four workloads."""
    found = [ratio(run['blood'], run['rust'])[0] for name, run in runs.items()
             if name.startswith('program/no-compat/')]
    return math.exp(statistics.mean(map(math.log, found)))


def summary(results):
    about, runs = results['about'], results['runs']
    lines = ['# Summary', '', f"Commit {about['commit']}, {about['cpu']}, {about['system']}. "
             f"Load {about['load_before'][0]:.1f} before, {about['load_after'][0]:.1f} after.", '',
             f'**Headline: Blood takes {headline(runs):.3f} times as long as Rust.** Under 1, '
             'Blood is faster. From 0.97 to 1.03 is a tie.', '',
             'Medians. The interval is for the ratio of wall times, 95%.', '',
             '| Workload | Tool | Wall ms | CPU ms | Memory MB | Against Rust |',
             '|---|---|---|---|---|---|']
    for name, run in runs.items():
        for tool, values in run.items():
            memory = f"{middle(values, 'memory'):.1f}" if 'memory' in values[0] else ''
            versus = '' if tool == 'rust' else '{:.3f} ({:.3f} to {:.3f})'.format(
                *ratio(values, run['rust']))
            lines.append(f"| {name} | {tool} | {middle(values):.2f} | "
                         f"{middle(values, 'cpu'):.2f} | {memory} | {versus} |")
    lines += ['', '| In-process | Tool | Instructions, M | Allocations |', '|---|---|---|---|']
    for name, run in runs.items():
        if name.startswith('inprocess/'):
            for tool, values in run.items():
                lines.append(f"| {name} | {tool} | {middle(values, 'instructions') / 1e6:.0f} | "
                             f"{middle(values, 'allocations'):,.0f} |")
    lines += ['', '| Program | Bytes | SHA-256 |', '|---|---|---|']
    lines += [f"| {name} | {file['bytes']:,} | `{file['sha256'][:16]}` |"
              for name, file in about['programs'].items()]
    return '\n'.join(lines) + '\n'


def main():
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('out', type=pathlib.Path)
    ap.add_argument('--quick', action='store_true', help='few runs, only to try the script')
    args = ap.parse_args()
    out = args.out.resolve()
    results = measure(out, args.quick)
    (out / 'results.json').write_text(json.dumps(results, indent=1))
    text = summary(results)
    (out / 'summary.md').write_text(text)
    print(text)


if __name__ == '__main__':
    main()
