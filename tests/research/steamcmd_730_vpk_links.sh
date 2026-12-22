#!/usr/bin/env bash
# Approach A on the real app: a new folder holding only hardlinks to the VPKs of an existing CS2 install
# (use a server install, not your client), no appmanifest, then SteamCMD app_update 730 [validate].
# A watchdog kills SteamCMD when files that are not links (new data) pass LIMIT bytes (default 2 GB).
#   bash tests/research/steamcmd_730_vpk_links.sh <source install> [validate]
set -u
export LC_ALL=C
SRC=$1; V=${2:-}; W=${W:-$HOME/.cache/cs2m-research}; T=$W/s730; LIMIT=${LIMIT:-2000000000}
export HOME=$W/home
rm -rf "$T"; mkdir -p "$T"
(cd "$SRC" && find game -name '*.vpk' ! -path '*/workshop/*' ! -path '*/addons/*' -print0) | while IFS= read -r -d '' f; do
  mkdir -p "$T/$(dirname "$f")"; ln "$SRC/$f" "$T/$f"; done
(cd "$T" && find . -type f -printf '%p %i\n' | sort) > "$W/s730.before"
echo "linked $(wc -l < "$W/s730.before") VPKs, $(du -sb --apparent-size "$T" | cut -f1) bytes"
start=$(date +%s)
steamcmd +force_install_dir "$T" +login anonymous +app_update 730 $V +quit > "$W/logs/s730.out" 2>&1 &
pid=$!
new() { find "$T" -type f -links 1 -printf '%s\n' | awk '{s+=$1} END{print s+0}'; }
while kill -0 $pid 2>/dev/null; do
  sleep 5; n=$(new)
  if [ "$n" -gt "$LIMIT" ]; then echo "over the limit ($n bytes new): stopping"; pkill -KILL -f "force_install_dir $T"; break; fi
done
wait $pid 2>/dev/null; echo "steamcmd done after $(( $(date +%s) - start )) s: $(tr -d '\r' < "$W/logs/s730.out" | grep -aE 'Success|Error|ERROR' | tail -1)"
(cd "$T" && find . -type f -printf '%p %i\n' | sort) > "$W/s730.after"
echo "VPKs still the same inode (still linked): $(join "$W/s730.before" "$W/s730.after" | awk '$2==$3' | wc -l) of $(wc -l < "$W/s730.before")"
echo "new data written: $(new) bytes in $(find "$T" -type f -links 1 | wc -l) files"
echo "largest new files:"; find "$T" -type f -links 1 -printf '%s %P\n' | sort -rn | head -5
