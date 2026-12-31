#!/bin/sh
# Builds .cache/: the original yamllint, the files that tests use, and the
# test cases. Needs git and uv. Skips what is already there.
set -eu
cd "$(dirname "$0")/.."
mkdir -p .cache/corpus

if [ ! -x .cache/ref/bin/yamllint ]; then
    uv venv --python 3.15 .cache/ref
    uv pip install --python .cache/ref/bin/python -r tests/requirements.txt
fi

fetch() {
    dir=.cache/corpus/$1
    if [ "$(git -C "$dir/.git" rev-parse HEAD 2>/dev/null)" != "$3" ]; then
        git init -q "$dir"
        git -C "$dir" fetch -q --depth 1 "https://github.com/$2.git" "$3"
        git -C "$dir" checkout -q --detach FETCH_HEAD
    fi
}
fetch kube-prometheus prometheus-operator/kube-prometheus 54a465834112664de359c82a1c5d117a580dc97e
fetch community.general ansible-collections/community.general 6f092eb3ff60a9acdd680d8577c82b264e9df097
fetch yaml-test-suite yaml/yaml-test-suite 45db50aecf9b1520f8258938c88f396e96f30831
fetch yamllint-src adrienverge/yamllint cba56bcde1fdd01c1deb3f945e69764c291a6530

.cache/ref/bin/python tests/extract.py
