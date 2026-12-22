#!/usr/bin/env bash
# The shared layout on the real game: every .vpk a symlink into a source install, everything else a copy.
# Then the CS2 server (with whatever addons the source has) runs from it, then SteamCMD app_update 730 runs on it.
# Source must NOT be your CS2 client while testing: use a server install.
#   bash tests/research/symlink_server.sh <source install> [seconds to run the server, default 60]
# Checks that no file of the source changed (path, inode, size, mtime, ctime).
set -u
export LC_ALL=C
SRC=$(realpath "$1"); RUN=${2:-60}; W=${W:-$HOME/.cache/cs2m-research}; T=$W/symsrv; export STEAMHOME=${STEAMHOME:-$HOME/.local/share/cs2-manager/steam-home}
snap() { (cd "$SRC" && find . -printf '%p %i %s %T@ %C@\n' | sort); }
snap > "$W/src.before"
rm -rf "$T"; mkdir -p "$T"
t0=$(date +%s.%N)
(cd "$SRC" && find game -type f ! -path '*/steamapps/workshop/*' ! -name '*.log' -print0) | while IFS= read -r -d '' f; do
  mkdir -p "$T/$(dirname "$f")"
  case "$f" in *.vpk) ln -s "$SRC/$f" "$T/$f";; *) cp -p "$SRC/$f" "$T/$f";; esac
done
echo "layout built in $(awk -v a="$t0" -v b="$(date +%s.%N)" 'BEGIN{printf "%.1f", b-a}') s: $(find "$T" -type l | wc -l) symlinks, $(find "$T" -type f | wc -l) copied files, $(du -sh "$T" | cut -f1) on disk"
echo "== server from the layout (port 27115, ${RUN} s)"
cd "$T/game" && HOME=$STEAMHOME timeout -s INT "$RUN" steam-run ./cs2.sh -dedicated -port 27115 +sv_lan 1 +map de_dust2 > "$W/symsrv.log" 2>&1
grep -aE "Metamod:Source version|CounterStrikeSharp.*(version|Loaded)|CaptureThrows|Loading plugin|Host activate|Network socket 'server' opened|logged on to Steam|SharpTimer loaded|Failed|ERROR" "$W/symsrv.log" | tr -d '\r' | cut -c1-150 | sort -u | head -20
P=$(pgrep -f "symsrv/game/bin/linuxsteamrt64/cs2" | head -1); [ -n "$P" ] && kill -9 "$P"
echo "== SteamCMD app_update 730 on the layout (no appmanifest, no validate)"
HOME=$W/home steamcmd +force_install_dir "$T" +login anonymous +app_update 730 +quit > "$W/symsrv-steamcmd.out" 2>&1
echo "  $(tr -d '\r' < "$W/symsrv-steamcmd.out" | grep -aE 'Success|Error' | tail -1)"
echo "  afterwards: $(find "$T/game" -type l | wc -l) symlinks, $(find "$T/game" -type f -newer "$W/src.before" ! -path '*/steamapps/*' | wc -l) files written by SteamCMD or the server"
snap > "$W/src.after"
d=$(diff "$W/src.before" "$W/src.after" | grep '^[<>]' | wc -l)
echo "== source install: $([ "$d" = 0 ] && echo "untouched (no path, inode, size, mtime or ctime changed)" || { echo "$d LINES DIFFER:"; diff "$W/src.before" "$W/src.after" | head; })"
