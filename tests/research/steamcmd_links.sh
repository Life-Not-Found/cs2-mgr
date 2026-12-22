#!/usr/bin/env bash
# Does SteamCMD write through hardlinks? Dummy data only: app 1007 (Steamworks SDK Redist, anonymous, ~40 MB).
#   bash tests/research/steamcmd_links.sh            (needs steamcmd on PATH; strace optional)
# "a" is the install SteamCMD manages, "b" is a stand-in for the CS2 client: every file of "a" hardlinked.
# After each step it reports, per file of "a": inode kept or replaced, and whether "b" (the client) changed.
# Writes under $W (default ~/.cache/cs2m-research; not /tmp: the nixpkgs steamcmd runs with its own /tmp).
set -u
export LC_ALL=C
W=${W:-$HOME/.cache/cs2m-research}
APP=${APP:-1007}
A=$W/a; B=$W/b; L=$W/logs
mkdir -p "$W/home" "$L"
export HOME=$W/home

steam() {  # steam <log name> <steamcmd args...>
  local n=$1; shift
  if command -v strace >/dev/null && [ -z "${NO_STRACE:-}" ]; then
    strace -f -qq -e trace=openat,rename,renameat,renameat2,link,linkat,unlink,unlinkat,ftruncate,fallocate \
      -o "$L/$n.strace" steamcmd +force_install_dir "$A" +login anonymous "$@" +quit > "$L/$n.out" 2>&1
  else
    steamcmd +force_install_dir "$A" +login anonymous "$@" +quit > "$L/$n.out" 2>&1
  fi
  echo "  steamcmd exit $?: $(grep -E "Success|Error|ERROR|fully installed|already up to date" "$L/$n.out" | tail -1)"
}
# snapshot: "<path> <inode> <links> <sha1>" for every file under a dir (steamapps left out)
snap() { (cd "$1" && find . -type f ! -path './steamapps/*' -printf '%p %i %n\n' | sort | while read -r p i n; do
  echo "$p $i $n $(sha1sum < "$p" | cut -c1-12)"; done); }
report() {  # report <before-a> <before-b>
  local na nb; na=$(mktemp); nb=$(mktemp); snap "$A" > "$na"; snap "$B" > "$nb"
  echo "  a: $(join "$1" "$na" | awk '$2!=$5{r++} $4!=$7{c++} END{printf "%d files, %d new inode, %d content changed", NR, r, c}')"
  echo "  b: $(join "$2" "$nb" | awk '$2!=$5{r++} $4!=$7{c++} END{printf "%d files, %d new inode, %d content changed", NR, r, c}')"
  echo "  still shared a<->b: $(join "$na" "$nb" | awk '$2==$5{s++} END{print s+0}') files"
  rm -f "$na" "$nb"
}
relink() { rm -rf "$B"; cp -al "$A" "$B"; rm -rf "$B/steamapps"; }
shared_with_b() { [ "$(stat -c %i "$A/$1")" = "$(stat -c %i "$B/$1")" ] && echo yes || echo no; }

echo "== 0. install app $APP into a"
rm -rf "$A" "$B"; steam install +app_update "$APP" validate
big=$(cd "$A" && find . -type f ! -path './steamapps/*' -printf '%s %p\n' | sort -n | tail -1 | cut -d' ' -f2)
echo "  biggest file: $big ($(stat -c %s "$A/$big") bytes)"
relink

step() { echo "== $1"; snap "$A" > "$W/a.before"; snap "$B" > "$W/b.before"; }

step "1. app_update, nothing to do"; steam noop +app_update "$APP"; report "$W/a.before" "$W/b.before"
step "2. app_update validate, all intact"; steam validate-ok +app_update "$APP" validate; report "$W/a.before" "$W/b.before"

step "3. repair: 4 bytes of $big changed in place (through the link: client file damaged too), then validate"
printf 'XXXX' | dd of="$A/$big" bs=1 seek=4096 conv=notrunc status=none
snap "$A" > "$W/a.before"; snap "$B" > "$W/b.before"
steam repair +app_update "$APP" validate; report "$W/a.before" "$W/b.before"
echo "  $big: a and b share an inode after repair: $(shared_with_b "$big")"
# relink for the next steps
relink

step "4. one file missing from a, app_update validate"; rm "$A/$big"; steam missing +app_update "$APP" validate; report "$W/a.before" "$W/b.before"
relink

step "5. no appmanifest, app_update (no validate)"; rm -f "$A/steamapps/appmanifest_$APP.acf"; steam nomanifest +app_update "$APP"; report "$W/a.before" "$W/b.before"
step "6. no appmanifest, app_update validate"; rm -f "$A/steamapps/appmanifest_$APP.acf"; steam nomanifest-v +app_update "$APP" validate; report "$W/a.before" "$W/b.before"

step "7. older file content (a different file put in place by rename, as a stale client copy would be), app_update validate"
cp "$A/$big" "$W/old"; printf 'OLDVERSION' | dd of="$W/old" bs=1 seek=8192 conv=notrunc status=none
rm "$B/$big"; ln "$W/old" "$B/$big"; mv -f "$W/old" "$A/$big"   # a and b share the "old" file
snap "$A" > "$W/a.before"; snap "$B" > "$W/b.before"
steam stale +app_update "$APP" validate; report "$W/a.before" "$W/b.before"

step "8. stale file again, no appmanifest, app_update without validate"
cp "$A/$big" "$W/old"; printf 'OLDVERSION' | dd of="$W/old" bs=1 seek=8192 conv=notrunc status=none
rm "$B/$big"; ln "$W/old" "$B/$big"; mv -f "$W/old" "$A/$big"; rm -f "$A/steamapps/appmanifest_$APP.acf"
snap "$A" > "$W/a.before"; snap "$B" > "$W/b.before"
steam stale-nomanifest +app_update "$APP"; report "$W/a.before" "$W/b.before"

echo "== strace: how files under a were written (renames into a, opens of existing a files for writing)"
for f in "$L"/*.strace; do
  [ -f "$f" ] || continue
  r=$(grep -cE 'rename(at2?)?\(.*'"$A" "$f"); w=$(grep -E 'openat\(.*'"$A"'/[^"]*", O_(WRONLY|RDWR)' "$f" | grep -vc O_CREAT)
  c=$(grep -E 'openat\(.*'"$A"'/[^"]*", O_(WRONLY|RDWR)' "$f" | grep -c O_CREAT)
  echo "  $(basename "$f" .strace): renames into a: $r, opens for writing: $w without O_CREAT, $c with O_CREAT"
done
