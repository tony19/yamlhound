"""Runs every check that a port must pass, or compares two ports.

  .cache/ref/bin/python tests/check.py PORT
  .cache/ref/bin/python tests/check.py RUST BLOOD

See README.md. Exit code: 0 all good, 1 something differs, 2 it could not run.
"""

import argparse
import sys
import time

import growth
from run import (MODES, SETS, Comparison, Judge, Program, Report,
                 add_case_options, choose, run_all, start)


def port_checks(path):
    """Tiers T1, T2 and T4 of docs/specs/testing.md, and more."""
    programs = [Program('original'),
                *(Program('reference', MODES[m]) for m in MODES),
                *(Program(path, MODES[m]) for m in MODES)]
    comparisons = [Comparison(
        'original  | port, --compat (T1)', 0, 4, 'original-compat',
        'original', again=('original', path, '--mode', 'compat'))]
    for i, (mode, title) in enumerate((
            ('compat', 'reference | port, --compat'),
            ('fixed', 'reference | port, --no-compat (T2)'),
            ('none', 'reference | port, neither flag'))):
        comparisons.append(Comparison(
            title, 1 + i, 4 + i, f'reference-{mode}', 'exact', True,
            ('reference', path, '--mode', mode, '--stderr')))
    comparisons.append(Comparison(
        'port, --compat | port, --no-compat: policy 2 (T4)', 4, 5,
        'port-policy', 'policy', again=(path, path, '--check', 'policy')))
    return programs, comparisons


def pair_checks(left, right):
    """Tier T5."""
    programs = [Program(p, MODES[m]) for p in (left, right) for m in MODES]
    return programs, [Comparison(
        f'{left} | {right}, {MODES[mode][0] if MODES[mode] else "neither"} '
        '(T5)', i, 3 + i, f'port-{mode}', 'exact', True,
        (left, right, '--mode', mode, '--stderr'))
        for i, mode in enumerate(MODES)]


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.partition('\n')[0])
    parser.add_argument('port')
    parser.add_argument('other', nargs='?')
    parser.add_argument('--stop-early', action='store_true',
                        help='stop soon after the first failure')
    add_case_options(parser)
    args = parser.parse_args(sys.argv[1:] if argv is None else argv)
    started = time.monotonic()
    if args.other:
        programs, comparisons = pair_checks(args.port, args.other)
    else:
        programs, comparisons = port_checks(args.port)
    selected, everything = choose(args)
    report = Report(programs, comparisons, selected, everything, args)

    def stop(found):
        return args.stop_early and any(
            f[1] not in ('traceback', 'by the spec') for f in found)

    good = report.show(run_all(selected, programs, args.jobs, args.timeout,
                               Judge(programs, comparisons), stop))
    # Only for a complete check of one port.
    if (good or not args.stop_early) and not (
            args.other or args.only or args.sample or programs[-1].python or
            args.sets != ','.join(SETS)):
        good = growth.check(args.port) and good
    print(f'{"passed" if good else "FAILED"} in '
          f'{time.monotonic() - started:.1f}s')
    return 0 if good else 1


if __name__ == '__main__':
    start(main)
