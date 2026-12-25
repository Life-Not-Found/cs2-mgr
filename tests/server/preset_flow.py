#!/usr/bin/env python3
"""Presets and gamemodes end to end, with the fake SteamCMD and fake server. Run from the repo root:
   python3 tests/server/preset_flow.py target/debug/cs2-manager"""
import json, os, subprocess, sys, time, urllib.request, urllib.error, tempfile, shutil
BIN = os.path.abspath(sys.argv[1]); HERE = os.path.dirname(os.path.abspath(__file__)); FAKE = os.path.join(HERE, "fake-steamcmd.sh")
BASE_PATH = ":".join(dict.fromkeys([os.path.dirname(shutil.which(c)) for c in ("bash", "mkdir")] + ["/usr/bin", "/bin"]))  # NixOS has no /bin/bash
fails = 0

def ok(c, m):
    global fails
    print(("ok   " if c else "FAIL ") + m)
    if not c: fails += 1

def call(method, path, body=None):
    r = urllib.request.Request(BASE + path, method=method, data=None if body is None else json.dumps(body).encode(), headers={"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(r) as x: return x.status, json.loads(x.read() or b"null")
    except urllib.error.HTTPError as e:
        t = e.read()
        try: return e.code, json.loads(t)
        except Exception: return e.code, t.decode()

def wait(pred, secs, what):
    end = time.time() + secs
    while time.time() < end:
        try:
            v = pred()
            if v: return v
        except urllib.error.URLError: pass
        time.sleep(0.1)
    ok(False, "timed out: " + what)

def log_text(): return "\n".join(l["text"] for l in call("GET", "/api/server/log?since=0")[1]["lines"])
def last_args(): return [l for l in log_text().splitlines() if l.startswith("FAKE-CS2 args:")][-1]

work = tempfile.mkdtemp(prefix="cs2m-preset-"); data = os.path.join(work, "data"); inst = os.path.join(work, "inst")
os.makedirs(os.path.join(data, "modes", "aim"))
open(os.path.join(data, "modes", "aim", "mode.toml"), "w").write('id = "aim"\nname = "Aim"\n[settings.hs]\nlabel = "Headshots only"\ntype = "bool"\ndefault = true\napply = "live"\n[cvars]\nmp_damage_headshot_only = "{hs}"\n[launch]\ngame_alias = "deathmatch"\nmap = "aim_map"\n')
os.makedirs(os.path.join(data, "modes", "broken"))
open(os.path.join(data, "modes", "broken", "mode.toml"), "w").write('id = "broken"\nname = "Broken"\n[cvars]\nx = "1; quit"\n[launch]\ngame_alias = "casual"\nmap = "de_dust2"\n')
json.dump({"map": "de_ancient"}, open(os.path.join(data, "server.json"), "w"))   # a profile from before presets
PORT = 7961; BASE = f"http://127.0.0.1:{PORT}"
stuck = os.path.join(work, "stuck-mode")
wake = os.path.join(work, "wake")
proc = subprocess.Popen([BIN, "--data-dir", data, "--bind", f"127.0.0.1:{PORT}"], cwd=work, env=dict(os.environ, FAKE_STUCK=stuck, FAKE_WAKE=wake, CS2M_NEED_GB="0", CS2M_DISTRO="arch", PATH=BASE_PATH), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
cfgdir = os.path.join(inst, "game", "csgo", "cfg")
try:
    wait(lambda: call("GET", "/api/health")[0] == 200, 5, "daemon up")
    # ---- gamemodes
    m = call("GET", "/api/modes")[1]
    ids = [x["id"] for x in m["modes"]]
    ok(ids == ["practice", "competitive", "casual", "surf", "kz", "prophunt", "versus", "aim"], "built-in modes plus the user's folder mode: " + ", ".join(ids))
    ok(len(m["errors"]) == 1 and "broken" in m["errors"][0], "a broken user mode is reported, not loaded: " + (m["errors"] or [""])[0][-70:])
    surf = next(x for x in m["modes"] if x["id"] == "surf")
    ok([s["id"] for s in surf["settings"]] == ["map", "difficulty", "autobhop", "sharptimer", "st_timer", "st_speed", "st_keys", "st_sync", "st_mapinfo", "max_players"] and surf["settings"][9]["apply"] == "restart" and surf["settings"][3]["apply"] == "live", "settings keep file order; launch settings are marked restart (SharpTimer switches live)")

    # ---- starter presets, Practice takes the old profile's map
    p = call("GET", "/api/presets")[1]
    ok([x["id"] for x in p["presets"]] == ["practice", "competitive", "surf", "kz", "prophunt", "versus"] and p["active"] == "", "starter presets, none active")
    ok([m["map"] for m in p["presets"][0]["playlist"]["maps"]] == ["de_ancient"] and p["presets"][0]["values"]["map"] == "", "Practice starts on the map the profile already had")

    # ---- create, with checks
    ok(call("POST", "/api/presets", {"name": "", "mode": "surf"})[0] == 400, "empty name rejected")
    ok(call("POST", "/api/presets", {"name": "X", "mode": "nope"})[0] == 400, "unknown mode rejected")
    code, r = call("POST", "/api/presets", {"name": "X", "mode": "surf", "values": {"difficulty": 7}})
    ok(code == 400 and "Difficulty" in r["error"], "bad value rejected, naming the setting: " + str(r.get("error")))
    code, r = call("POST", "/api/presets", {"name": "Surf fun", "mode": "surf", "values": {"difficulty": 800, "map": "3070321829"}})
    ok(code == 201 or code == 200, "preset created")
    ok(r["preset"]["id"] == "surf-fun" and r["preset"]["values"]["autobhop"] is False, "id from the name, defaults filled in")

    # ---- install, then launch Practice
    call("PUT", "/api/server/config", {"installDir": inst, "steamcmd": FAKE, "port": 27962})
    call("POST", "/api/server/install")
    wait(lambda: (lambda st: not st["installing"] and st["installed"])(call("GET", "/api/server")[1]), 30, "install")
    os.makedirs(cfgdir, exist_ok=True); open(os.path.join(cfgdir, "server.cfg"), "w").write('hostname "mine"\n')
    code, st = call("POST", "/api/presets/practice/launch")
    ok(code == 200 and st["running"] and st["config"]["activePreset"] == "practice", "Practice launched and active")
    wait(lambda: "Server started" in log_text(), 5, "server output")
    ok(last_args() == "FAKE-CS2 args: -dedicated -console -usercon -port 27962 -maxplayers 10 +game_alias competitive +map de_ancient +sv_lan 1 +sv_cheats 1", "launch line from the preset: " + last_args()[15:])
    active = open(os.path.join(cfgdir, "cs2m", "active.cfg")).read()
    ok(active.splitlines()[1] == 'sv_cheats "1"' and 'bot_quota "0"' in active and active.endswith("mp_warmup_end\n") and 'cs2m_endless_round "1"' in active and 'mp_ignore_round_win_conditions "1"' in active and 'cs2m_train_hits "5"' in active, "active.cfg: sv_cheats first, the mode's cvars, then commands")
    scfg = open(os.path.join(cfgdir, "server.cfg")).read()
    ok(scfg.startswith('hostname "mine"\n') and scfg.count("exec cs2m/active.cfg") == 1, "server.cfg keeps the user's lines and gets one managed exec block")
    ok("exec cs2m/active.cfg" in open(os.path.join(cfgdir, "gamemode_competitive_server.cfg")).read(), "gamemode_competitive_server.cfg execs it too (it runs after the gamemode's own cfg)")
    ok(st["session"]["presetName"] == "Practice" and st["session"]["map"] == "de_ancient", "status shows the running preset")

    # ---- change values while it runs
    code, r = call("PUT", "/api/presets/practice", {"values": {"bots": 3}})
    ok(code == 200 and r["running"] and r["applied"] and r["changes"]["live"] == ["bots"], "live change applied")
    wait(lambda: 'got: bot_quota "3"' in log_text(), 3, "live cvar")
    ok('got: bot_quota "3"' in log_text(), "the cvar reached the server console")
    ok('bot_quota "3"' in open(os.path.join(cfgdir, "cs2m", "active.cfg")).read(), "active.cfg updated, so the next map keeps it")
    code, r = call("PUT", "/api/presets/practice", {"values": {"map": "de_nuke"}})
    ok(r["changes"]["live"] == ["playlist"] and [m["map"] for m in r["preset"]["playlist"]["maps"]] == ["de_nuke", "de_ancient"], "a map sent the old way goes to the front of the map list")
    code, r = call("PUT", "/api/presets/practice", {"values": {"map": "de_nuke; quit"}})
    ok(code == 400, "unsafe value refused while running")
    ok(call("DELETE", "/api/presets/practice")[0] == 409, "cannot delete the running preset")

    # ---- surf without a map cannot launch; with a Workshop id it restarts into it
    call("PUT", "/api/presets/surf", {"playlist": {"maps": []}})   # the starter Surf has its own playlist
    code, r = call("POST", "/api/presets/surf/launch")
    ok(code == 400 and "empty" in r["error"] and call("GET", "/api/server")[1]["session"]["presetId"] == "practice", "Surf without a map is refused and Practice keeps running")
    code, st = call("POST", "/api/presets/surf-fun/launch")
    wait(lambda: "got: host_workshop_map 3070321829" in log_text(), 10, "surf start, then the Workshop map")
    ok(code == 200 and st["session"]["presetId"] == "surf-fun", "launching another preset restarts the server into it")
    ok("+game_alias casual +map " in last_args() and "host_workshop_map" not in last_args() and "-maxplayers 16" in last_args() and "+sv_cheats 0" in last_args(), "Workshop map launch line: " + last_args()[15:])
    ok("exec cs2m/active.cfg" in open(os.path.join(cfgdir, "gamemode_casual_server.cfg")).read(), "gamemode_casual_server.cfg hooked for the casual alias")
    ok('sv_airaccelerate "800"' in open(os.path.join(cfgdir, "cs2m", "active.cfg")).read(), "active.cfg replaced with the surf cvars")
    ok(st.get("launch") == "restart" and "needs 16 player slots" in log_text(), "Practice (10 slots) to Surf fun (16): a restart")

    # ---- a preset that fits the running server's slots switches live: no restart, players stay
    starts = log_text().count("FAKE-CS2 args:")
    code, st = call("POST", "/api/presets/competitive/launch")
    wait(lambda: "got: changelevel" in log_text(), 10, "live switch")
    t = log_text()
    ok(code == 200 and st.get("launch") == "switch" and st["session"]["presetId"] == "competitive", "Surf fun to Competitive switches live")
    ok(t.count("FAKE-CS2 args:") == starts and "got: differences" in t, "same server process; asked for the cvar defaults")
    ok('got: mp_respawn_on_death_ct "0"' in t and 'got: sv_cheats "0"' not in t, "what only surf set goes back to its default; what competitive sets is left to its cfg")
    ok('got: cs2m_no_warmup "0"' in t and "got: sv_hibernate_when_empty 0" in t, "the plugin stops ending warmups (plugin settings are not in differences); no sleeping during the change")
    wait(lambda: "got: sv_hibernate_when_empty 1" in log_text(), 10, "sleep back on")
    ok("got: sv_hibernate_when_empty 1" in log_text(), "sleeping back on once the players are in")
    open(wake, "w").close()
    wait(lambda: "got: exec gamemode_competitive_server.cfg" in log_text(), 10, "wake")
    t = log_text()
    ok("applying the gamemode's settings again" in t and t.index("got: exec server.cfg") < t.index("got: exec gamemode_competitive.cfg") < t.index("got: exec gamemode_competitive_server.cfg"), "waking from hibernation runs server.cfg and the mode's cfgs again")
    m = call("GET", "/api/server/playlist")[1]["map"]
    ok(f"got: changelevel {m}" in t and t.index("got: game_type 0") < t.index("got: game_mode 1") < t.index(f"got: changelevel {m}"), "game_type 0, game_mode 1 (competitive), then a map change to " + m)
    ok("exec cs2m/active.cfg" in open(os.path.join(cfgdir, "gamemode_competitive_server.cfg")).read() and "sv_airaccelerate" not in open(os.path.join(cfgdir, "cs2m", "active.cfg")).read(), "config files rewritten for competitive")
    ok('mp_respawn_on_death_ct "0"' in open(os.path.join(cfgdir, "cs2m", "resets.cfg")).read() and 'mp_respawn_on_death_ct' not in open(os.path.join(cfgdir, "cs2m", "active.cfg")).read(), "the reset goes into resets.cfg (leaving a Workshop map puts old values back), not active.cfg")
    ok("exec cs2m/resets.cfg\nexec cs2m/active.cfg" in open(os.path.join(cfgdir, "server.cfg")).read() and "resets.cfg" not in open(os.path.join(cfgdir, "gamemode_competitive_server.cfg")).read(), "server.cfg runs resets.cfg (before the game mode's cfg); gamemode_competitive_server.cfg does not")
    ok("loading it again" not in t, "the map loaded in the new mode: no second load")
    # leaving a Workshop map the real server kept the old mode once: the manager sees the wrong gamemode cfg and reloads
    open(stuck, "w").close()
    code, st = call("POST", "/api/presets/surf-fun/launch"); wait(lambda: log_text().count("got: host_workshop_map 3070321829") >= 3, 10, "mode retry")
    t = log_text()
    ok(st.get("launch") == "switch" and "loading it again as casual" in t and "got: say Switching game mode" in t and t.count("got: host_workshop_map 3070321829") == 3 and not os.path.exists(stuck), "wrong gamemode cfg after the change: mode sent again and the map loaded once more")
    call("POST", "/api/presets/competitive/launch"); wait(lambda: log_text().count("got: changelevel") >= 2, 10, "back to competitive")
    code, st = call("POST", "/api/presets/competitive/launch"); wait(lambda: log_text().count("FAKE-CS2 args:") > starts, 10, "restart same preset")
    ok(st.get("launch") == "restart", "launching the running preset restarts it")
    call("POST", "/api/server/stop")
    call("POST", "/api/presets/surf-fun/launch")   # leave Surf fun active for the checks below
    wait(lambda: call("GET", "/api/server")[1]["running"], 5, "surf again")
    call("POST", "/api/server/stop")

    # ---- rules edited under a running gamemode: live values at once, the game type with the next map, slots at a restart
    D = lambda **k: {**{"name": "Mine", "gameAlias": "casual", "maxPlayers": 10, "settings": {"sv_gravity": 700, "mp_friendlyfire": True}, "commands": [], "playlist": {"maps": [{"map": "de_dust2"}]}}, **k}
    code, r = call("POST", "/api/modes", D()); mid = r["id"]
    code, r = call("POST", "/api/presets", {"name": "Mine", "mode": mid}); gid = r["preset"]["id"]
    code, r = call("POST", "/api/presets", {"name": "Mine too", "mode": mid, "values": {"sv_gravity": 650}}); g2 = r["preset"]["id"]
    call("POST", f"/api/presets/{gid}/launch"); wait(lambda: "+game_alias casual +map de_dust2" in last_args(), 5, "own rules start")
    starts = log_text().count("FAKE-CS2 args:")
    code, r = call("PUT", f"/api/modes/{mid}", D(gameAlias="deathmatch", settings={"sv_gravity": 500, "mp_friendlyfire": True, "mp_freezetime": 3}, commands=["mp_warmup_end"], playlist={"maps": [{"map": "de_dust2"}, {"map": "de_nuke"}]}))
    ok(code == 200 and r["running"] and set(r["changes"]["live"]) == {"sv_gravity", "mp_freezetime", "commands", "playlist"} and r["changes"]["map"] == ["game_alias"], "a rules edit reaches the running gamemode: " + json.dumps(r.get("changes")))
    wait(lambda: 'got: sv_gravity "500"' in log_text() and 'got: mp_freezetime "3"' in log_text(), 3, "rules live")
    ok('got: mp_freezetime "3"' in log_text() and "got: game_alias deathmatch" not in log_text(), "new and changed values are sent; the game type is not switched under the running map")
    vals = {p["id"]: (p["values"]["sv_gravity"], len(p["playlist"]["maps"])) for p in r["presets"]["presets"] if p["mode"] == mid}
    ok(vals[gid] == (500, 2) and vals[g2][0] == 650, "gamemodes on the rules follow the new defaults and maps; an own value stays: " + str(vals))
    ok([m["map"] for m in call("GET", "/api/server/playlist")[1]["maps"]] == ["de_dust2", "de_nuke"], "a map added to the rules is in the queue")
    ok(r["waiting"] == [{"label": "Game type", "restart": False}], "the game type waits for the next map")
    call("POST", "/api/server/map", {})
    wait(lambda: "got: changelevel de_nuke" in log_text(), 5, "next map")
    t = log_text()
    ok("got: game_alias deathmatch" in t and t.index("got: game_alias deathmatch") < t.rindex("got: changelevel de_nuke"), "the next map change sets the game type first")
    ok("exec cs2m/active.cfg" in open(os.path.join(cfgdir, "gamemode_deathmatch_server.cfg")).read() and call("GET", "/api/server")[1]["session"]["waiting"] == [], "its cfg is hooked, nothing waits any more")
    code, r = call("PUT", f"/api/modes/{mid}", D(gameAlias="deathmatch", maxPlayers=20, settings={"sv_gravity": 500, "mp_friendlyfire": True, "mp_freezetime": 3}, commands=["mp_warmup_end"], playlist={"maps": [{"map": "de_dust2"}, {"map": "de_nuke"}]}))
    ok(r["changes"]["restart"] == ["max_players"] and r["changes"]["live"] == [], "more player slots need a restart: " + json.dumps(r["changes"]))
    code, r = call("PUT", f"/api/presets/{gid}", {"mode": "competitive"})
    ok(code == 200 and r["running"] and "game_alias" in r["changes"]["map"] and log_text().count("FAKE-CS2 args:") == starts, "other rules under a running gamemode: no restart, the game type waits for the next map")
    call("POST", "/api/server/stop")
    call("DELETE", f"/api/presets/{gid}"); call("DELETE", f"/api/presets/{g2}"); call("DELETE", f"/api/modes/{mid}")
    call("POST", "/api/presets/surf-fun/launch"); wait(lambda: call("GET", "/api/server")[1]["running"], 5, "surf once more")
    call("POST", "/api/server/stop")

    # ---- plain Start uses the active preset; user modes work like built-ins
    call("POST", "/api/server/start"); wait(lambda: log_text().count("Gamemode Surf fun") >= 2, 5, "start with active")
    ok(log_text().count("Gamemode Surf fun") >= 2, "Start uses the active preset")
    call("POST", "/api/server/stop")
    code, r = call("POST", "/api/presets", {"name": "Aim", "mode": "aim"})
    code, st = call("POST", f"/api/presets/{r['preset']['id']}/launch"); wait(lambda: "aim_map" in last_args(), 5, "aim")
    ok("+game_alias deathmatch +map aim_map" in last_args() and "+sv_cheats" not in last_args(), "a user mode launches; no sv_cheats when the mode does not set it")
    call("POST", "/api/server/stop")
    ok(call("DELETE", "/api/presets/aim")[0] == 200 and call("GET", "/api/presets")[1]["active"] == "", "deleting the active preset clears it")
    ok([x["id"] for x in json.load(open(os.path.join(data, "presets.json")))] == ["practice", "competitive", "surf", "kz", "prophunt", "versus", "surf-fun"], "presets.json on disk")

    # ---- without a preset, the old profile settings still drive the launch, and the old cvars are gone
    call("POST", "/api/server/start"); wait(lambda: "de_ancient" in last_args(), 5, "legacy start")
    ok("+game_alias competitive +map de_ancient +sv_lan 1 +sv_cheats 1" in last_args(), "no active preset: launch from the profile, as before presets")
    ok("airaccelerate" not in open(os.path.join(cfgdir, "cs2m", "active.cfg")).read(), "and active.cfg no longer carries a preset's cvars")
    call("POST", "/api/server/stop")
finally:
    proc.terminate(); proc.wait(5)
shutil.rmtree(work, ignore_errors=True)
print("\nFAILED" if fails else "\nall passed"); sys.exit(1 if fails else 0)
