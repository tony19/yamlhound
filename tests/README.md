# Tests

Checks a port on about 26,500 cases. What must match is in [the testing spec](../docs/specs/testing.md).

```sh
PY=.cache/ref/bin/python
tests/setup.sh                        # once: fetches the original and builds the cases
$PY tests/check.py PORT               # everything a port must pass
$PY tests/check.py RUST BLOOD         # that both ports do the same (T5)
$PY -m unittest discover -s tests -p 'test_*.py'    # tests of the runner itself
```

`check.py PORT` runs the port with `--compat`, with `--no-compat` and with neither flag, and compares:

| Left | Right | What | Tier |
|---|---|---|---|
| original | `--compat` | stdout and exit code. After a traceback of the original, only the start of stdout. | T1 |
| reference | `--compat` | stdout, stderr and exit code. Covers the cases that T1 checks only in part. | |
| reference | `--no-compat` | the same | T2 |
| reference | neither flag | the same. Covers the default, and `compat` in the config. | |
| `--compat` | `--no-compat` | a syntax error in fixed mode only is a failure | T4 |

It prints one line for each, the smallest failing cases, and commands to repeat or shrink them. All failures of a run
are in its own folder in `.cache/failures/`. Exit code: 0 all good, 1 something differs, 2 it could not run.

Then growth.py runs the port on 44 repetitive inputs of 0.25 and 1 MB. If the bigger one takes 8 times as much CPU time
or more, some work is probably quadratic. That takes 10 s, and is left out if you choose sets or cases.

**Case sets:** `yamllint`, `suite` and `corpus` come from extract.py, `fuzz` from fuzz.py, and `extra` is written by
hand in extra.py. `extra` also has the `-j` cases, which run five times each to expose races. A set that has fewer cases
than `MINIMUM` in run.py stops the run.

**Options** of both commands: `--fuzz SEED:COUNT` for more or other mutations (a seed always gives the same cases),
`--sets fuzz`, `--only 'suite/*'`, `--sample 500`, `--jobs N`.

**One comparison:** `run.py LEFT RIGHT --mode compat|fixed|none [--stderr]`. With `--right-args='-j 4'` it adds flags,
and with `--shrink CASE` it makes a failing case smaller.

**Accepted differences** are in `allowlist.txt`, which explains itself. Also, a case with a `differs` field may differ
from the original, for a reason in the behaviour spec, such as an option that it doesn't have. It must still equal the
reference.

**Files without permission:** these cases are skipped, with a message, when run as root.

**Batching.** Python programs are imported once and forked per case. Output of `original` and `reference` is cached in
`.cache/results/` by program and interpreter version, input, config, arguments and folder order. Editing `execute.py`,
`batch.py` or `cases.py` starts a new cache. To check that batching changes nothing:

```sh
$PY tests/run.py original original --single --stderr --sample 3000
```

A `.py` file also works as `PORT`. That is how to test this folder: plant a bug in a copy of the reference.
