#!/bin/sh
# Compile l'appli à publier, sans laisser les dossiers de ce PC dans le programme.
cd "$(dirname "$0")" || exit 1
m=$(cygpath -m "$HOME" | sed 's,/,\\\\,g'); p=$(pwd -W | sed 's,/,\\\\,g')
cargo build --release -p canape --target-dir target/publie --config "target.x86_64-pc-windows-msvc.rustflags=[\"--remap-path-prefix=$m\\\\.cargo=cargo\",\"--remap-path-prefix=$m\\\\.rustup=rustup\",\"--remap-path-prefix=$p=canape\"]" "$@"
