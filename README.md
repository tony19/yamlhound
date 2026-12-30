# yamlhound

A fast YAML linter, compatible with [yamllint](https://github.com/adrienverge/yamllint).

> **Status:** early development. It doesn't lint anything yet.

- **Same rules and config** as yamllint 1.38.0.
- **Accepts valid YAML that yamllint rejects**, such as a tab after a colon or `[http://x/?a=1]`.
- **`--compat`** brings back yamllint's exact behaviour. Use it if Ansible or another PyYAML program loads your files.

Two implementations are being compared, and one will be kept. See the [plan](docs/PLAN.md),
[decisions](docs/adr/README.md) and [specs](docs/specs/README.md).

yamlhound is a separate project and isn't affiliated with yamllint. License: [GPL-3.0-or-later](LICENSE).
