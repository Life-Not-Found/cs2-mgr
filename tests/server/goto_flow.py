#!/usr/bin/env python3
"""Go to a lineup, friends over the Steam relay, and an empty map with a playlist. Fake SteamCMD and fake server.
Run from the repo root:  python3 tests/server/goto_flow.py target/debug/cs2-manager"""
import json, os, subprocess, sys, time, urllib.request, urllib.error, urllib.parse, tempfile, shutil, http.server, threading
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
def launches(): return log_text().count("FAKE-CS2 args:")
def started_again(n, what): wait(lambda: launches() > n and "ServerSteamID" in log_text().split("FAKE-CS2 args:")[-1], 5, what)
def stop():
    call("POST", "/api/server/stop")
    wait(lambda: not call("GET", "/api/server")[1]["running"], 10, "stopped")

GI = '"GameInfo"\n{\n\tConVars\n\t{\n\t\t"cl_usesocketsforloopback" "0"\n\t}\n\n}\n'

work = tempfile.mkdtemp(prefix="cs2m-goto-"); data = os.path.join(work, "data"); inst = os.path.join(work, "inst")
PORT = 7964; BASE = f"http://127.0.0.1:{PORT}"
# A fake Steam UpToDateCheck that wants version want[0] (1.0.0.1 -> 1001, Steam's form); the fake SteamCMD installs
# what patch.txt says.
patch = os.path.join(work, "patch.txt"); open(patch, "w").write("1.0.0.1")
asked = []; want = [1001]
class UpToDate(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        v = int(urllib.parse.parse_qs(urllib.parse.urlparse(self.path).query)["version"][0]); asked.append(v)
        r = {"success": True, "up_to_date": True} if v >= want[0] else {"success": True, "up_to_date": False, "required_version": want[0], "message": "Server version required: " + ".".join(str(want[0]))}
        body = json.dumps({"response": r}).encode(); self.send_response(200); self.send_header("Content-Type", "application/json"); self.end_headers(); self.wfile.write(body)
    def log_message(self, *a): pass
httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 8097), UpToDate); threading.Thread(target=httpd.serve_forever, daemon=True).start()
env = dict(os.environ, CS2M_NEED_GB="0", CS2M_DISTRO="arch", PATH=BASE_PATH, FAKE_PATCH_FILE=patch, CS2M_UPTODATE_URL="http://127.0.0.1:8097/check")
proc = subprocess.Popen([BIN, "--data-dir", data, "--bind", f"127.0.0.1:{PORT}"], cwd=work, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    wait(lambda: call("GET", "/api/health")[0] == 200, 5, "daemon up")
    call("PUT", "/api/server/config", {"installDir": inst, "steamcmd": FAKE, "port": 27964})
    call("POST", "/api/server/install")
    wait(lambda: (lambda st: not st["installing"] and st["installed"])(call("GET", "/api/server")[1]), 30, "install")
    game = lambda x: {"pos": [x, 2, 3], "ang": [-10, 90, 0], "land": [4, 5, 6]}
    call("PUT", "/api/db", {"maps": {
        "de_mirage": {"lineups": [{"id": "win", "name": "Window", "type": "smoke", "how": "Jump throw", "game": game(1)}, {"id": "drawn", "type": "smoke", "throw": [0.1, 0.1]}]},
        "de_nuke": {"lineups": [{"id": "out", "name": "Outside", "type": "flash", "game": game(7), "bot": {"pos": [100, 200], "yaw": 45}}],
                    "jumps": [{"id": "bo", "name": "Heaven", "game": {**game(9), "hops": [], "bases": [{"pos": [9, 2, -51], "yaw": 90, "crouch": True}]}}]}}})

    # ---- go to a lineup
    code, r = call("POST", "/api/server/goto", {"lineup": "drawn"})
    ok(code == 404 and "recorded in game" in r["error"], "a lineup drawn on the radar only cannot be gone to")
    ok(call("POST", "/api/server/goto", {"lineup": "nope"})[0] == 404, "unknown lineup")
    code, r = call("POST", "/api/server/goto", {"lineup": "win"})
    ok(code == 200 and r["action"] == "start" and r["map"] == "de_mirage" and r["players"] == 0 and r["connect"].startswith("steam://connect/"), "stopped: starts the server on the lineup's map: " + json.dumps(r))
    ok("warning" in r, "warns that without lineup capture you are not put on the spot")
    wait(lambda: "Server started" in log_text(), 5, "server output")
    ok("+map de_mirage" in last_args() and "+game_alias competitive" in last_args(), "no active preset yet: the profile's mode, on the lineup's map: " + last_args()[15:])
    g = call("GET", "/api/server/goto")[1]
    ok(g["map"] == "de_mirage" and g["lineup"]["id"] == "win" and g["lineup"]["pos"] == [1, 2, 3] and g["lineup"]["type"] == "smoke", "the plugin finds the lineup waiting")
    code, r = call("POST", "/api/server/goto", {"lineup": "win"})
    ok(r["action"] == "now", "same map: right away")
    wait(lambda: "got: css_cs2m_goto" in log_text(), 3, "plugin asked")
    code, r = call("POST", "/api/server/goto", {"lineup": "out"})
    ok(r["action"] == "changelevel" and r["map"] == "de_nuke", "other map: changes map")
    wait(lambda: "got: changelevel de_nuke" in log_text(), 3, "changelevel")
    ok(call("GET", "/api/server/goto")[1]["lineup"]["id"] == "out", "the newest lineup is the one waiting")
    w = call("GET", "/api/server/goto")[1]["lineup"]
    ok(w["target"] == [100.0, 200.0] and w["targetYaw"] == 45.0, "a flash with a bot to blind brings the bot's spot (the plugin puts a bot there)")
    code, r = call("POST", "/api/server/goto", {"jump": "bo"})
    g = call("GET", "/api/server/goto")[1]
    ok(code == 200 and r["action"] == "now" and r["name"] == "Heaven" and g["map"] == "de_nuke" and "lineup" not in g and g["jump"]["pos"] == [9, 2, 3] and g["jump"]["bases"][0]["crouch"] is True, "a boost: its start and the teammate's place wait for the plugin: " + json.dumps(g))
    call("POST", "/api/server/players", {"map": "de_nuke", "players": [{"steamid": "76561198000000001", "name": "Player", "canRecord": True}]})
    ok(call("POST", "/api/server/goto", {"lineup": "out"})[1]["players"] == 1, "someone is on: CS2 is not opened")
    call("POST", "/api/server/command", {"cmd": "echo sleep"})
    wait(lambda: "Server is hibernating" in log_text(), 3, "asleep")
    code, r = call("POST", "/api/server/goto", {"lineup": "win"})
    ok(r["action"] == "changelevel" and r["players"] == 0, "asleep: nobody is on, though the plugin never said they left, so CS2 opens: " + json.dumps(r))
    call("POST", "/api/server/goto", {"lineup": "out"})
    ok(call("POST", "/api/server/goto", {"jump": "out"})[0] == 404, "a lineup's id is not a jump")
    ok(call("DELETE", "/api/server/goto")[0] == 204 and call("GET", "/api/server/goto")[1] is None, "the plugin clears it when done")
    stop()

    # ---- the map list is the one place for maps
    code, r = call("PUT", "/api/presets/practice", {"playlist": {"maps": []}})
    ok(code == 200 and [m["map"] for m in r["preset"]["playlist"]["maps"]] == ["de_dust2"], "an emptied list gets the rules' maps back: " + str(r)[:120])
    call("PUT", "/api/presets/practice", {"playlist": {"maps": [{"map": "de_vertigo"}, {"map": "de_ancient"}]}})
    code, r = call("POST", "/api/presets/practice/launch")
    ok(code == 200, "launches")
    wait(lambda: "+map de_vertigo" in last_args(), 5, "playlist first map")
    ok(call("GET", "/api/server/playlist")[1]["next"]["map"] == "de_ancient", "and the playlist goes on from there")
    stop()
    call("PUT", "/api/presets/practice", {"playlist": {"maps": [{"map": "de_inferno"}, {"map": "de_vertigo"}, {"map": "de_ancient"}]}})
    call("POST", "/api/presets/practice/launch")
    wait(lambda: "+map de_inferno" in last_args(), 5, "set map")
    ok(call("GET", "/api/server/playlist")[1]["next"]["map"] == "de_vertigo", "a map put first in the list is the one it starts on; the rest follow")
    stop()

    # ---- the Steam relay option is gone: lines an older version wrote are taken out at start
    gi = os.path.join(inst, "game", "csgo", "gameinfo_branchspecific.gi")
    os.makedirs(os.path.dirname(gi), exist_ok=True)
    code, st = call("PUT", "/api/server/config", {"lan": False})
    ok(code == 200 and "relay" not in st["config"] and "relay" not in st, "no relay in the config or status")
    open(gi, "w").write(GI)
    n = launches(); call("POST", "/api/server/start")
    started_again(n, "start for friends")
    ok("+sv_lan 0" in last_args() and "No server token (GSLT)" in log_text(), "friends: sv_lan 0, and the log explains that they need a token")
    ok(open(gi).read() == GI, "gameinfo_branchspecific.gi is left alone")
    stop()
    call("PUT", "/api/server/config", {"lan": True, "gslt": "ABC123ABC123"})
    n = launches(); call("POST", "/api/server/start")
    started_again(n, "restart on LAN")
    ok("+sv_lan 1" in last_args(), "back to LAN")
    ok("+sv_setsteamaccount <token>" in log_text() and "ABC123ABC123" not in log_text(), "the server prints its command line; the token is masked in the log")
    ok(os.stat(os.path.join(data, "server.json")).st_mode & 0o77 == 0, "server.json is only for its owner")
    stop()

    # ---- CS2 had an update: the server updates itself before it starts
    steam_inf = os.path.join(inst, "game/csgo/steam.inf")
    ok("PatchVersion=1.0.0.1" in open(steam_inf).read(), "the installed server is 1.0.0.1")
    open(patch, "w").write("1.0.0.2"); want[0] = 1002   # CS2 updated: Steam wants it, SteamCMD downloads it
    n = launches(); code, st = call("POST", "/api/server/start")
    ok(code == 200, "start is accepted while the update runs")
    started_again(n, "start after the update")
    t = log_text()
    ok("CS2 has an update (this server is 1.0.0.1, Steam wants 1.0.0.2)" in t and "PatchVersion=1.0.0.2" in open(steam_inf).read()
       and t.rindex("Install finished.") < t.rindex("FAKE-CS2 args:"), "updated by SteamCMD first, then started")
    stop()
    n = launches(); m = t.count("CS2 has an update"); call("POST", "/api/server/start"); started_again(n, "up-to-date start")
    ok(log_text().count("CS2 has an update") == m and asked[-1] == 1002, "up to date: no update, straight to the start")
    stop()
    call("PUT", "/api/server/config", {"autoUpdate": False}); open(patch, "w").write("1.0.0.1")
    open(steam_inf, "w").write("PatchVersion=1.0.0.1\n"); k = len(asked)
    n = launches(); call("POST", "/api/server/start"); started_again(n, "start without the check")
    ok(len(asked) == k, "auto update off: Steam is not asked")
    stop()
finally:
    proc.terminate(); proc.wait(5); shutil.rmtree(work, ignore_errors=True)
print("\nFAILED" if fails else "\nall passed"); sys.exit(1 if fails else 0)
