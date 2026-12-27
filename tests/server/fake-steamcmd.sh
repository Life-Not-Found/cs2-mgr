#!/usr/bin/env bash
# Stand-in for SteamCMD, for tests only. Understands Valve's argument form:
#   +@ShutdownOnFailedCommand 1 +@NoPromptForPassword 1 +force_install_dir DIR +login anonymous +app_update 730 [validate] +quit
# Like the nixpkgs wrapper it changes directory first, so nothing may depend on a relative path.
# FAKE_FIRST_FAIL=1 makes the first run exit 7 without installing, like a self-updating first run.
cd /
dir=""; login=""; upd=""; args=("$@"); i=0
while [ $i -lt ${#args[@]} ]; do
  case "${args[$i]}" in +force_install_dir) dir="${args[$((i+1))]}";; +login) login="${args[$((i+1))]}";; +app_update) upd="${args[$((i+1))]}";; esac
  i=$((i+1))
done
echo "Redirecting stderr to '/tmp/fake/logs/stderr.txt'"
echo "[  0%] Checking for available updates..."
for l in "[----] Downloading update (0 of 41,429 KB)..." "[  0%] Downloading update (0 of 41,429 KB)..." "[  0%] Downloading update (0 of 41,429 KB)..." "[  3%] Downloading update (3,428 of 41,429 KB)..." "[  8%] Downloading update (5,511 of 41,429 KB)..." "[ 13%] Downloading update (7,816 of 41,429 KB)..." "[ 50%] Downloading update (22,239 of 41,429 KB)..." "[ 99%] Downloading update (41,429 of 41,429 KB)..." "[100%] Download complete." "[----] Extracting package..." "[----] Extracting package..." "[----] Extracting package..." "[----] Installing update..." "[----] Installing update..." "[----] Cleaning up..." "[----] Update complete, launching Steamcmd..."; do echo "$l"; sleep 0.02; done
if [ -n "$FAKE_FIRST_FAIL" ] && [ ! -e "${FAKE_MARKER:-/tmp/fake-first-run-marker}" ]; then
  touch "${FAKE_MARKER:-/tmp/fake-first-run-marker}"; echo "Failed to load script file 'install.txt'"; exit 7
fi
[ -n "$dir" ] || { echo "ERROR: no +force_install_dir"; exit 1; }
case "$dir" in /*) ;; *) echo "ERROR: force_install_dir must be absolute"; exit 1;; esac
[ "$login" = anonymous ] || { echo "ERROR: expected anonymous login"; exit 1; }
[ "$upd" = 730 ] || { echo "ERROR: expected app 730"; exit 1; }
echo "SteamCMD HOME=$HOME"
echo "Logging in user 'anonymous' to Steam Public...OK"
for p in 5.00 25.50 50.00 50.40 75.25 99.90; do
  printf "Update state (0x61) downloading, progress: %s (123 / 456)\r" "$p"; sleep 0.15
done
printf "Update state (0x5) verifying install, progress: 100.00 (456 / 456)\n"
mkdir -p "$dir/game/bin/linuxsteamrt64"
# With $FAKE_PATCH_FILE, the "installed" version is whatever that file says (for the update-before-start test).
if [ -n "$FAKE_PATCH_FILE" ]; then mkdir -p "$dir/game/csgo"; printf 'ClientVersion=1\nPatchVersion=%s\n' "$(cat "$FAKE_PATCH_FILE")" > "$dir/game/csgo/steam.inf"; fi
cat > "$dir/game/cs2.sh" <<'SRV'
#!/usr/bin/env bash
echo "FAKE-CS2 args: $*"
echo "cwd: $(pwd)"
echo "FAKE_MARK=${FAKE_MARK:-unset}"
echo "server HOME=$HOME"
[ -n "$FAKE_STUBBORN" ] && trap '' TERM
sleep 600 & echo "child sleeper $!"
echo "Server started"
echo "Gameserver logged on to Steam, assigned identity steamid:1"
echo "SV:  ServerSteamID=[A:1:123456:789] (90000000000000001)."
alias=casual; prev=""; for a in "$@"; do [ "$prev" = +game_alias ] && alias=$a; prev=$a; done; old=$alias
case " $* " in *" +game_type 0 +game_mode 6 "*) alias=rush; old=rush;; esac
# $FAKE_WAKE appearing: a player joins the hibernating server.
if [ -n "$FAKE_WAKE" ]; then
  ( while :; do [ -e "$FAKE_WAKE" ] && { rm -f "$FAKE_WAKE"; echo "Server waking up from hibernation"; }; sleep 0.2; done ) &
fi
while IFS= read -r line; do
  echo "got: $line"
  if [ "$line" = cvarlist ]; then
    echo "cvar list"; echo "--------------"
    echo "cvarlist                                           : cmd              : release                          : Show the list of convars/concommands."
    echo "bot_quota                                          : 0                : sv, rep                          : Determines the total number of bots in the game."
    echo "mp_roundtime                                       : 5                : sv, nf, rep, release             : How many minutes each round takes."
    echo "mp_roundtime_defuse                                : 0                : sv, nf, rep, release             : How many minutes each round of Bomb Defuse takes."
    echo "status                                             : cmd              : sv                               : Display map and connection status."
    echo "--------------"; echo "5 total convars/concommands"
  fi
  if [ "$line" = differences ]; then
    echo "name                      value    default  flags                  help text"
    echo "_________________________ ________ ________ ______________________ __________"
    echo "sv_infinite_ammo          1        0        game replicated        Players have infinite ammo"
    echo "sv_cheats                 1        0        game notify replicated"
    echo "mp_respawn_on_death_ct    1        0        game"
    echo "sv_gravity                400      800      game replicated        World gravity."
  fi
  # A map change runs the mode's cfg; with $FAKE_STUCK present, once in the old mode (like leaving a Workshop map).
  case "$line" in
    "game_alias "*) alias=${line#game_alias }; [ "$alias" = rush ] && alias=competitive ;;   # CS2 has no such alias
    "game_mode 6") alias=rush ;;
    changelevel*|host_workshop_map*)
      run=$alias; if [ -n "$FAKE_STUCK" ] && [ -e "$FAKE_STUCK" ]; then rm -f "$FAKE_STUCK"; run=$old; fi
      case "$line" in changelevel*) m=${line#changelevel }; echo "Host activate: Changelevel ($m)";; esac
      old=$run; [ "$run" = wingman ] && run=competitive2v2   # the name CS2 gives Wingman's; Rush has no _server.cfg
      echo "execing gamemode_$run.cfg"; [ "$run" = rush ] || echo "execing gamemode_${run}_server.cfg" ;;
  esac
  [ "$line" = "echo sleep" ] && echo "Server is hibernating"   # the last player left
  if [ "$line" = quit ]; then
    if [ -n "$FAKE_STUBBORN" ]; then echo "ignoring quit"; else echo bye; exit 0; fi
  fi
done
# Like CS2, $FAKE_KEEP keeps running when stdin closes (the manager was killed).
[ -n "$FAKE_KEEP" ] && while :; do sleep 1; done
SRV
chmod +x "$dir/game/cs2.sh"; touch "$dir/game/bin/linuxsteamrt64/cs2"
echo "Success! App '730' fully installed."
