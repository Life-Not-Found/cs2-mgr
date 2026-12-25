#!/usr/bin/env python3
"""Preset builder end to end: Workshop lookup (against a fake Steam API), playlists and rotation, server settings and
commands on a running server. Fake SteamCMD and fake server. Run from the repo root:
   python3 tests/server/playlist_flow.py target/debug/cs2-manager"""
import json, os, subprocess, sys, time, urllib.request, urllib.error, urllib.parse, tempfile, shutil, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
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

# ---- a fake Steam Web API: 222 is a collection of 333 and 444, 999 is gone, 555 belongs to another game
ITEMS = {"111": ("surf_one", 730), "333": ("surf_three", 730), "444": ("surf_four", 730), "555": ("not_cs2", 4000)}
seen = []; asked = []; release = {"tag_name": "v99.1.0", "html_url": "https://github.com/someone/cs2-mgr/releases/tag/v99.1.0"}
class Steam(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):   # GitHub: the latest release
        asked.append(self.path); b = json.dumps(release).encode()
        self.send_response(200); self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
    def do_POST(self):
        form = urllib.parse.parse_qs(self.rfile.read(int(self.headers["Content-Length"])).decode())
        ids = [form[k][0] for k in sorted(form, key=lambda k: (len(k), k)) if k.startswith("publishedfileids")]
        seen.append((self.path, ids))
        if "GetCollectionDetails" in self.path:
            out = {"response": {"result": 1, "collectiondetails": [
                {"publishedfileid": i, "result": 1, "children": [{"publishedfileid": "333", "sortorder": 1, "filetype": 0}, {"publishedfileid": "444", "sortorder": 2, "filetype": 0}, {"publishedfileid": "666", "sortorder": 3, "filetype": 2}]}
                if i == "222" else {"publishedfileid": i, "result": 9} for i in ids]}}
        else:
            out = {"response": {"result": 1, "publishedfiledetails": [
                {"publishedfileid": i, "result": 1, "title": ITEMS[i][0], "consumer_app_id": ITEMS[i][1]} if i in ITEMS else {"publishedfileid": i, "result": 9} for i in ids]}}
        b = json.dumps(out).encode()
        self.send_response(200); self.send_header("Content-Type", "application/json"); self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
steam = ThreadingHTTPServer(("127.0.0.1", 0), Steam); threading.Thread(target=steam.serve_forever, daemon=True).start()

work = tempfile.mkdtemp(prefix="cs2m-playlist-"); data = os.path.join(work, "data"); inst = os.path.join(work, "inst")
PORT = 7963; BASE = f"http://127.0.0.1:{PORT}"
env = dict(os.environ, CS2M_NEED_GB="0", CS2M_DISTRO="arch", PATH=BASE_PATH, CS2M_STEAM_API=f"http://127.0.0.1:{steam.server_port}", CS2M_MINUTE_SECS="12",
           CS2M_UPDATE_REPO="https://github.com/someone/cs2-mgr", CS2M_RELEASES_URL=f"http://127.0.0.1:{steam.server_port}/repos")
