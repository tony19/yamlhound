#!/bin/bash
# Builds everything that bench/measure.py times, from scratch, into the folder $1.
# Prints how long each clean build of the two ports takes.
set -eu
[ $# = 1 ] || { echo "usage: bench/build.sh OUT" >&2; exit 2; }
mkdir -p "$1"
out=$(cd "$1" && pwd)
cd "$(dirname "$0")/.."

cd impl/rust
target="$out/target"
rm -rf "$target"
cargo fetch --locked
echo "Rust, clean build:"
( time cargo build --locked --release --target-dir "$target" )
cp "$target/release/yamlhound" "$out/rust"
cargo build --locked --profile unchecked --target-dir "$target"
cp "$target/unchecked/yamlhound" "$out/rust-unchecked"
cargo build --locked --release --example inprocess --target-dir "$target"
cp "$target/release/examples/inprocess" "$out/rust-inprocess"
cargo build --locked --release --features memchr --target-dir "$target-memchr"
cp "$target-memchr/release/yamlhound" "$out/rust-memchr"

cd ../blood
db="$out/blood-db"
rm -rf "$db"
echo "Blood, clean build:"
( time blood build --db "$db" --opt 3 --lto full -o "$out/blood" )
blood build yamlhound.inprocess.main --db "$db" --opt 3 --lto full -o "$out/blood-inprocess"
