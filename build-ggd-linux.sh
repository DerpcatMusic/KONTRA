#!/usr/bin/env bash
# Build KONTRA, the dedicated GGD plugin entries and the standalone app.
# Each plugin is built in its own cargo invocations: the thin GGD entries
# depend on kontra-plugin as a library (default-features = false), and
# building all workspace plugins at once would unify clap/vst3 features into
# that dependency and duplicate its export symbols.
set -euo pipefail
cd "$(dirname -- "${BASH_SOURCE[0]}")"
export PATH="$HOME/.cargo/bin:$PATH"
plugins="${GGD_PLUGINS:-kontra-plugin kontra-plugin-modern-massive kontra-plugin-nu-metal kontra-plugin-aggressive-rock kontra-plugin-pop-punk kontra-plugin-architects kontra-plugin-punkbass}"
for plugin in $plugins; do
  cargo moose build --clap --vst3 -p "$plugin"
done
cargo build --release --locked -p kontra-plugin --features standalone --bin kontra-standalone
cp target/release/kontra-standalone target/bundles/kontra-standalone
stage="${1:-../kontra-build/KONTRA-linux-x86_64-new}"
rm -rf -- "$stage"
python3 .github/scripts/stage_nightly.py \
  --platform linux-x86_64 \
  --stage "$stage" \
  --bundles target/bundles
