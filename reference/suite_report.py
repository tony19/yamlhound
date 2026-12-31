"""Runs the YAML test suite in both modes and writes SUITE.md.

Run it with .cache/ref/bin/python. It checks whether each file is accepted, and
whether its content is read as the suite's `tree` says. Exit code 1 if a listed
case has no reason below, a reason has no case, or a file needed compat rules.
"""

import glob
import os
import re
import sys

import yaml

import yamlhound_ref as ref

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SUITE = os.path.join(ROOT, '.cache', 'corpus', 'yaml-test-suite', 'src')
REPORT = os.path.join(ROOT, 'reference', 'SUITE.md')

EMPTY_KEY = 'Empty key. Spec section 3, "Known, not fixed".'
COLON_NAME = ('Anchor name ending in `:`. Spec section 3, "Known, not fixed": '
              'policy 2 wins.')
REASONS = {
    '2JQS': EMPTY_KEY,
    '2SXE': COLON_NAME,
    '6M2F': EMPTY_KEY,
    'CFD4': EMPTY_KEY,
    'FRK4': EMPTY_KEY,
    'M2N8-00': EMPTY_KEY,
    'NHX8': EMPTY_KEY,
    'NKF9': EMPTY_KEY,
    'S3PD': EMPTY_KEY,
    'SM9W-01': EMPTY_KEY,
    'UKK6-00': EMPTY_KEY,
    'W5VH': COLON_NAME,
    'ZYU8-02': ('A second version number after `%YAML 1.1`. No fix covers it, '
                'and the suite itself skips this file as "not at all usefully '
                'valid".'),
}

END_OF_FILE = ('The file ends in a line of only spaces, without a line break, '
               'inside a block scalar. The suite expects one more line break '
               'in the value. The same in compat.')
CONTENT_REASONS = {'JEF9-02': END_OF_FILE, 'L24T-01': END_OF_FILE}


def decode(text):
    """The suite's visible markers, in the order its own tools replace them."""
    for old, new in (('␣', ' '), ('—*»', '\t'), ('←', '\r'), ('⇔', '\ufeff'),
                     ('↵', ''), (r'∎\n\Z', '')):
        text = re.sub(old, new, text)
    return text


def load_suite(with_tree=False):
    """Yields (ID, name, is it valid, text), and the tree if asked. Fields
    carry over within a file."""
    for path in sorted(glob.glob(os.path.join(SUITE, '*.yaml'))):
        with open(path, encoding='utf-8') as f:
            tests = yaml.load(f, Loader=yaml.BaseLoader)
        name = os.path.basename(path)[:-5]
        kept = {}
        for number, test in enumerate(tests):
            kept.update({k: test[k] for k in ('name', 'yaml', 'tree')
                         if k in test})
            case = name if len(tests) == 1 else (
                f'{name}-{number:0{len(str(len(tests)-1)) + 1}d}')
            found = case, kept['name'], 'fail' not in test, decode(kept['yaml'])
            yield (*found, kept.get('tree')) if with_tree else found


def expected_tree(tree):
    return [decode(line.lstrip() if line.lstrip().startswith('=VAL')
                   else line.strip()) for line in tree.strip('\n').split('\n')]


def read_tree(text, loader):
    """What the loader reads, in the suite's notation."""
    lines = []
    for event in yaml.parse(text, Loader=loader):
        kind = type(event).__name__
        marks = ''
        if kind != 'AliasEvent' and getattr(event, 'anchor', None):
            marks += f' &{event.anchor}'
        if getattr(event, 'tag', None):
            marks += f' <{event.tag}>'
        if kind == 'ScalarEvent':
            value = event.value
            for old, new in (('\\', '\\\\'), ('\n', '\\n'), ('\t', '\\t'),
                             ('\r', '\\r'), ('\b', '\\b')):
                value = value.replace(old, new)
            lines.append(f'=VAL{marks} {event.style or ":"}{value}')
        elif kind == 'AliasEvent':
            lines.append(f'=ALI *{event.anchor}')
        elif kind.startswith('Document'):
            start = 'Start' in kind
            lines.append(('+DOC' if start else '-DOC') +
                         (' ---' if start else ' ...') * bool(event.explicit))
        else:
            what = {'St': 'STR', 'Ma': 'MAP', 'Se': 'SEQ'}[kind[:2]]
            flow = {'MAP': ' {}', 'SEQ': ' []'}.get(what, '')
            if 'Start' in kind:
                lines.append('+' + what +
                             flow * bool(getattr(event, 'flow_style', False)) +
                             marks)
            else:
                lines.append('-' + what)
    return lines


