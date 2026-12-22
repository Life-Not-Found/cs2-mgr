#!/usr/bin/env bash
# Kill SteamCMD at different moments of a repair and check the hardlinked "client" file never changes.
# Run tests/research/steamcmd_links.sh first (it leaves the install in $W/a).
#   bash tests/research/steamcmd_interrupt.sh
set -u
W=${W:-$HOME/.cache/cs2m-research}; A=$W/a; APP=${APP:-1007}; F=steamclient.so
export HOME=$W/home
for t in ${TIMES:-3 4 5 6 7 8 9 10}; do
  cp "$A/$F" "$W/stale"; printf 'STALE' | dd of="$W/stale" bs=1 seek=8192 conv=notrunc status=none
  rm -f "$W/client"; ln "$W/stale" "$W/client"; mv -f "$W/stale" "$A/$F"     # client and a share the stale file
  before=$(sha1sum < "$W/client"); ino=$(stat -c %i "$W/client")
  steamcmd +force_install_dir "$A" +login anonymous +app_update "$APP" validate +quit > "$W/logs/int$t.out" 2>&1 &
  sleep "$t"; pkill -KILL -f "force_install_dir $A" ; wait 2>/dev/null
  after=$(sha1sum < "$W/client")
  a=$( [ "$(stat -c %i "$A/$F" 2>/dev/null)" = "$ino" ] && echo "still the stale file" || { [ -f "$A/$F" ] && echo "new file" || echo "missing (moved to steamapps/temp)"; })
  echo "killed at ${t}s: client file $( [ "$before" = "$after" ] && echo unchanged || echo CHANGED ), a/$F: $a, last line: $(grep -aE 'Update state|Success|Error' "$W/logs/int$t.out" | tail -1 | tr -d '\r' | cut -c1-70)"
done
steamcmd +force_install_dir "$A" +login anonymous +app_update "$APP" validate +quit > "$W/logs/int-final.out" 2>&1
echo "after a full run: $(grep -a Success "$W/logs/int-final.out" | tail -1)"
