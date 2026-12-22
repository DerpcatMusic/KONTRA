#!/usr/bin/env bash
# One quiet session (run as ~/.cache/kontakto-quiet tools/kontakt-reference/session_una.sh): calibrate, Una recordings x2, calibrate again.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd); . "$here/../kontra_libraries.sh"; W=${KONTRA_REFERENCE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/kontra-reference}; export KONTRA_MAX_LOAD=${KONTRA_MAX_LOAD:-8}
OUT=$W/log/session_una.txt; : >"$OUT"; say() { echo "$@" | tee -a "$OUT"; }
CAL=$KONTRA_REF_SRC/calibration.nki
UNA="$KONTRA_LIBRARIES/Kontakt/Una Corda Library/Instruments/Una Corda Cotton.nki"
# persistent wineserver so the calibration stamp (sink + wineserver pid) survives Kontakt restarts; killed by PID at the end
wine_pids() { pgrep -x "wineserver|services.exe|winedevice.exe|explorer.exe|plugplay.exe|svchost.exe|rpcss.exe|Kontakt 8.exe|start.exe|Xvfb" | sort; }
allb=$(wine_pids); before=$(pgrep -x wineserver | sort); wineserver -p; sleep 1
WS=$(comm -13 <(echo "$before") <(pgrep -x wineserver | sort) | head -1); say "persistent wineserver pid ${WS:-existing}"
export KONTRA_WS_PID=${WS:-}
trap 'sleep 2; for p in $(comm -13 <(echo "$allb") <(wine_pids)); do kill $p 2>/dev/null; done; true' EXIT
say "load at start: $(cat /proc/loadavg)"
"$here/kontakt.sh" start "$CAL" && "$here/kontakt.sh" calibrate | tail -2 | tee -a "$OUT" || { say "PRE-CALIBRATION FAILED"; "$here/kontakt.sh" stop; exit 1; }
"$here/kontakt.sh" stop; sleep 3
"$here/kontakt.sh" start "$UNA" && "$here/una_setup.sh"
rec() { # name scenario spacing n
  python3 "$here/scenario.py" "$here/scenarios/$2.txt" "$W/wav/$1.mid" >/dev/null &&
  "$here/record.sh" "$W/wav/$1.mid" "$W/wav/$1.wav" 3 >/dev/null 2>"$W/log/rec_err.txt" || { say "$1: RECORD FAILED: $(tail -1 "$W/log/rec_err.txt")"; return; }
  say "$1 [$(grep load1 "$W/wav/$1.wav.log")]"; python3 "$here/note_levels.py" "$W/wav/$1.wav" "$3" "$4" | tee -a "$OUT"; }
for r in ${REPS:-a b}; do
  rec g39_v100_$r una_g39_v100 6 1; rec g94_v100_$r una_g94_v100 6 1
  rec g39_multi_$r una_g39_multi 6 3; rec g39_cc64_$r una_g39_v100_cc64 6 1   # cc64 last: it restores CC7=127
done
"$here/kontakt.sh" stop; sleep 3
"$here/kontakt.sh" start "$CAL" && "$here/kontakt.sh" calibrate | tail -2 | tee -a "$OUT" || say "POST-CALIBRATION FAILED"
"$here/kontakt.sh" stop; say "load at end: $(cat /proc/loadavg)"
