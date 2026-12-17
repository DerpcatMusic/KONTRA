#!/usr/bin/env bash
# Create per-kit KONTRA standalone configs and launcher entries.
# Safe to rerun; existing JSON configs are kept unless --force-config is passed.
set -euo pipefail
force=0
kits=()
for arg in "$@"; do
  case "$arg" in
    --force-config) force=1 ;;
    modern-massive|nu-metal|aggressive-rock|pop-punk|architects|punkbass) kits+=("$arg") ;;
    *) echo "Unknown argument: $arg" >&2; exit 2 ;;
  esac
done
if [ "${#kits[@]}" -eq 0 ]; then
  kits=(modern-massive nu-metal aggressive-rock pop-punk architects punkbass)
fi
want_kit() {
  local want=$1 k
  for k in "${kits[@]}"; do [ "$k" = "$want" ] && return 0; done
  return 1
}

apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
config_dir="${XDG_CONFIG_HOME:-$HOME/.config}/kontra-v3"
bin_dir="$HOME/.local/bin"

if [ -z "${KONTRA_BIN:-}" ]; then
  for cand in \
    "$HOME/.local/bin/kontra" \
    "$HOME/kontra-investigation/kontra-build/KONTRA-linux-x86_64/KONTRA" \
    "$HOME/kontra-investigation/fedora/stage/KONTRA"; do
    if [ -x "$cand" ]; then KONTRA_BIN="$cand"; break; fi
  done
fi
if [ -z "${KONTRA_BIN:-}" ]; then KONTRA_BIN=$(command -v kontra || true); fi
if [ -z "${KONTRA_BIN:-}" ] || [ ! -x "$KONTRA_BIN" ]; then
  echo "ERROR: KONTRA binary not found; pass KONTRA_BIN=/path/to/KONTRA" >&2
  exit 1
fi
KONTRA_BIN=$(readlink -f -- "$KONTRA_BIN")
mkdir -p "$apps" "$config_dir" "$bin_dir"

icon="audio-x-generic"
icon_src="${GGD_ICON:-$HOME/Pictures/GGD Thumbnail.png}"
if [ -f "$icon_src" ]; then
  icon_dir="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/512x512/apps"
  mkdir -p "$icon_dir"
  cp -f -- "$icon_src" "$icon_dir/ggd-kontra.png"
  icon="$icon_dir/ggd-kontra.png"
fi

docs="$HOME/.wine/drive_c/users/Public/Documents"

write_kit() {
  local slug=$1 name=$2 instrument=$3 library=$4 keyboard=${5:-false} cfg wrapper desktop
  cfg="$config_dir/$slug.json"
  if [ "$force" -eq 1 ] || [ ! -e "$cfg" ]; then
    cat > "$cfg" <<JSON
{
  "name": "$name",
  "instrument": "$instrument",
  "library": "$library",
  "keyboard": $keyboard
}
JSON
  fi
  wrapper="$bin_dir/kontra-$slug"
  cat > "$wrapper" <<EOF
#!/bin/sh
exec "$KONTRA_BIN" --single "$cfg" "\$@"
EOF
  chmod +x "$wrapper"
  desktop="$apps/ggd-$slug.desktop"
  cat > "$desktop" <<EOF
[Desktop Entry]
Type=Application
Version=1.0
Name=$name
Comment=Open $name in KONTRA single-library mode
Exec=$wrapper
Icon=$icon
Terminal=false
Categories=AudioVideo;Audio;Music;
StartupNotify=true
EOF
  echo "wrote $desktop"
  if [ -f "$cfg" ]; then
    local inst
    inst=$(sed -n 's/.*"instrument"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$cfg" | head -n1)
    if [ -n "$inst" ] && [ ! -e "$inst" ]; then
      echo "WARNING: instrument for $name does not exist: $inst" >&2
      echo "         Edit $cfg before launching this kit." >&2
    fi
  fi
}

if want_kit modern-massive; then
  write_kit \
    modern-massive "GGD Modern & Massive" \
    "$docs/GGD Modern and Massive/Instruments/Modern & Massive Drums.nki" \
    "$docs/GGD Modern and Massive"
fi
if want_kit nu-metal; then
  write_kit \
    nu-metal "GGD Nu Metal" \
    "$docs/One Kit Wonder - Nu Metal/Instruments/One Kit Wonder - Nu Metal.nki" \
    "$docs/One Kit Wonder - Nu Metal"
fi
if want_kit aggressive-rock; then
  write_kit \
    aggressive-rock "GGD Aggressive Rock" \
    "$docs/One Kit Wonder - Aggressive Rock/Instruments/One Kit Wonder - Aggressive Rock.nki" \
    "$docs/One Kit Wonder - Aggressive Rock"
fi
if want_kit pop-punk; then
  write_kit \
    pop-punk "GGD Pop Punk" \
    "$docs/One Kit Wonder - Pop Punk/Instruments/One Kit Wonder - Pop Punk.nki" \
    "$docs/One Kit Wonder - Pop Punk"
fi
if want_kit architects; then
  write_kit \
    architects "GGD Architects" \
    "$docs/One Kit Wonder - Architects/Instruments/One Kit Wonder - Architects.nki" \
    "$docs/One Kit Wonder - Architects"
fi
if want_kit punkbass; then
  write_kit \
    punkbass "PunkBass" \
    "$docs/PunkBass/Instruments/PunkBass.nki" \
    "$docs/PunkBass" true
fi
cat > "$apps/kontra.desktop" <<EOF
[Desktop Entry]
Type=Application
Version=1.0
Name=KONTRA
Comment=KONTRA sampler and browser
Exec=$KONTRA_BIN
Icon=$icon
Terminal=false
Categories=AudioVideo;Audio;Music;
StartupNotify=true
EOF
echo "wrote $apps/kontra.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$apps" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1 && [ -f "$icon" ]; then
  gtk-update-icon-cache -q "$(dirname -- "$(dirname -- "$icon")")" >/dev/null 2>&1 || true
fi
