"""Compare two yamlhound builds on the same machine.

Runs the builds in turn on generated YAML and compares CPU time. Exits 1 if the
new build is slower by more than the threshold. Skips, and says so, if the base
build doesn't exist or can't lint yet.
"""
import argparse
import os
import pathlib
import random
import statistics
import subprocess
import sys
import tempfile

LINTED = (0, 1)  # clean, or problems found


def write_corpus(root, files=200, items=120, seed=1):
    rng = random.Random(seed)
    for n in range(files):
        lines = ['---', 'items:']
        for i in range(items):
            lines += [f'  - name: item-{i}  # note {rng.randrange(999)}',
                      f'    ports: [{rng.randrange(9999)}, {rng.randrange(9999)}]',
                      f'    labels: {{app: "a{i}", tier: \'t{rng.randrange(9)}\'}}',
                      '    script: |', '      echo one', '      echo two']
        (root / f'f{n:04}.yaml').write_text('\n'.join(lines) + '\n')


def cpu_time(binary, target):
    before = os.times()
    done = subprocess.run([binary, '-f', 'parsable', '-d', 'default', target],
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    after = os.times()
    used = (after.children_user - before.children_user
            + after.children_system - before.children_system)
    return used, done.returncode


def verdict(base, head, threshold):
    """Return (percent change in the median, whether it is a regression)."""
    change = (statistics.median(head) / statistics.median(base) - 1) * 100
    return change, change > threshold


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--base', required=True)
    ap.add_argument('--head', required=True)
    ap.add_argument('--rounds', type=int, default=20)
    ap.add_argument('--threshold', type=float, default=10.0, help='percent')
    ap.add_argument('--summary', help='file to append the result to')
    args = ap.parse_args()

    with tempfile.TemporaryDirectory() as tmp:
        write_corpus(pathlib.Path(tmp))
        builds = {'base': os.path.abspath(args.base), 'head': os.path.abspath(args.head)}
        # A base build that doesn't exist can't lint either.
        codes = {name: cpu_time(path, tmp)[1] if name == 'head' or os.path.exists(path) else None
                 for name, path in builds.items()}
        if codes['base'] in LINTED and codes['head'] not in LINTED:
            text, failed = f"Failed: the new build exits {codes['head']}.", True
        elif codes['base'] not in LINTED:
            text, failed = 'Skipped: the base build cannot lint yet.', False
        else:
            times = {'base': [], 'head': []}
            for i in range(args.rounds):
                for name in (('base', 'head') if i % 2 else ('head', 'base')):
                    times[name].append(cpu_time(builds[name], tmp)[0])
            change, failed = verdict(times['base'], times['head'], args.threshold)
            text = (f"{'Slower' if failed else 'OK'}: median CPU time changed {change:+.1f}% "
                    f"(limit +{args.threshold:.0f}%).")
    print(text)
    if args.summary:
        with open(args.summary, 'a') as out:
            out.write(f'### Performance\n\n{text}\n')
    return int(failed)


if __name__ == '__main__':
    sys.exit(main())
