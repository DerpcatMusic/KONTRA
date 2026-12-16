#!/usr/bin/env bash
set -euo pipefail
: "${HOME:?HOME is required}"
source_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
test -e "$source_dir/KONTRA.clap" || { echo "Missing package file: KONTRA.clap" >&2; exit 1; }
test -d "$source_dir/KONTRA.vst3" || { echo "Missing package file: KONTRA.vst3" >&2; exit 1; }
mkdir -p "$HOME/.clap" "$HOME/.vst3"
shopt -s nullglob
for src in "$source_dir"/*.clap; do
  base=$(basename -- "$src")
  install -m 755 -- "$src" "$HOME/.clap/$base"
done
for src in "$source_dir"/*.vst3; do
  test -d "$src" || continue
  base=$(basename -- "$src")
  tmp=$(mktemp -d "$HOME/.vst3/.KONTRA-install.XXXXXX")
  cp -R -- "$src" "$tmp/$base"
  if test -e "$HOME/.vst3/$base" || test -L "$HOME/.vst3/$base"; then
    mv -- "$HOME/.vst3/$base" "$tmp/previous"
  fi
  if ! mv -- "$tmp/$base" "$HOME/.vst3/$base"; then
    test ! -e "$tmp/previous" || mv -- "$tmp/previous" "$HOME/.vst3/$base"
    rm -rf -- "$tmp"
    exit 1
  fi
  rm -rf -- "$tmp"
done
printf '%s\n' 'Installed KONTRA plugins. Rescan plugins in your DAW.'
