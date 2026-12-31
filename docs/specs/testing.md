# Testing

How we know both implementations are correct. Section numbers refer to [behaviour](behaviour.md).

**Two references.** The original is the reference for compat. For fixed mode, we patch a copy of PyYAML and
yamllint with behaviour sections 3 and 4. It is slow but short, easy to review, and gives exact expected output.

| Tier | Check | Pass condition |
|---|---|---|
| T1 | compat vs the original | Identical stdout and exit code. If the original prints a traceback, its stdout must be a prefix of the port's. |
| T2 | fixed vs the patched reference | Identical stdout and exit code |
| T3 | patched reference vs the YAML test suite | Every valid document still rejected, and every invalid one newly accepted, is on a reviewed list |
| T4 | policy 2 | No input that passes the syntax check in compat fails it in fixed, over all inputs including fuzz |
| T5 | Rust vs Blood | Identical stdout, stderr and exit code in both modes, on everything including fuzz |

**Allowlist:** any other difference must be in a committed list with a test. New entries need the user's approval.
Cases that use something the original lacks or that behaviour section 5 changes, such as `-j` or an unsupported regular
expression, are marked as such instead. They must still equal the patched reference exactly.

**Inputs:** yamllint's own test cases, the YAML test suite, both corpora, and mutated files from fixed seeds.

**Python details that need their own tests:**
`%r` output for odd characters; UTF-8 error text in tag escapes; nesting depth going negative after a stray `]`;
rule order following the config; `max: true` printing as `True`; lone surrogates from escapes; `os.walk` order (raw
directory order, files first, no symlinked folders); assertion failures becoming findings; `0o17` as an integer
in config; `splitlines()` on `ignore` text; pathspec matching.

**Test runner:** split across processes, with reference output cached by input hash. A normal run should take about
a minute. Longer fuzz runs happen at phase gates.
