#!/usr/bin/env bash
# Does SteamCMD write through symlinks? Dummy data only: app 1007 (Steamworks SDK Redist, anonymous, ~40 MB).
#   bash tests/research/steamcmd_symlinks.sh      (steamcmd on PATH; strace optional)
# "c" stands in for the CS2 client (real files). "a" is the install SteamCMD manages: every file a symlink into "c".
# After each step: did any file of "c" change (content, inode, mtime), and how many entries of "a" are still symlinks.
set -u
export LC_ALL=C
W=${W:-$HOME/.cache/cs2m-research}/sym; APP=${APP:-1007}
A=$W/a; C=$W/c; L=$W/logs
mkdir -p "$W/../home" "$L"; export HOME=$(cd "$W/.." && pwd)/home
steam() { local n=$1; shift
  if command -v strace >/dev/null; then
    strace -f -qq -e trace=openat,rename,renameat,renameat2,unlink,unlinkat,symlink,symlinkat -o "$L/$n.strace" steamcmd +force_install_dir "$A" +login anonymous "$@" +quit > "$L/$n.out" 2>&1
  else steamcmd +force_install_dir "$A" +login anonymous "$@" +quit > "$L/$n.out" 2>&1; fi
  echo "  steamcmd exit $?: $(tr -d '\r' < "$L/$n.out" | grep -aE "Success|Error|ERROR" | tail -1)"; }
snapc() { (cd "$C" && find . -type f -printf '%p %i %T@ ' -exec sh -c 'sha1sum < "$1" | cut -c1-12' _ {} \; | sort); }
links() { (cd "$A" && find . ! -path './steamapps*' -type l | wc -l); }
real() { (cd "$A" && find . ! -path './steamapps*' -type f | wc -l); }
mklinks() {  # replace every file of a (outside steamapps) by a symlink to the same path in c
  rm -rf "$C"; mkdir -p "$C"; (cd "$A" && find . -type f ! -path './steamapps/*' -print0) | while IFS= read -r -d '' f; do
    mkdir -p "$C/$(dirname "$f")"; mv "$A/$f" "$C/$f"; ln -s "$C/$f" "$A/$f"; done; }
check() { snapc > "$W/c.after"; d=$(diff "$W/c.before" "$W/c.after" | grep -c '^>'); echo "  client: $([ "$d" = 0 ] && echo unchanged || echo "$d FILES CHANGED")   a: $(links) symlinks, $(real) real files"; }
step() { echo "== $1"; snapc > "$W/c.before"; }

echo "== 0. install app $APP into a, then make a's files symlinks into c"
rm -rf "$A" "$C"; steam install +app_update "$APP" validate; mklinks
big=$(cd "$C" && find . -type f -printf '%s %p\n' | sort -n | tail -1 | cut -d' ' -f2); echo "  file under test: $big ($(links) symlinks)"
step "1. app_update, nothing to do"; steam noop +app_update "$APP"; check
step "2. app_update validate, all intact"; steam valid +app_update "$APP" validate; check
step "3. client copy stale (older content), app_update validate"
printf 'STALE' | dd of="$C/$big" bs=1 seek=8192 conv=notrunc status=none; snapc > "$W/c.before"
steam stale +app_update "$APP" validate; check
echo "  a/$big is now: $([ -L "$A/$big" ] && echo "still a symlink" || echo "a real file")"
step "4. no appmanifest, app_update (no validate)"; rm -f "$A/steamapps/appmanifest_$APP.acf"; steam nomanifest +app_update "$APP"; check
step "5. symlink removed (missing file), app_update validate"; f2=$(cd "$A" && find . ! -path './steamapps*' -type l | head -1); rm "$A/$f2"; steam missing +app_update "$APP" validate; check
echo "  $f2 is now: $([ -L "$A/$f2" ] && echo symlink || echo "a real file")"
step "6. stale client file again (rebuilt links), killed at 1-6 s into validate"
rm -rf "$A"; steam reinstall +app_update "$APP" validate; mklinks; printf 'STALE' | dd of="$C/$big" bs=1 seek=8192 conv=notrunc status=none
for t in 4.2 4.5 4.8 5.1; do snapc > "$W/c.before"
  { steamcmd +force_install_dir "$A" +login anonymous +app_update "$APP" validate +quit > "$L/int.out" 2>&1 & sleep $t; pkill -KILL -f "force_install_dir $A"; wait 2>/dev/null; } 2>/dev/null; {
  echo -n "  killed at ${t}s:"; check; }
done
echo "== strace: writes that went to c (through a symlink) and how a's entries were replaced"
for f in "$L"/*.strace; do
  w=$(grep -E "openat\(.*\"$C/[^\"]*\", O_(WRONLY|RDWR)" "$f" | wc -l)
  echo "  $(basename "$f" .strace): opens of c for writing: $w, renames into a: $(grep -cE "rename(at2?)?\(.*\"$A/[^\"]*\"\) = 0" "$f")"
done
