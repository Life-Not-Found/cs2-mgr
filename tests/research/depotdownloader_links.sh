#!/usr/bin/env bash
# DepotDownloader and hardlinks, dummy data only (app 1007), plus a tiny anonymous fetch from CS2 (app 730).
#   nix shell nixpkgs#depotdownloader -c bash tests/research/depotdownloader_links.sh
set -u
W=${W:-$HOME/.cache/cs2m-research}/dd; rm -rf "$W"; mkdir -p "$W"; cd "$W" || exit 1
dd_() { DepotDownloader "$@" > "$W/log" 2>&1; echo "  exit $?: $(grep -aE 'Total downloaded|Error|error|failed' "$W/log" | tail -1 | cut -c1-110)"; }

echo "== 1. app 1007 depot 1006 into a"
dd_ -app 1007 -depot 1006 -dir a
F=$(cd a && find . -type f ! -path './.DepotDownloader/*' -printf '%s %p\n' | sort -n | tail -1 | cut -d' ' -f2)
echo "  file under test: $F"

echo "== 2. a fresh folder whose $F is a hardlink to a stale copy held by 'client' (no DepotDownloader state yet), then download"
mkdir -p b; cp "a/$F" stale; printf 'STALE' | dd of=stale bs=1 seek=8192 conv=notrunc status=none
ln stale client; mkdir -p "b/$(dirname "$F")"; mv stale "b/$F"
c0=$(sha1sum < client); i0=$(stat -c %i client)
dd_ -app 1007 -depot 1006 -dir b
echo "  client file: $( [ "$(sha1sum < client)" = "$c0" ] && echo unchanged || echo 'CHANGED (written through the link)')," \
     "b/$F $( [ "$(stat -c %i "b/$F")" = "$i0" ] && echo 'same inode as client' || echo 'new inode')"

echo "== 3. same with -validate on a folder DepotDownloader already manages"
cp "a/$F" stale; printf 'STALE' | dd of=stale bs=1 seek=8192 conv=notrunc status=none
rm -f client; ln stale client; mv -f stale "a/$F"; c0=$(sha1sum < client); i0=$(stat -c %i client)
dd_ -app 1007 -depot 1006 -dir a -validate
echo "  client file: $( [ "$(sha1sum < client)" = "$c0" ] && echo unchanged || echo 'CHANGED (written through the link)')," \
     "a/$F $( [ "$(stat -c %i "a/$F")" = "$i0" ] && echo 'same inode as client' || echo 'new inode')"

echo "== 4. CS2 (app 730) anonymously: only game/csgo/gameinfo.gi from depot 2347770"
printf 'game/csgo/gameinfo.gi\n' > list.txt
dd_ -app 730 -depot 2347770 -filelist list.txt -dir cs2
find cs2 -type f ! -path '*/.DepotDownloader/*' -printf '  got %p (%s bytes)\n'
echo "== 5. the Linux binaries depot 2347773, file list with SHA-1 per file only (-manifest-only)"
dd_ -app 730 -depot 2347773 -manifest-only -dir cs2m
ls cs2m/*.txt 2>/dev/null | head -2
