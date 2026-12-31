"""Checks policy 2: no input that passes in compat may fail in fixed mode.

Run it with .cache/ref/bin/python. It covers the YAML test suite, yamllint's
spec examples, both corpora and seeded mutated inputs, and also checks that
compat gives the same syntax result as the untouched PyYAML.

A file that only fixed mode's scanner would reject is linted with compat rules
instead (see DECISIONS.md), so the policy holds by construction. The check
counts how often that was needed, because each case is a conflict between a fix
and the policy. Exit code 1 if anything is wrong.
"""

import argparse
import collections
import concurrent.futures
import glob
import multiprocessing
import os
import random
import sys
import time

import yaml

import suite_report
import yamlhound_ref as ref

CORPUS = os.path.join(suite_report.ROOT, '.cache', 'corpus')
CHUNK = 250
PIECES = ['\t', ' ', '\n', '\n\t', '\n  ', '\r', '\r\n', ': ', ':', '? ', '?',
          '- ', '-', '[', ']', '{', '}', ',', ', ', '#', ' #', '&a', '&a:b ',
          '*a', '*a ', '!', '!t', '!!str ', '!<t:x>', '%', '%YAML 1.2\n',
          '%TAG ! t:\n', '|', '>', '|\n', '>-\n', '"', "'", '\\', '---',
          '\n---\n', '...', '\n...\n', '\ufeff', '\n\ufeff', '\x85', '\u2028',
          '\u2029', '\x7f', '\x80', '\x07', 'a', 'é', '::', '"a": ', '{a: b}',
          '[a, b]', '"\\\n', '<<: ', '@', '`', '\n\n', '~', '=', '.', '1']
EXTRA = ['[::1, a?b, ?c]\n', '{a: !!str, "b":1, *c :d}\n', '--- |\nfoo\n...\n',
         '&a.b x\n', '{"a"\n: b, ? c\n: d}\n', '%TAG !e! t:x\n---\n!e!y z\n',
         'a:\tb\t# c\n', '- [\n\ta,\n\tb\n  ]\n', 'a: "x\x85y"\n',
         '- &x :b\n- {&x :"c"}\n- [?"d"]\n', '[!a[b] c, !d(e) f]\n']


def syntax(text, loader):
    """The problem, None, or 'crash'."""
    ref.install()
    try:
        found = ref.check_syntax(text, loader)
    except ref.BadCharacter as e:
        return 'character', str(e.args[0])
    except Exception as e:
        return 'crash', repr(e)
    return found and str(found)


def check(text):
    """Returns (what went wrong or None, did compat pass, was it a conflict)."""
    original = syntax(text, yaml.BaseLoader)
    compat = syntax(text, ref.CompatLoader)
    if compat != original and not (original and original[0] == 'crash' and
                                   type(compat) is str):
        return f'compat: {compat}, original: {original}', False, False
    alone = syntax(text, ref.FixedLoader)
    if type(alone) is tuple and alone[0] == 'crash':
        return f'fixed crashed: {alone}', False, False
    fixed = suite_report.problem(text, compat=False)
    if compat is None and fixed is not None:
        return f'POLICY: fixed rejects it: {fixed}', True, True
    if (alone is None) != (fixed is None) and compat is not None:
        return f'fixed alone: {alone}, but in full: {fixed}', False, False
    return None, compat is None, compat is None and alone is not None


def mutate(rng, seeds):
    text = rng.choice(seeds)
    if len(text) > 400:
        start = text.rfind('\n', 0, rng.randrange(len(text))) + 1
        text = text[start:start + 400]
    for _ in range(rng.choice((1, 1, 2, 3, 5))):
        at = rng.randint(0, len(text))
        end = min(len(text), at + rng.choice((0, 1, 1, 2, 5, 20)))
        how = rng.randrange(6)
        if how < 3:
            text = text[:at] + rng.choice(PIECES) + text[at:]
        elif how == 3:
            text = text[:at] + text[end:]
        elif how == 4:
            text = text[:at] + rng.choice(PIECES) + text[end:]
        else:
            to = rng.randint(0, len(text))
            text = text[:to] + text[at:end] + text[to:]
    return text


def corpus_files():
    found = []
    for name in ('community.general', 'kube-prometheus'):
        for ending in ('yml', 'yaml'):
            found += glob.glob(os.path.join(CORPUS, name, '**', '*.' + ending),
                               recursive=True, include_hidden=True)
    return sorted(found)


def read(path):
    with open(path, 'rb') as f:
        return ref.decoder.auto_decode(f.read())


def run(job):
    kind, value = job
    if kind == 'mutated':
        rng = random.Random(f'{value[0]}/{value[1]}')
        inputs = [('', mutate(rng, SEEDS)) for _ in range(CHUNK)]
    elif kind == 'suite':
        inputs = [('suite ' + c, text)
                  for c, _, _, text in suite_report.load_suite()]
    else:
        inputs = [(p, read(p)) for p in value]
    counts, wrong, conflicts = collections.Counter(), [], []
    for name, text in inputs:
        problem, passed, conflict = check(text)
        counts['inputs'] += 1
        counts['pass'] += passed
        if problem:
            wrong.append((name, text[:500], problem))
        if conflict:
            conflicts.append((name, text))
    return kind, counts, wrong, conflicts


SEEDS = []


def start(seeds):
    SEEDS[:] = seeds


def main():
    parser = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    parser.add_argument('--count', type=int, default=60000)
    parser.add_argument('--seed', default='1')
    parser.add_argument('--jobs', type=int, default=min(8, os.cpu_count() or 1))
    parser.add_argument('--show-conflicts', type=int, default=0, metavar='N')
    args = parser.parse_args()
    began = time.monotonic()

    files = sorted(corpus_files(), key=os.path.getsize, reverse=True)
    examples = sorted(glob.glob(os.path.join(
        CORPUS, 'yamllint-src', 'tests', 'yaml-1.2-spec-examples', '*')))
    seeds = [c[3] for c in suite_report.load_suite()] + EXTRA * 5
    seeds += [read(p) for p in examples + files[::20]]
    jobs = [('corpus', [p]) for p in files[:60]]
    jobs += [('corpus', files[i:i+20]) for i in range(60, len(files), 20)]
    jobs += [('suite', None), ('examples', examples)]
    jobs += [('mutated', (args.seed, i))
             for i in range((args.count + CHUNK - 1) // CHUNK)]

    totals = collections.defaultdict(collections.Counter)
    wrong, conflicts = [], collections.defaultdict(list)
    with concurrent.futures.ProcessPoolExecutor(
            args.jobs, mp_context=multiprocessing.get_context('spawn'),
            initializer=start, initargs=(seeds,)) as pool:
        for kind, counts, bad, found in pool.map(run, jobs):
            totals[kind] += counts
            wrong += bad
            conflicts[kind] += found
    for kind, counts in totals.items():
        print(f'{kind}: {counts["inputs"]} inputs, {counts["pass"]} pass in '
              f'compat, {len(conflicts[kind])} of those need compat rules')
        for name, text in conflicts[kind][:args.show_conflicts]:
            print(f'    {name} {ascii(text)}')
    for name, text, problem in wrong[:20]:
        print(f'WRONG {name} {ascii(text)}\n    {problem}')
    print(f'{len(wrong)} wrong, {time.monotonic() - began:.0f} seconds')
    return bool(wrong)


if __name__ == '__main__':
    sys.exit(main())
