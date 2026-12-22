#!/usr/bin/env bash
# Valve's Windows SteamCMD under Wine: same hardlink checks as steamcmd_links.sh (app 1007, dummy data).
# Wine only: it shows SteamCMD's Windows code path (which files it creates, moves, opens), not NTFS itself.
#   bash tests/research/steamcmd_wine.sh     (wine and strace on PATH)
set -u
W=${W:-$HOME/.cache/cs2m-research}/wine; mkdir -p "$W"; export WINEPREFIX=$W/prefix WINEDEBUG=-all
[ -f "$W/steamcmd/steamcmd.exe" ] || { mkdir -p "$W/steamcmd"; curl -sL https://steamcdn-a.akamaihd.net/client/installer/steamcmd.zip -o "$W/sc.zip" && (cd "$W/steamcmd" && unzip -oq ../sc.zip); }
A=$W/a; B=$W/b; F=steamclient64.dll
run() { strace -f -qq -e trace=openat,rename,renameat,renameat2 -o "$W/$1.strace" wine "$W/steamcmd/steamcmd.exe" +force_install_dir "Z:$A" +login anonymous +app_update 1007 ${2:-} +quit > "$W/$1.out" 2>&1
  echo "  exit $?: $(tr -d '\r' < "$W/$1.out" | grep -aE 'Success|Error' | tail -1)"; }
echo "== bootstrap + install"; rm -rf "$A" "$B"; run boot validate; [ -f "$A/$F" ] || run install validate
ls "$A" | head; [ -f "$A/$F" ] || { echo "no $F"; exit 1; }
cp "$A/$F" "$W/stale"; printf 'STALE' | dd of="$W/stale" bs=1 seek=8192 conv=notrunc status=none
rm -f "$B"; ln "$W/stale" "$B"; mv -f "$W/stale" "$A/$F"; c0=$(sha1sum < "$B"); i0=$(stat -c %i "$B")
echo "== repair a stale hardlinked $F with validate"; run repair validate
echo "  client file: $( [ "$(sha1sum < "$B")" = "$c0" ] && echo unchanged || echo CHANGED ), a/$F: $( [ "$(stat -c %i "$A/$F")" = "$i0" ] && echo 'same inode' || echo 'new inode')"
echo "  opens of a/$F for writing: $(grep -E "openat\(.*$A/$F\", O_(WRONLY|RDWR)" "$W/repair.strace" | wc -l), renames touching it:"
grep -E "rename(at2?)?\(.*$F" "$W/repair.strace" | grep -o '"[^"]*"' | sed "s|$A|a|; s|$W|W|g" | paste - - | sed 's/^/    /'