proc = subprocess.Popen([BIN, "--data-dir", data, "--bind", f"127.0.0.1:{PORT}"], cwd=work, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    wait(lambda: call("GET", "/api/health")[0] == 200, 5, "daemon up")

    # ---- a newer release
    up = call("GET", "/api/update")[1]; call("GET", "/api/update")
    ok(up["newer"] and up["latest"] == "99.1.0" and up["url"].endswith("/v99.1.0") and asked == ["/repos/someone/cs2-mgr/releases/latest"], "a newer release is found, GitHub asked once: " + json.dumps(up))

    # ---- catalog and starter surf playlist
    m = call("GET", "/api/modes")[1]
    ok(len(m["catalog"]) > 50 and any(s["id"] == "mp_friendlyfire" for s in m["catalog"]), "modes come with the server settings catalog")
    surf = next(p for p in call("GET", "/api/presets")[1]["presets"] if p["id"] == "surf")
    ok(len(surf["playlist"]["maps"]) == 3 and surf["playlist"]["maps"][0] == {"map": "3076980482", "title": "surf_mesa_revo"}, "the shipped Surf gamemode has its three maps")

    # ---- Workshop lookup
    code, r = call("POST", "/api/workshop/resolve", {"text": "de_dust2, 111\nhttps://steamcommunity.com/sharedfiles/filedetails/?id=222 999 555 bad!map 111"})
    ok(code == 200 and r["maps"] == [{"map": "de_dust2", "title": ""}, {"map": "111", "title": "surf_one"}, {"map": "333", "title": "surf_three"}, {"map": "444", "title": "surf_four"}],
       "names, IDs, links and a collection become maps with titles, in order, once each: " + json.dumps(r["maps"]))
    notes = " | ".join(r["notes"])
    ok("collection 222: 2 maps" in notes and "999: not found" in notes and "555: not a CS2" in notes and "bad!map" in notes, "notes explain what was left out: " + notes)
    ok(seen[0][0].endswith("GetCollectionDetails/v1/") and seen[0][1] == ["111", "222", "999", "555", "111"], "collections looked up first")
    n = len(seen); r = call("POST", "/api/workshop/resolve", {"text": "de_mirage de_nuke"})[1]
    ok(len(seen) == n and [x["map"] for x in r["maps"]] == ["de_mirage", "de_nuke"], "stock maps only: no call to Steam")

    # ---- a preset with a playlist, server settings and commands
    ok(call("POST", "/api/presets", {"name": "Bad", "mode": "surf", "overrides": {"rcon_password": "x"}})[0] == 400, "unknown server setting refused")
    ok(call("POST", "/api/presets", {"name": "Bad", "mode": "surf", "commands": ["say hi; quit"]})[0] == 400, "command with ; refused")
    ok(call("POST", "/api/presets", {"name": "Bad", "mode": "surf", "playlist": {"maps": [{"map": "de dust"}]}})[0] == 400, "bad playlist map refused")
    code, r = call("POST", "/api/presets", {"name": "Surf mix", "mode": "surf", "overrides": {"sv_gravity": 600, "hostname": "Surf mix"},
                                            "commands": ["// note", "sv_showimpacts 1"],
                                            "playlist": {"maps": [{"map": "111", "title": "surf_one"}, {"map": "de_dust2"}], "minutes": 1, "matchEnd": True, "vote": False}})
    ok(code in (200, 201) and r["preset"]["playlist"]["minutes"] == 1, "preset with playlist, server settings and commands created")
    pid = r["preset"]["id"]

    call("PUT", "/api/server/config", {"installDir": inst, "steamcmd": FAKE, "port": 27963})
    call("POST", "/api/server/install")
    wait(lambda: (lambda st: not st["installing"] and st["installed"])(call("GET", "/api/server")[1]), 30, "install")
    code, st = call("POST", f"/api/presets/{pid}/launch")
    ok(code == 200 and st["running"], "launched")
    wait(lambda: "Server started" in log_text(), 5, "server output")
    args = [l for l in log_text().splitlines() if l.startswith("FAKE-CS2 args:")][-1]
    ok("+map de_dust2" in args and "host_workshop_map" not in args, "a Workshop first map boots on a stock map: " + args[15:])
    wait(lambda: "got: host_workshop_map 111" in log_text(), 5, "Workshop map after the Steam logon")
    t = log_text()
    ok(t.index("logged on to Steam") < t.index("got: host_workshop_map 111"), "the Workshop map is loaded after the Steam logon")
    active = open(os.path.join(inst, "game", "csgo", "cfg", "cs2m", "active.cfg")).read()
    ok('sv_gravity "600"' in active and 'hostname "Surf mix"' in active and active.endswith("sv_showimpacts 1\n") and "// note" not in active, "active.cfg has the server settings and commands")
    st = call("GET", "/api/server")[1]
    ok(st["session"]["map"] == "111" and st["session"]["mapTitle"] == "surf_one" and st["session"]["playlist"] is True, "status: current map with its title, playlist on")
    pl = call("GET", "/api/server/playlist")[1]
    ok(pl["index"] == 0 and pl["next"]["map"] == "de_dust2" and pl["minutes"] == 1 and pl["matchEnd"] is True, "playlist status: " + json.dumps(pl)[:120])
    # ---- /map <name> in the plugin: the running playlist's entry by name, part of a name or title
    find = lambda q: call("GET", "/api/server/map/find?q=" + urllib.parse.quote(q))[1]
    ok(find("dust2") == {"index": 1, "map": "de_dust2", "title": ""} and find("Dust 2")["index"] == 1, "/map dust2 finds de_dust2")
    ok(find("one") == {"index": 0, "map": "111", "title": "surf_one"} and find("surf_one")["index"] == 0 and find("111")["index"] == 0, "/map one finds the Workshop map by its title")
    ok(find("mirage") == {"matches": []} and find("") == {"matches": []}, "a map not in the list: no match (other lists are not searched)")

    # ---- timed change (a "minute" is 12 s here): a warning, then the next map
    wait(lambda: "got: changelevel de_dust2" in log_text(), 25, "timed map change")
    t = log_text()
    ok("got: say Next map: de_dust2 in" in t and t.index("got: say Next map") < t.index("got: changelevel de_dust2"), "players are warned before the timed change")
    ok(call("GET", "/api/server/playlist")[1]["map"] == "de_dust2", "rotation moved on")

    # ---- by hand and at match end
    code, r = call("POST", "/api/server/map", {"map": "de_inferno"})
    ok(code == 200 and "got: changelevel de_inferno" in wait(lambda: (lambda x: x if "got: changelevel de_inferno" in x else None)(log_text()), 3, "map by name"), "any map by name")
    call("POST", "/api/server/command", {"cmd": "changelevel de_dust2"})
    wait(lambda: call("GET", "/api/server")[1]["session"]["map"] == "de_dust2", 3, "map changed on the server")
    pl = call("GET", "/api/server/playlist")[1]
    ok(pl["map"] == "de_dust2" and pl["maps"][pl["index"]]["map"] == "de_dust2", "a map change made on the server (console, trainer) is followed")
    ok(call("POST", "/api/server/map", {"map": "de inferno"})[0] == 409, "a bad map name is refused")
    ok(call("POST", "/api/server/map", {"index": 7})[0] == 409, "a playlist index out of range is refused")
    call("POST", "/api/server/map", {"index": 0})
    wait(lambda: log_text().count("got: host_workshop_map 111") >= 2, 3, "map by index")
    ok("Changing map to surf_one" in log_text(), "the log names the map by its title")
    # stop timed changes so the match-end check is not raced by the timer
    call("PUT", f"/api/presets/{pid}", {"playlist": {"maps": [{"map": "111", "title": "surf_one"}, {"map": "de_dust2"}], "minutes": 0, "matchEnd": True, "vote": False}})
    before = log_text().count("got: changelevel de_dust2")
    ok(call("POST", "/api/server/match-end")[0] == 204, "plugin reports a match end")
    wait(lambda: log_text().count("got: changelevel de_dust2") > before, 12, "change after match end")
    ok(log_text().count("got: changelevel de_dust2") > before, "the next map loads after the scoreboard")

    # ---- edits while running
    code, r = call("PUT", f"/api/presets/{pid}", {"overrides": {"sv_gravity": 300, "mp_friendlyfire": True}, "commands": ["sv_showimpacts 1", "bot_kick"]})
    ok(code == 200 and r["applied"] and set(r["changes"]["live"]) == {"sv_gravity", "mp_friendlyfire", "commands"} and r["changes"]["restart"] == ["hostname"], "server settings and commands apply live: " + json.dumps(r["changes"]))
    wait(lambda: 'got: sv_gravity "300"' in log_text() and "got: bot_kick" in log_text(), 3, "live lines")
    t = log_text()
    ok('got: sv_gravity "300"' in t and 'got: mp_friendlyfire "1"' in t and "got: bot_kick" in t, "the new values and the new command reached the server")
    ok("got: hostname" not in t, "a removed server setting the gamemode does not set is not guessed: it says restart")
    code, r = call("PUT", f"/api/presets/{pid}", {"commands": ["bot_kick"]})
    ok(r["changes"]["restart"] == ["commands"], "removing a command says it needs a restart to undo")
    code, r = call("PUT", f"/api/presets/{pid}", {"playlist": {"maps": [{"map": "de_dust2"}, {"map": "de_nuke"}], "minutes": 5}})
    ok(r["changes"]["live"] == ["playlist"] and r["changes"]["map"] == [], "a playlist edit counts at once")
    pl = call("GET", "/api/server/playlist")[1]
    ok([m["map"] for m in pl["maps"]] == ["de_dust2", "de_nuke"] and pl["map"] == "de_dust2" and pl["index"] == 0 and pl["next"]["map"] == "de_nuke", "the running rotation picks up the new playlist at the current map")

    # ---- the running queue takes edits in: this run's order and the current map's time stay, new maps come last
    M = lambda *n: [{"map": x} for x in n]
    coming = lambda q: [q["maps"][(q["index"] + k) % len(q["maps"])]["map"] for k in range(len(q["maps"]))]
    call("PUT", f"/api/presets/{pid}", {"playlist": {"maps": M("de_dust2", "de_nuke", "de_mirage"), "minutes": 5}})
    q = call("PUT", "/api/server/playlist", {"order": [0, 2, 1]})[1]
    stamp = call("GET", "/api/server")[1]["session"]["queue"]
    call("PUT", f"/api/presets/{pid}", {"playlist": {"maps": M("de_dust2", "de_nuke", "de_mirage", "de_inferno"), "minutes": 5}})
    q2 = call("GET", "/api/server/playlist")[1]
    ok(coming(q2) == ["de_dust2", "de_mirage", "de_nuke", "de_inferno"], "a map added while it runs goes to the end of the reordered queue: " + str(coming(q2)))
    ok(q2["nextAt"] == q["nextAt"] and q2["nextAt"], "the time on the current map goes on")
    ok(call("GET", "/api/server")[1]["session"]["queue"] != stamp, "the status tells the page that the queue changed")
    call("PUT", f"/api/presets/{pid}", {"playlist": {"maps": M("de_nuke", "de_mirage", "de_inferno"), "minutes": 5}})
    q = call("GET", "/api/server/playlist")[1]
    ok(q["map"] == "de_dust2" and q["next"]["map"] == "de_mirage", "the current map removed: the one after it is still next")

    # ---- what waits for a map change or a restart
    waiting = lambda: call("GET", "/api/server")[1]["session"]["waiting"]
    call("POST", "/api/server/map", {"map": "de_dust2"})
    wait(lambda: not [w for w in waiting() if not w["restart"]], 3, "nothing waits for a map")
    base = waiting()
    ok([w["label"] for w in base if w["restart"]] == ["Server name", "removed line: sv_showimpacts 1"] or len(base) == 2, "removed without a known default: waits for a restart: " + json.dumps(base))
    code, r = call("PUT", f"/api/presets/{pid}", {"overrides": {"mp_friendlyfire": True}})
    ok(r["changes"]["map"] == ["sv_gravity"] and len(r["waiting"]) == len(base) + 1, "a removed server setting with a known default waits for the next map only: " + json.dumps(r["changes"]))
    ok('sv_gravity "800"' in open(os.path.join(inst, "game", "csgo", "cfg", "cs2m", "resets.cfg")).read(), "its default is in resets.cfg")
    code, r = call("PUT", f"/api/presets/{pid}", {"overrides": {"mp_friendlyfire": True, "sv_gravity": 300}})
    ok(r["waiting"] == base and "sv_gravity" in r["changes"]["live"], "setting it again takes it off the list")
    call("PUT", f"/api/presets/{pid}", {"overrides": {"mp_friendlyfire": True}})
    call("POST", "/api/server/map", {"map": "de_dust2"})
    ok(waiting() == base, "a map load clears what waited for the map")
    code, r = call("PUT", f"/api/presets/{pid}", {"values": {"max_players": 20}})
    ok(len(r["waiting"]) == len(base) + 1 and r["waiting"][-1] == {"label": "Max players", "restart": True}, "player slots wait for a restart")
    code, r = call("PUT", f"/api/presets/{pid}", {"values": {"max_players": 16}})
    ok(r["waiting"] == base, "changed back: nothing more waits")

    # ---- time up with a vote: the plugin is asked, and only without its answer the next map comes anyway
    code, r = call("PUT", f"/api/presets/{pid}", {"playlist": {"maps": [{"map": "de_dust2"}, {"map": "de_nuke"}], "minutes": 1, "voteSeconds": 40}})
    wait(lambda: 'got: cs2m_vote_seconds "40"' in log_text() and 'got: mp_match_restart_delay "50"' in log_text(), 3, "vote length live")
    n = log_text().count("got: changelevel")
    wait(lambda: "got: css_cs2m_vote" in log_text(), 25, "vote asked for")
    t = log_text()
    ok("got: say Vote for the next map in" in t and t.count("got: changelevel") == n, "time up: a warning, then the plugin is asked for a vote; no map change yet")
    call("POST", "/api/server/map", {"map": "de_nuke"})
    ok(call("GET", "/api/server/playlist")[1]["map"] == "de_nuke", "the plugin reports the winner")
    wait(lambda: log_text().count("got: css_cs2m_vote") >= 2, 25, "the time starts again on the new map")
    n = log_text().count("got: changelevel de_dust2")
    wait(lambda: log_text().count("got: changelevel de_dust2") > n, 25, "no answer from the plugin: next map")
    ok(call("GET", "/api/server/playlist")[1]["map"] == "de_dust2", "a vote that never answers: the next map comes anyway")
    # ---- Versus: the teams pick the maps, the plugin runs the series and changes them itself
    four = [{"map": m} for m in ("de_dust2", "de_nuke", "de_mirage", "de_inferno")]
    code, r = call("PUT", f"/api/presets/{pid}", {"playlist": {"maps": four[:3], "draft": True}})
    ok(code == 400 and "at least 4 maps" in r["error"], "picking from three maps is refused: " + str(r.get("error")))
    code, r = call("PUT", f"/api/presets/{pid}", {"playlist": {"maps": four, "draft": True, "minutes": 1, "voteSeconds": 30}})
    wait(lambda: 'got: cs2m_draft "1"' in log_text() and 'got: cs2m_vote_seconds "30"' in log_text() and 'got: mp_match_end_restart "1"' in log_text(), 3, "the plugin is told")
    ok(r["preset"]["playlist"]["minutes"] == 0 and not r["preset"]["playlist"]["vote"], "no time per map and no vote with it")
    pl = call("GET", "/api/server/playlist")[1]
    ok(pl["draft"] and not pl["vote"] and pl["nextAt"] is None, "the plugin sees a draft, not a vote")
    n = log_text().count("got: changelevel")
    call("POST", "/api/server/match-end", {})
    time.sleep(9)
    ok(log_text().count("got: changelevel") == n, "a match end changes nothing: the series does")
    call("PUT", f"/api/presets/{pid}", {"playlist": {"maps": four}})
    wait(lambda: 'got: cs2m_draft "0"' in log_text(), 3, "back to a vote")
    code, r = call("PUT", f"/api/presets/{pid}", {"overrides": {"mp_timelimit": 30, "cs2m_vote_seconds": 45}, "playlist": {"maps": [{"map": "de_dust2"}, {"map": "de_nuke"}]}})
    ok(code == 200 and r["preset"]["playlist"]["minutes"] == 30 and r["preset"]["playlist"]["voteSeconds"] == 45 and not r["preset"]["overrides"], "an older save's time limit and vote length move into the map list")
    ok(call("PUT", f"/api/presets/{pid}", {"playlist": {"maps": [], "voteSeconds": 5}})[0] == 400, "a vote of 5 s is refused")
    call("POST", "/api/server/stop")
    ok(call("GET", "/api/server/playlist")[1] is None, "no playlist when stopped")
    ok(call("POST", "/api/server/map", {})[0] == 409, "no map changes when stopped")
finally:
    proc.terminate(); proc.wait(5); steam.shutdown(); shutil.rmtree(work, ignore_errors=True)
print("\nFAILED" if fails else "\nall passed"); sys.exit(1 if fails else 0)
