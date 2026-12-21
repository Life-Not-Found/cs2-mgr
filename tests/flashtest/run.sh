c(){ curl -s -o /dev/null -XPOST localhost:7878/api/server/command -H 'content-type: application/json' -d "{\"cmd\":\"$1\"}"; sleep ${2:-0.5}; }
if [ "$1" = restart ]; then
  curl -s -XPOST localhost:7878/api/server/stop -o /dev/null; for i in $(seq 40); do sleep 1; [ "$(curl -s localhost:7878/api/server | jq .running)" = false ] && break; done
  curl -s -XPOST localhost:7878/api/server/start -o /dev/null; for i in $(seq 60); do sleep 2; curl -s "localhost:7878/api/server/log?since=0" | jq -r '.lines[].text' | grep -q "Finished loading plugin FlashTest" && break; done; sleep 8
  c "sv_hibernate_when_empty 0" 2; c "sv_cheats 1"; c "bot_join_after_player 0"; c "mp_autoteambalance 0"; c "mp_limitteams 0"; c "bot_quota_mode normal"; c "bot_quota 9" 8
  c "bot_stop 1"; c "bot_dont_shoot 1"; c "mp_ignore_round_win_conditions 1"; c "mp_warmup_pausetimer 1"
  shift
fi
c "$1" 1; c "$2" 4