def problem(text, compat):
    """The syntax problem as text, or None."""
    ref.install()
    ref.Active.compat = compat
    ref.Active.start_file()
    try:
        found = ref.get_syntax_error(text)
    except ref.BadCharacter as e:
        found = e.args[0]
    return found and f'{found.line}:{found.column} ' + found.desc[14:-9]


def table(rows):
    lines = ['| Case | Name | Result | Reason |', '|---|---|---|---|']
    for case, name, result in rows:
        reason = {**REASONS, **CONTENT_REASONS}.get(case, '**NO REASON**')
        cells = [case, name, f'`{result}`' if result else 'accepted', reason]
        lines.append('| ' + ' | '.join(
            c.replace('|', '\\|') for c in cells) + ' |')
    return '\n'.join(lines)


def main():
    cases = list(load_suite(with_tree=True))
    counts = dict.fromkeys(
        [(v, m) for v in (True, False) for m in ('compat', 'fixed')], 0)
    rejected, accepted, both, misread, fallback = [], [], [], [], []
    right = dict.fromkeys(('compat', 'fixed'), 0)
    for case, name, valid, text, tree in cases:
        compat, fixed = problem(text, True), problem(text, False)
        if fixed is None and not ref.Active.fixed():
            fallback.append(case)
        if valid:
            for mode, error, loader in (
                    ('compat', compat, ref.CompatLoader),
                    ('fixed', fixed, ref.FixedLoader)):
                if error:
                    continue
                if case not in fallback and (
                        read_tree(text, loader) == expected_tree(tree)):
                    right[mode] += 1
                elif mode == 'fixed':
                    misread.append((case, name, None))
        counts[valid, 'compat'] += compat is None
        counts[valid, 'fixed'] += fixed is None
        if valid and fixed:
            rejected.append((case, name, fixed))
        elif not valid and not fixed:
            (accepted if compat else both).append((case, name, compat))
    valid = sum(c[2] for c in cases)
    listed = {row[0] for row in rejected + accepted}
    with open(REPORT, 'w', encoding='utf-8') as f:
        f.write(f'''# YAML test suite results

Written by `suite_report.py` from tag v2022-01-17. Don't edit it by hand: the reasons are in that script.

| | Cases | Accepted by compat | Accepted by fixed |
|---|---|---|---|
| Valid | {valid} | {counts[True, 'compat']} | {counts[True, 'fixed']} |
| Invalid | {len(cases) - valid} | {counts[False, 'compat']} | {counts[False, 'fixed']} |

"Accepted" means no syntax error. Compared with the suite's `tree`, compat reads the content of {right['compat']} accepted valid cases correctly, and fixed {right['fixed']}. Files that needed compat rules in fixed mode: {', '.join(fallback) or 'none'}.

## Valid and accepted, but read differently from the suite ({len(misread)})

{table(misread) if misread else 'None.'}

## Valid, but still rejected in fixed mode ({len(rejected)})

{table(rejected)}

## Invalid, rejected by compat, but accepted by fixed ({len(accepted)})

{table(accepted) if accepted else 'None.'}

## Invalid, but accepted in both modes ({len(both)})

Policy 2 keeps these: {', '.join(row[0] for row in both)}.
''')
    misread = {row[0] for row in misread}
    missing = sorted(listed - set(REASONS) | misread - set(CONTENT_REASONS))
    unused = sorted(set(REASONS) - listed | set(CONTENT_REASONS) - misread)
    print(f'{len(cases)} cases: {counts}')
    print(f'still rejected: {len(rejected)}, newly accepted: {len(accepted)}')
    print(f'without a reason: {missing}; unused reasons: {unused}')
    print(f'read correctly: {right}; needed compat rules: {fallback}')
    return bool(missing or unused or fallback)


if __name__ == '__main__':
    sys.exit(main())
