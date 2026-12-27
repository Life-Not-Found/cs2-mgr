#!/usr/bin/env python3
"""Presets and gamemodes end to end, with the fake SteamCMD and fake server. Run from the repo root:
   python3 tests/server/preset_flow.py target/debug/cs2-mgr"""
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
    ok(ids == ["blank", "practice", "competitive", "casual", "surf", "kz", "prophunt", "versus", "aim"], "built-in modes plus the user's folder mode: " + ", ".join(ids))
    ok(len(m["errors"]) == 1 and "broken" in m["errors"][0], "a broken user mode is reported, not loaded: " + (m["errors"] or [""])[0][-70:])
    own = {x["id"]: [s["id"] for s in x["settings"]] for x in m["modes"]}
    ok(len(own["prophunt"]) == 11 and own["aim"] == ["hs"] and not any(v for k, v in own.items() if k not in ("prophunt", "aim")), "only Prophunt and the user's mode have settings of their own")
    ok("mp_respawn_on_death_t" in m["series"] and [l[0] for l in next(x for x in m["modes"] if x["id"] == "prophunt")["locked"]] == ["game_alias", "mp_roundtime", "sv_disable_radar"], "what a series and Prophunt decide is listed")

    # ---- starter presets, Practice takes the old profile's map
    p = call("GET", "/api/presets")[1]
    ok([x["id"] for x in p["presets"]] == ["practice", "competitive", "surf", "kz", "prophunt", "versus"] and p["active"] == "", "starter presets, none active")
    ok([m["map"] for m in p["presets"][0]["playlist"]["maps"]] == ["de_ancient"] and p["presets"][0]["values"] == {}, "Practice starts on the map the profile already had")

    # ---- create, with checks
    ok(call("POST", "/api/presets", {"name": "", "mode": "surf"})[0] == 400, "empty name rejected")
    ok(call("POST", "/api/presets", {"name": "X", "mode": "nope"})[0] == 400, "unknown mode rejected")
    code, r = call("POST", "/api/presets", {"name": "X", "mode": "surf", "overrides": {"sv_airaccelerate": -7}})
    ok(code == 400 and "Air acceleration" in r["error"], "bad value rejected, naming the setting: " + str(r.get("error")))
    code, r = call("POST", "/api/presets", {"name": "X", "mode": "prophunt", "values": {"clones": 77}})
    ok(code == 400 and "Decoy" in r["error"], "so is a bad value of a starting point's own setting: " + str(r.get("error")))
    code, r = call("POST", "/api/presets", {"name": "Surf fun", "mode": "surf", "overrides": {"sv_airaccelerate": 800, "sv_accelerate": 10}, "playlist": {"maps": [{"map": "3070321829"}]}})
    ok(code == 200 and r["preset"]["id"] == "surf-fun" and r["preset"]["overrides"] == {"sv_airaccelerate": 800.0}, "preset created: id from the name; what Surf says anyway is not kept")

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
    ok(active.splitlines()[1] == 'sv_cheats "1"' and 'bot_quota "0"' in active and active.endswith("mp_warmup_end\n") and 'cs2m_endless_round "1"' in active and 'mp_ignore_round_win_conditions "1"' in active and 'cs2m_normal_movement "1"' in active, "active.cfg: sv_cheats first, the mode's cvars, then commands")
    scfg = open(os.path.join(cfgdir, "server.cfg")).read()
    ok(scfg.startswith('hostname "mine"\n') and scfg.count("exec cs2m/resets.cfg") == 1, "server.cfg keeps the user's lines and gets one managed exec block")
    ok("exec cs2m/active.cfg" in open(os.path.join(cfgdir, "gamemode_competitive_server.cfg")).read(), "gamemode_competitive_server.cfg execs it too (it runs after the gamemode's own cfg)")
    ok(st["session"]["presetName"] == "Practice" and st["session"]["map"] == "de_ancient", "status shows the running preset")

    # ---- change values while it runs
    code, r = call("PUT", "/api/presets/practice", {"overrides": dict(p["presets"][0]["overrides"], bot_quota=3)})
    ok(code == 200 and r["running"] and r["applied"] and r["changes"]["live"] == ["bot_quota"], "live change applied")
    wait(lambda: 'got: bot_quota "3"' in log_text(), 3, "live cvar")
    ok('got: bot_quota "3"' in log_text(), "the cvar reached the server console")
    ok('bot_quota "3"' in open(os.path.join(cfgdir, "cs2m", "active.cfg")).read(), "active.cfg updated, so the next map keeps it")
    code, r = call("PUT", "/api/presets/practice", {"playlist": {"maps": [{"map": "de_nuke; quit"}]}})
    ok(code == 400, "unsafe value refused while running")
    # ---- the server's own settings: live, in every gamemode, and back
    code, r = call("PUT", "/api/server/config", {"serverName": "My box", "password": "pw 1", "sleep": False})
    act = lambda: open(os.path.join(cfgdir, "cs2m", "active.cfg")).read()
    wait(lambda: 'got: sv_password "pw 1"' in log_text(), 3, "password live")
    ok(code == 200 and all(l in act() for l in ('hostname "My box"', 'sv_password "pw 1"', 'sv_hibernate_when_empty "0"')) and 'got: hostname "My box"' in log_text(), "name, password and sleep reach the running server and its cfg")
    ok(call("PUT", "/api/server/config", {"password": 'a";quit'})[0] == 400, "a password cannot leave its line")
    call("PUT", "/api/server/config", {"serverName": "", "password": "", "sleep": True})
    wait(lambda: 'got: sv_password ""' in log_text(), 3, "password off")
    ok('got: sv_password ""' in log_text() and "sv_password" not in act() and "sv_hibernate" not in act(), "taking the password off is live too")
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
    ok("game_type 0\ngame_mode 1\nexec cs2m/resets.cfg\nexec gamemode_competitive.cfg\nexec gamemode_competitive_server.cfg" in open(os.path.join(cfgdir, "server.cfg")).read() and "resets.cfg" not in open(os.path.join(cfgdir, "gamemode_competitive_server.cfg")).read(), "server.cfg sets the game type and runs resets.cfg before the game mode's cfg; gamemode_competitive_server.cfg does not")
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

    # ---- game type and slots changed under a running gamemode: the type with the next map, slots at a restart
    code, r = call("POST", "/api/presets", {"name": "Mine", "mode": "blank", "overrides": {"sv_gravity": 700}, "playlist": {"maps": [{"map": "de_dust2"}, {"map": "de_nuke"}]}}); gid = r["preset"]["id"]
    call("POST", f"/api/presets/{gid}/launch"); wait(lambda: "+game_alias casual +map de_dust2" in last_args(), 5, "blank start")
    starts = log_text().count("FAKE-CS2 args:")
    code, r = call("PUT", f"/api/presets/{gid}", {"gameAlias": "deathmatch", "overrides": {"sv_gravity": 500, "mp_freezetime": 3}, "commands": ["mp_warmup_end"]})
    ok(code == 200 and r["running"] and set(r["changes"]["live"]) == {"sv_gravity", "mp_freezetime", "commands"} and r["changes"]["map"] == ["game_alias"], "an edit of everything at once: " + json.dumps(r.get("changes")))
    wait(lambda: 'got: sv_gravity "500"' in log_text() and 'got: mp_freezetime "3"' in log_text(), 3, "live")
    ok('got: mp_freezetime "3"' in log_text() and "got: game_alias deathmatch" not in log_text(), "new and changed values are sent; the game type is not switched under the running map")
    ok(r["waiting"] == [{"label": "Game type", "restart": False}], "the game type waits for the next map")
    call("POST", "/api/server/map", {})
    wait(lambda: "got: changelevel de_nuke" in log_text(), 5, "next map")
    t = log_text()
    ok("got: game_alias deathmatch" in t and t.index("got: game_alias deathmatch") < t.rindex("got: changelevel de_nuke"), "the next map change sets the game type first")
    ok("exec cs2m/active.cfg" in open(os.path.join(cfgdir, "gamemode_deathmatch_server.cfg")).read() and call("GET", "/api/server")[1]["session"]["waiting"] == [], "its cfg is hooked, nothing waits any more")
    # Wingman's cfg has a name of its own, and Rush has no alias and no _server.cfg
    was = len(log_text()); call("PUT", f"/api/presets/{gid}", {"gameAlias": "wingman"}); call("POST", "/api/server/map", {"map": "de_dust2"})
    wait(lambda: "execing gamemode_competitive2v2_server.cfg" in log_text(), 5, "wingman"); time.sleep(2.5)
    ok(log_text()[was:].count("got: changelevel de_dust2") == 1 and "exec cs2m/active.cfg" in open(os.path.join(cfgdir, "gamemode_competitive2v2_server.cfg")).read(), "Wingman: one map load, and its own cfg runs the settings")
    call("PUT", f"/api/presets/{gid}", {"gameAlias": "rush"}); call("POST", "/api/server/map", {"map": "rush_001"})
    wait(lambda: "execing gamemode_rush.cfg" in log_text(), 5, "rush"); t = log_text()
    ok("got: game_alias rush" not in t and t.index("got: game_mode 6") < t.index("got: changelevel rush_001") and "game_mode 6\n" in open(os.path.join(cfgdir, "server.cfg")).read(), "Rush: set by type and mode")
    ok("exec cs2m/active.cfg" in open(os.path.join(cfgdir, "gamemode_rush_server.cfg")).read(), "with the settings in them")
    # A map with a game type of its own, in a gamemode of another
    ok(call("PUT", f"/api/presets/{gid}", {"gameAlias": "competitive", "playlist": {"maps": [{"map": "de_nuke@zombies"}]}})[0] == 400, "an unknown version of a map is refused")
    call("PUT", f"/api/presets/{gid}", {"gameAlias": "competitive", "playlist": {"maps": [{"map": "de_nuke"}, {"map": "de_inferno"}, {"map": "de_inferno@wingman"}, {"map": "rush_001"}]}})
    def after(m, cfg):
        was = len(log_text()); call("POST", "/api/server/map", {"map": m}); wait(lambda: f"execing {cfg}.cfg" in log_text()[was:], 5, m); time.sleep(1.5)
        t = log_text()[was:]; return t.count("got: changelevel " + m.split("@")[0] + "\n") == 1 and t.count("got: changelevel") == 1 and f"exec {cfg}_server.cfg" in open(os.path.join(cfgdir, "server.cfg")).read() and call("GET", "/api/server/playlist")[1]["map"] == m
    ok(after("de_nuke", "gamemode_competitive"), "the gamemode's type")
    ok(after("de_inferno@wingman", "gamemode_competitive2v2"), "Inferno (Wingman) loads de_inferno as Wingman, once, and is what is on")
    j = call("GET", "/api/server/playlist")[1]; ok(j["index"] == 2 and [m["label"] for m in j["maps"]][1:3] == ["de_inferno", "de_inferno (Wingman)"] and call("GET", "/api/server")[1]["session"]["mapTitle"] == "de_inferno (Wingman)", "named apart, for players too: " + str([m["label"] for m in j["maps"]]))
    ok(after("de_inferno", "gamemode_competitive"), "the full Inferno is another map")
    ok(after("rush_001", "gamemode_rush") and after("de_nuke", "gamemode_competitive"), "Complex is Rush by itself, and the next map is not")
    call("PUT", f"/api/presets/{gid}", {"gameAlias": "rush"})
    call("POST", "/api/server/stop"); wait(lambda: not call("GET", "/api/server")[1]["running"], 8, "stopped")
    call("PUT", f"/api/presets/{gid}", {"playlist": {"maps": [{"map": "rush_001"}, {"map": "de_nuke"}]}}); call("POST", f"/api/presets/{gid}/launch")
    wait(lambda: "+map rush_001" in last_args(), 5, "rush start"); ok("+game_type 0 +game_mode 6 +map rush_001" in last_args() and "game_alias" not in last_args(), "a Rush gamemode starts with type and mode: " + last_args()[15:]); starts = log_text().count("FAKE-CS2 args:")
    code, r = call("PUT", f"/api/presets/{gid}", {"maxPlayers": 20})
    ok(r["changes"]["restart"] == ["max_players"] and r["changes"]["live"] == [] and r["preset"]["maxPlayers"] == 20, "more player slots need a restart: " + json.dumps(r["changes"]))
    code, r = call("PUT", f"/api/presets/{gid}", {"maxPlayers": 10})
    ok("maxPlayers" not in r["preset"] and r["waiting"] == [], "the starting point's number again: nothing kept, nothing waits")
    ok(call("PUT", f"/api/presets/{gid}", {"gameAlias": "zombies"})[0] == 400, "unknown game type refused")
    code, r = call("PUT", f"/api/presets/{gid}", {"mode": "surf"})
    ok(code == 200 and r["running"] and "cs2m_sharptimer" in r["changes"]["live"] and r["preset"]["overrides"]["sv_gravity"] == 500 and log_text().count("FAKE-CS2 args:") == starts, "another starting point under a running gamemode: no restart, what was changed stays")
    call("POST", "/api/server/stop")
    call("DELETE", f"/api/presets/{gid}")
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

    # ---- gamemodes of the version before server settings were shared: converted once, the old file kept
    proc.terminate(); proc.wait(5)
    old = [{"id": "practice", "name": "Practice", "mode": "practice", "values": {"map": "de_nuke", "bots": 2, "trail": 7, "infinite_ammo": True, "max_players": 10}, "overrides": {"hostname": "Not this"}, "commands": [], "playlist": {"maps": []}},
           {"id": "v", "name": "V", "mode": "versus", "values": {"team_size": 2, "best_of": 3, "max_rounds": 12, "round_time": 2, "max_players": 12}, "overrides": {"hostname": "Duels", "sv_password": "abc", "cs2m_cmd_god": 0}, "commands": [], "playlist": {"maps": [], "draft": True}}]
    json.dump(old, open(os.path.join(data, "presets.json"), "w"))
    sj = json.load(open(os.path.join(data, "server.json"))); sj["activePreset"] = "v"; json.dump(sj, open(os.path.join(data, "server.json"), "w"))
    proc = subprocess.Popen([BIN, "--data-dir", data, "--bind", f"127.0.0.1:{PORT}"], cwd=work, env=dict(os.environ, CS2M_NEED_GB="0", CS2M_DISTRO="arch", PATH=BASE_PATH), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    wait(lambda: call("GET", "/api/health")[0] == 200, 5, "daemon up again")
    new = json.load(open(os.path.join(data, "presets.json")))
    ok(new[0]["values"] == {} and new[0]["overrides"] == {"bot_quota": 2, "sv_grenade_trajectory_prac_trailtime": 7} and [m["map"] for m in new[0]["playlist"]["maps"]] == ["de_nuke"], "older gamemodes are converted: " + json.dumps(new[0]["overrides"]))
    ok(new[1]["overrides"] == {"mp_maxrounds": 12} and new[1]["playlist"]["teamSize"] == 2 and len(new[1]["playlist"]["maps"]) == 7, "a versus gamemode keeps its series: " + json.dumps(new[1]["overrides"]))
    c = call("GET", "/api/server")[1]["config"]
    ok(c["serverName"] == "Duels" and c["password"] == "abc", "the active gamemode's name and password are the server's now")
    ok(json.load(open(os.path.join(data, "presets.before-update.json"))) == old, "the file as it was stays beside it")
    ex = call("GET", "/api/presets/v/export")[1]; ex = json.loads(json.dumps(ex)); (ex.get("gamemode") or ex.get("preset") or ex)["overrides"] = {"mp_ignore_round_win_conditions": True, "mp_warmup_online_enabled": False}
    code, j = call("POST", "/api/presets/import", ex)
    ok(code == 200 and j["preset"]["overrides"] == {"cs2m_endless_round": True, "cs2m_no_warmup": True}, f"an exported gamemode with the two doubled settings comes in under their one name: {code} {json.dumps((j.get("preset") or {}).get("overrides"))}")
finally:
    proc.terminate(); proc.wait(5)
shutil.rmtree(work, ignore_errors=True)
print("\nFAILED" if fails else "\nall passed"); sys.exit(1 if fails else 0)
