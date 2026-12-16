#!/usr/bin/env bash
set -euo pipefail
: "${HOME:?HOME is required}"
for base in 'KONTRA' 'GGD Modern & Massive' 'GGD Nu Metal' 'GGD Aggressive Rock'; do
  rm -f -- "$HOME/.clap/$base.clap"
  rm -rf -- "$HOME/.vst3/$base.vst3"
done
printf '%s\n' 'Removed installed KONTRA plugin files. Libraries, settings and logs remain.'
