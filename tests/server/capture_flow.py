#!/usr/bin/env python3
"""Lineup capture install (Metamod, CounterStrikeSharp, CaptureThrows) against fake downloads. Run from the repo root:
   python3 tests/server/capture_flow.py target/debug/cs2-manager
Nothing here touches the network: archives are served from a local HTTP server and the plugin is a dummy file."""
import io, json, os, subprocess, sys, time, urllib.request, urllib.error, tempfile, shutil, tarfile, threading, http.server, functools, zipfile
BIN = os.path.abspath(sys.argv[1]); HERE = os.path.dirname(os.path.abspath(__file__)); FAKE = os.path.join(HERE, "fake-steamcmd.sh")
REPO = os.path.dirname(os.path.dirname(HERE))
BASE_PATH = ":".join(dict.fromkeys([os.path.dirname(shutil.which(c)) for c in ("bash", "mkdir")] + ["/usr/bin", "/bin"]))  # NixOS has no /bin/bash
fails = 0

def ok(c, m):
    global fails
    print(("ok   " if c else "FAIL ") + m)
    if not c: fails += 1

def call(base, method, path, body=None, token=None):
    h = {"Content-Type": "application/json"}
    if token: h["Authorization"] = "Bearer " + token
    r = urllib.request.Request(base + path, method=method, data=None if body is None else json.dumps(body).encode(), headers=h)
    try:
        with urllib.request.urlopen(r) as x: return x.status, json.loads(x.read() or b"null")
    except urllib.error.HTTPError as e:
        t = e.read()
        try: return e.code, json.loads(t)
        except Exception: return e.code, t.decode()

def wait(pred, secs, what):
    end = time.time() + secs
    while time.time() < end:
        v = pred()
        if v: return v
        time.sleep(0.1)
    ok(False, "timed out: " + what)

def log_text(base, token=None): return "\n".join(l["text"] for l in call(base, "GET", "/api/server/log?since=0", token=token)[1]["lines"])

GAMEINFO = '"GameInfo"\n{\n\tFileSystem\n\t{\n\t\tSearchPaths\n\t\t{\n\t\t\tGame_LowViolence\tcsgo_lv // Perfect World content override\n\n\t\t\tGame\tcsgo\n\t\t\tGame\tcore\n\t\t}\n\t}\n}\n'

work = tempfile.mkdtemp(prefix="cs2m-cap-"); data = os.path.join(work, "data"); inst = os.path.join(work, "inst")
serve = os.path.join(work, "serve"); os.makedirs(serve)
# Same layouts as the real downloads: a Metamod .tar.gz and a CounterStrikeSharp .zip, both starting at addons/
with tarfile.open(os.path.join(serve, "mms.tar.gz"), "w:gz") as t:
    for name, body in [("addons/metamod.vdf", b'"Plugin" { "file" "addons/metamod/bin/linuxsteamrt64/metamod" }'), ("addons/metamod/bin/linuxsteamrt64/libserver.so", b"x")]:
        ti = tarfile.TarInfo(name); ti.size = len(body); t.addfile(ti, io.BytesIO(body))
with zipfile.ZipFile(os.path.join(serve, "css.zip"), "w") as z:
    z.writestr("addons/counterstrikesharp/api/CounterStrikeSharp.API.dll", b"api")
    z.writestr("addons/metamod/counterstrikesharp.vdf", b"vdf")
# SharpTimer: one top folder holding addons/ and cfg/; cs2-tags: starts inside addons/counterstrikesharp
with zipfile.ZipFile(os.path.join(serve, "st.zip"), "w") as z:
    z.writestr("SharpTimer-v0.4.3/addons/counterstrikesharp/plugins/SharpTimer/SharpTimer.dll", b"st")
    z.writestr("SharpTimer-v0.4.3/addons/counterstrikesharp/gamedata/stgamedata.json", b"{}")
    z.writestr("SharpTimer-v0.4.3/cfg/SharpTimer/example.config.cfg", b"sharptimer_enable_strafesync_hud                    true                                    // Sync\nsharptimer_rank_enabled true // ranks\nsharptimer_remove_damage true // dmg\nsharptimer_mode_custom_aa 150 // aa\nsharptimer_default_mode standard // mode\n")
    z.writestr("SharpTimer-v0.4.3/cfg/SharpTimer/MapData/MapExecs/example.surf_.cfg", b"sv_airaccelerate 150\n")
with zipfile.ZipFile(os.path.join(serve, "tags.zip"), "w") as z:
    z.writestr("plugins/cs2-tags/cs2-tags.dll", b"tags")
    z.writestr("shared/TagsApi/TagsApi.dll", b"api")
with zipfile.ZipFile(os.path.join(serve, "evil.zip"), "w") as z:
    z.writestr("cfg/server.cfg", b"rcon_password x")
dll = os.path.join(work, "CaptureThrows.dll"); open(dll, "wb").write(b"plugin")
httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 8098), functools.partial(http.server.SimpleHTTPRequestHandler, directory=serve))
threading.Thread(target=httpd.serve_forever, daemon=True).start()

def daemon(port, token=None, **env_extra):
    env = dict(os.environ, CS2M_NEED_GB="0", CS2M_DISTRO="arch", PATH=BASE_PATH,
               CS2M_METAMOD_URL="http://127.0.0.1:8098/mms.tar.gz", CS2M_CSS_URL="http://127.0.0.1:8098/css.zip",
               CS2M_SHARPTIMER_URL="http://127.0.0.1:8098/st.zip", CS2M_TAGS_URL="http://127.0.0.1:8098/tags.zip")
    env.update(env_extra)
    args = [BIN, "--data-dir", data, "--bind", f"127.0.0.1:{port}"] + (["--token", token] if token else [])
    p = subprocess.Popen(args, env=env, cwd=work, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    base = f"http://127.0.0.1:{port}"
    def up():
        try: return call(base, "GET", "/api/health")[0] == 200
        except urllib.error.URLError: return False
    wait(up, 5, "daemon up")
    return p, base

def job_done(base, token=None):
    return wait(lambda: (lambda st: (not st["installing"]) and st)(call(base, "GET", "/api/server", token=token)[1]), 20, "job finished")

csgo = os.path.join(inst, "game", "csgo"); gi = os.path.join(csgo, "gameinfo.gi")
cfgfile = os.path.join(csgo, "addons/counterstrikesharp/configs/plugins/CaptureThrows/CaptureThrows.json")

# ---- 1. before the game is installed; no plugin build around: the one built into the manager
p, base = daemon(7951, CS2M_CAPTURE_PLUGIN=os.path.join(work, "missing.dll"))
try:
    call(base, "PUT", "/api/server/config", {"installDir": inst, "steamcmd": FAKE})
    st = call(base, "GET", "/api/server")[1]
    ok(st["capture"]["enabled"] and not st["capture"]["installed"] and (st["capture"]["pluginSource"] or "").endswith("plugin-builtin/CaptureThrows.dll"), "status reports capture: on by default, not installed, the built-in plugin")
    ok(open(st["capture"]["pluginSource"], "rb").read() == open(os.path.join(REPO, "crates/daemon/plugin/CaptureThrows.dll"), "rb").read(), "the built-in plugin is the committed build")
    code, r = call(base, "POST", "/api/server/capture/install")
    ok(code == 409 and "install the CS2 server first" in r["error"], "capture install before the game is refused")
    call(base, "POST", "/api/server/install"); job_done(base)
    os.makedirs(csgo, exist_ok=True); open(gi, "w").write(GAMEINFO)
finally:
    p.terminate(); p.wait(5)

# ---- 2. a download with the wrong layout is refused
p, base = daemon(7952, CS2M_CAPTURE_PLUGIN=dll, CS2M_CSS_URL="http://127.0.0.1:8098/evil.zip")
try:
    call(base, "POST", "/api/server/capture/install"); st = job_done(base)
    ok(st["install"]["phase"] == "failed" and "unexpected layout" in (st["install"]["error"] or ""), "an archive with files outside addons/ is refused: " + (st["install"]["error"] or "")[-60:])
    ok(not os.path.exists(os.path.join(csgo, "cfg", "server.cfg")), "and nothing from it was written")
finally:
    p.terminate(); p.wait(5)

# ---- 3. the real thing, with a token
p, base = daemon(7953, token="sekret", CS2M_CAPTURE_PLUGIN=dll)
try:
    code, _ = call(base, "POST", "/api/server/capture/install")
    ok(code == 401, "capture install needs the token")
    call(base, "POST", "/api/server/capture/install", token="sekret"); st = job_done(base, "sekret")
    cap = st["capture"]
    ok(st["install"]["phase"] == "done" and cap["installed"] and cap["plugin"] and cap["gameinfo"] is True, "installed: Metamod, CounterStrikeSharp, plugin, gameinfo line")
    ok(cap["metamod"] == "test" and cap["counterstrikesharp"] == "test", "versions recorded")
    ok(open(os.path.join(csgo, "addons/counterstrikesharp/plugins/CaptureThrows/CaptureThrows.dll"), "rb").read() == b"plugin", "plugin copied from the build")
    text = open(gi).read()
    ok("csgo_lv // Perfect World content override\n\t\t\tGame\tcsgo/addons/metamod\n" in text and text.count("addons/metamod") == 1, "gameinfo.gi: Metamod line after Game_LowViolence, once")
    pack = os.path.join(csgo, "addons", "cs2m-bots", "pak01_dir.vpk")
    ok("Game\tcsgo/addons/cs2m-bots\n" in open(gi).read() and os.path.isfile(pack) and b"Template Expert" in open(pack, "rb").read(), "the manager's own bots: their pack and its search path")
    pc = json.load(open(cfgfile))
    ok(pc["ManagerUrl"] == "http://127.0.0.1:7953" and pc["Token"] == "sekret" and pc["RequireAdmin"] is True, "plugin config points at this manager, with its token; recording is admins-only by default")
    plugins = os.path.join(csgo, "addons/counterstrikesharp/plugins")
    ok(open(os.path.join(plugins, "disabled/SharpTimer/SharpTimer.dll"), "rb").read() == b"st" and os.path.isfile(os.path.join(plugins, "disabled/cs2-tags/cs2-tags.dll"))
       and not os.path.exists(os.path.join(plugins, "SharpTimer")) and os.path.isfile(os.path.join(csgo, "addons/counterstrikesharp/shared/TagsApi/TagsApi.dll")),
       "SharpTimer and cs2-tags installed, switched off (plugins/disabled)")
    ok("Emptied by CS2 Manager" in open(os.path.join(csgo, "cfg/SharpTimer/MapData/MapExecs/surf_.cfg")).read() and cap["sharptimer"] == "v0.4.3",
       "SharpTimer's surf map cfg emptied (the preset sets the physics); version shown")
    txt = log_text(base, "sekret")
    ok("Downloading Metamod:Source test" in txt and "In-game plugin install finished." in txt, "progress is in the log")

    # a game update puts the original gameinfo.gi back; start adds the line again and keeps the plugin's other settings
    open(gi, "w").write(GAMEINFO)
    pc["IncludeBots"] = True; json.dump(pc, open(cfgfile, "w"))
    open(dll, "wb").write(b"plugin v2")   # a newer plugin build
    code, r = call(base, "POST", "/api/server/start", token="sekret")
    ok(code == 200, "server starts")
    wait(lambda: "Server started" in log_text(base, "sekret"), 5, "server output")
    ok(open(gi).read().count("addons/metamod") == 1, "start repaired gameinfo.gi after the 'update'")
    ok(open(os.path.join(csgo, "addons/counterstrikesharp/plugins/CaptureThrows/CaptureThrows.dll"), "rb").read() == b"plugin v2"
       and "Updated CaptureThrows from" in log_text(base, "sekret"), "start copies a newer plugin build over the installed one")

    # the trainer's lineups: only playbook lineups recorded in game, by map
    lineup = {"id": "w", "name": "Window", "type": "smoke", "how": "Jump throw, left click", "radius": 60,
              "game": {"pos": [1, 2, 3], "ang": [-10, 90, 0], "land": [4, 5, 6]}}
    call(base, "PUT", "/api/db", {"maps": {"de_mirage": {"lineups": [lineup, {"id": "d", "type": "smoke", "throw": [0.1, 0.1]}]}, "de_nuke": {"lineups": []}}}, token="sekret")
    code, _ = call(base, "GET", "/api/trainer")
    ok(code == 401, "trainer lineups need the token")
    code, r = call(base, "GET", "/api/trainer", token="sekret")
    ok(code == 200 and [m["map"] for m in r["maps"]] == ["de_mirage"] and [l["id"] for l in r["maps"][0]["lineups"]] == ["w"]
       and r["maps"][0]["lineups"][0]["radius"] == 60 and r["maps"][0]["lineups"][0]["land"] == [4, 5, 6], "trainer lineups: in-game lineups only, with radius")
    # a wallbang: the plugin sends it like a throw; once in the playbook the trainer gets its gun, spray and target
    bang = {"type": "wallbang", "map": "de_mirage", "name": "Through window", "how": "AK-47, 6 shots",
            "game": {"steamid": "76561198000000010", "pos": [1, 2, 3], "ang": [0, 90, 0], "land": [10, 20, 64], "weapon": "weapon_ak47",
                     "spray": [[10, 20, 60], [12, 20, 70]], "normal": [0, -1, 0], "target": [10, 90, 0], "targetYaw": -90.5, "targetCrouch": True}}
    code, c = call(base, "POST", "/api/throw", bang, token="sekret")
    ok(code == 201 and any(x["id"] == c["id"] and x["type"] == "wallbang" for x in call(base, "GET", "/api/inbox", token="sekret")[1]), "a wallbang capture reaches Captures")
    call(base, "DELETE", "/api/inbox/" + c["id"], token="sekret")
    call(base, "PUT", "/api/db", {"maps": {"de_mirage": {"lineups": [lineup, {"id": "b", **{k: v for k, v in bang.items() if k != "map"}}]}}}, token="sekret")
    ls = call(base, "GET", "/api/trainer", token="sekret")[1]["maps"][0]["lineups"]
    ok([l["type"] for l in ls] == ["smoke", "wallbang"] and ls[1]["weapon"] == "weapon_ak47" and ls[1]["spray"] == [[10, 20, 60], [12, 20, 70]]
       and ls[1]["target"] == [10, 90, 0] and ls[1]["targetYaw"] == -90.5 and ls[1]["targetCrouch"] is True and "spray" not in ls[0], "trainer: a wallbang lineup with its gun, spray and target")
    ok(json.load(open(cfgfile)).get("IncludeBots") is True, "the plugin's own settings survive")
    ok("Lineup capture on: throws go to http://127.0.0.1:7953/api/throw" in log_text(base, "sekret"), "the log says where throws go")
    # !name in the game: renames that player's newest capture still in Captures
    for n in ("first", "second"):
        call(base, "POST", "/api/throw", {"type": "smoke", "map": "de_mirage", "name": n, "game": {"steamid": "76561198000000007"}}, token="sekret")
    code, r = call(base, "POST", "/api/inbox/name", {"steamid": "76561198000000007", "name": "Window\u0007 smoke"}, token="sekret")
    names = [c["name"] for c in call(base, "GET", "/api/inbox", token="sekret")[1] if c.get("game", {}).get("steamid") == "76561198000000007"]
    ok(code == 200 and names == ["first", "Window smoke"], "!name renames the player's newest capture (control characters dropped): " + str(names))
    code, _ = call(base, "POST", "/api/inbox/name", {"steamid": "76561198000000008", "name": "x"}, token="sekret")
    code2, _ = call(base, "POST", "/api/inbox/name", {"steamid": "76561198000000007", "name": "x"})
    ok(code == 404 and code2 == 401, "nothing waiting for that player: 404; no token: 401")
    # /s jump, /s route after a /rec that could be either: the capture holds both versions
    who = "76561198000000009"
    route = {"type": "route", "map": "de_mirage", "name": "R", "game": {"steamid": who, "path": [[1, 2, 3, 0]]}, "t": {"length": 4}}
    jump = {"type": "jump", "map": "de_mirage", "name": "J", "game": {"steamid": who, "pos": [1, 2, 3]}}
    code, c = call(base, "POST", "/api/throw", {**route, "alt": jump}, token="sekret")
    call(base, "POST", "/api/throw", {"type": "smoke", "map": "de_mirage", "name": "later", "game": {"steamid": who}}, token="sekret")
    code, r = call(base, "POST", "/api/inbox/kind", {"steamid": who, "type": "jump"}, token="sekret")
    ok(code == 200 and r == {**jump, "id": c["id"], "at": c["at"], "alt": route}, "/s jump: the route becomes the jump, same capture: " + str(r))
    code, _ = call(base, "POST", "/api/inbox/kind", {"steamid": who, "type": "jump"}, token="sekret")
    code2, r = call(base, "POST", "/api/inbox/kind", {"id": c["id"], "type": "route"}, token="sekret")
    ok(code == 200 and code2 == 200 and r == {**route, "id": c["id"], "at": c["at"], "alt": jump}, "asking twice changes nothing; by id, and back again as it was")
    stored = [x for x in call(base, "GET", "/api/inbox", token="sekret")[1] if x["id"] == c["id"]]
    codes = [call(base, "POST", "/api/inbox/kind", b, token="sekret")[0] for b in ({"steamid": who, "type": "smoke"}, {"steamid": "1", "type": "jump"}, {"type": "jump"}, {"id": c["id"], "type": "x"})]
    ok(stored == [r] and codes == [404, 404, 400, 400], "kept in Captures; what it cannot be is refused: " + str(codes))
    hop = {"from": [0, 0, 0], "speed": 250, "to": [1, 2, 3]}
    old = {"pos": [0, 0, 0], "ang": [0, 0, 0], "land": [1, 2, 3], "hops": [hop]}
    before = call(base, "GET", "/api/db", token="sekret")
    call(base, "PUT", "/api/db", {"maps": {"de_mirage": {"jumps": [{"id": "jj", "name": "Window", "game": old}]}}}, token="sekret")
    new = {**old, "land": [1, 2, 4]}
    code, r = call(base, "POST", "/api/trainer/jump", {"id": "jj", "game": new}, token="sekret")
    j = call(base, "GET", "/api/db", token="sekret")[1]["maps"]["de_mirage"]["jumps"][0]
    codes = [call(base, "POST", "/api/trainer/jump", b, token="sekret")[0] for b in ({"id": "no", "game": new}, {"id": "jj", "game": {}}, {"id": "jj", "game": {**new, "hops": []}})]
    ok(code == 200 and j == {"id": "jj", "name": "Window", "game": new, "prev": old} and codes == [404, 400, 400], "/s in the trainer replaces a recording and keeps the one before: " + str((j, codes)))
    code, r = call(base, "POST", "/api/trainer/jump/swap", {"id": "jj"}, token="sekret")
    j = call(base, "GET", "/api/db", token="sekret")[1]["maps"]["de_mirage"]["jumps"][0]
    ok(code == 200 and r["earlier"] is True and r["swapped"] is True and j == {"id": "jj", "name": "Window", "game": old, "prev": new, "earlier": True}, "/undo goes back to the recording it replaced: " + str((code, j)))
    code, r = call(base, "POST", "/api/trainer/jump/swap", {"id": "jj"}, token="sekret")
    j = call(base, "GET", "/api/db", token="sekret")[1]["maps"]["de_mirage"]["jumps"][0]
    ok(code == 200 and r["earlier"] is False and j == {"id": "jj", "name": "Window", "game": new, "prev": old}, "and again to the newer one: " + str((code, j)))
    # /adjust + /s in the wallbang trainer: the same for a lineup, marked for the UI to move its markers
    wb_old = {"pos": [0, 0, 64], "ang": [0, 90, 0], "land": [0, 100, 64], "weapon": "weapon_ak47", "spray": [[0, 100, 64]]}
    wb_new = {**wb_old, "pos": [30, 0, 64]}
    call(base, "PUT", "/api/db", {"maps": {"de_mirage": {"lineups": [{"id": "wb", "type": "wallbang", "name": "Door", "throw": [0.1, 0.1], "land": [0.2, 0.2], "game": wb_old}]}}}, token="sekret")
    code, r = call(base, "POST", "/api/trainer/lineup", {"id": "wb", "game": wb_new}, token="sekret")
    l = call(base, "GET", "/api/db", token="sekret")[1]["maps"]["de_mirage"]["lineups"][0]
    codes = [call(base, "POST", "/api/trainer/lineup", b, token="sekret")[0] for b in ({"id": "no", "game": wb_new}, {"id": "wb", "game": {"pos": [1, 2, 3]}})]
    ok(code == 200 and l["game"] == wb_new and l["prev"] == wb_old and l["resync"] is True and l["throw"] == [0.1, 0.1] and codes == [404, 400],
       "/s after /adjust replaces a wallbang's recording, keeps the old one, marks it for the UI: " + str((code, codes)))
    code, r = call(base, "POST", "/api/trainer/lineup/swap", {"id": "wb"}, token="sekret")
    l = call(base, "GET", "/api/db", token="sekret")[1]["maps"]["de_mirage"]["lineups"][0]
    ok(code == 200 and r["earlier"] is True and l["game"] == wb_old and l["prev"] == wb_new, "/undo swaps a wallbang back: " + str(code))
    code, _ = call(base, "POST", "/api/trainer/jump/swap", {"id": "wb"}, token="sekret")
    ok(code == 404, "a lineup is not a jump")
    call(base, "PUT", "/api/db", {"maps": {"de_mirage": {"jumps": [{"id": "jj", "name": "Window", "game": old}]}}}, token="sekret")
    codes = [call(base, "POST", "/api/trainer/jump/swap", b, token="sekret")[0] for b in ({"id": "jj"}, {"id": "no"}, {})]
    ok(codes == [409, 404, 400], "nothing earlier, no such jump, no id: refused: " + str(codes))
    if before[0] == 200: call(base, "PUT", "/api/db", before[1], token="sekret")
    code, r = call(base, "POST", "/api/server/capture/install", token="sekret")
    ok(code == 409 and "stop the server" in r["error"], "no capture install while the server runs")

    # SharpTimer stays loaded for every preset (no restart on a switch); presets without it get a profile that hides it
    def stline(k):
        t = "\n" + open(os.path.join(csgo, "cfg/SharpTimer/config.cfg")).read()
        return t.split("\n" + k)[1].split()[0] if ("\n" + k) in t else None
    ok(os.path.isfile(os.path.join(plugins, "SharpTimer/SharpTimer.dll")) and stline("sharptimer_remove_damage") == "false" and stline("sharptimer_mode_custom_aa") == "12"
       and stline("sharptimer_default_mode") == "custom", "no preset: SharpTimer loaded, hidden (damage on, CS2 movement)")
    call(base, "POST", "/api/server/stop", token="sekret")
    code, st = call(base, "POST", "/api/presets/surf/launch", token="sekret")
    ok(code == 200 and os.path.isfile(os.path.join(plugins, "SharpTimer/SharpTimer.dll")) and os.path.isfile(os.path.join(plugins, "cs2-tags/cs2-tags.dll"))
       and not os.path.exists(os.path.join(plugins, "disabled/SharpTimer")), "Surf: SharpTimer and cs2-tags loaded")
    ok(stline("sharptimer_remove_damage") == "true" and stline("sharptimer_mode_custom_aa") == "150", "Surf: SharpTimer active, movement from the preset's difficulty")
    stc = open(os.path.join(csgo, "cfg/SharpTimer/config.cfg")).read()
    ok("sharptimer_enable_strafesync_hud                    false" in stc and "sharptimer_rank_enabled" in stc and "false" in stc.split("sharptimer_rank_enabled")[1].split("\n")[0],
       "SharpTimer config: sync and ranks off from the preset")
    wait(lambda: "Server started" in log_text(base, "sekret").split("Gamemode Surf")[-1], 5, "surf up")
    call(base, "POST", "/api/server/players", {"map": "surf_x", "players": [{"steamid": "76561198000000001", "name": "Kev"}]}, token="sekret")
    code, st = call(base, "POST", "/api/presets/practice/launch", token="sekret")
    ok(code == 200 and st.get("launch") == "switch" and not st.get("rejoin") and os.path.isfile(os.path.join(plugins, "SharpTimer/SharpTimer.dll")),
       "Surf to Practice with a player on: live switch, no restart, SharpTimer stays loaded")
    told = lambda t: 'got: sharptimer_remove_damage false' in t and 'got: sharptimer_mode_custom_aa 12' in t and "got: sv_timebetweenducks 0.4" in t and "got: changelevel" in t
    wait(lambda: told(log_text(base, "sekret")), 5, "switch commands echoed")
    lt = log_text(base, "sekret")
    ok('got: sharptimer_remove_damage false' in lt and 'got: sharptimer_mode_custom_aa 12' in lt and "got: sv_timebetweenducks 0.4" in lt
       and lt.index('got: sharptimer_remove_damage false') < lt.rindex("got: changelevel"), "SharpTimer told before the map change: damage back, CS2 movement, crouch")
    ok(stline("sharptimer_remove_damage") == "false" and stline("sharptimer_enable_strafesync_hud") == "false", "and its config.cfg has the hidden profile for the next map loads")
    # a restart (more player slots) with a player on: warned in chat, and the page rejoins
    code, r = call(base, "PUT", "/api/presets/surf", {"maxPlayers": 32}, token="sekret")
    code, st = call(base, "POST", "/api/presets/surf/launch", token="sekret")
    ok(st.get("launch") == "restart" and st.get("rejoin") is True and "got: say Switching to Surf: the server restarts" in log_text(base, "sekret"),
       "a restart (more player slots) with a player on: warned in chat, and the page is told to rejoin")
    wait(lambda: log_text(base, "sekret").count("Server started") >= 3, 5, "surf up again")

    # players reported by the plugin, admins written for CounterStrikeSharp and reloaded live
    ME, BOT = "76561198000000001", "76561198000000002"
    admins_file = os.path.join(csgo, "addons/counterstrikesharp/configs/admins.json")
    json.dump({"hand": {"identity": "76561198000000099", "flags": ["@css/root"]}}, open(admins_file, "w"))
    code, _ = call(base, "POST", "/api/server/players", {"map": "de_dust2", "players": [
        {"name": "Kev\u0007", "steamid": ME, "canRecord": False, "recording": "off"}, {"name": "x", "steamid": "123", "recording": "off"}]}, token="sekret")
    st = call(base, "GET", "/api/server", token="sekret")[1]
    ok(code == 200 and st["players"]["map"] == "de_dust2" and [p["steamid"] for p in st["players"]["list"]] == [ME] and st["players"]["list"][0]["name"] == "Kev",
       "players list stored; bad SteamIDs dropped, control characters stripped")
    code, r = call(base, "PUT", f"/api/server/admins/{ME}", {"name": "Kev", "level": "lineups"}, token="sekret")
    ok(code == 200 and r["admins"][0]["steamid"] == ME and r["admins"][0]["level"] == "lineups", "admin added")
    aj = json.load(open(admins_file))
    ok(aj.get(f"cs2m:{ME}", {}).get("flags") == ["@cs2m/lineups"] and "hand" in aj, "admins.json has the manager's entry and keeps the hand-written one")
    wait(lambda: "got: css_cs2m_reload_admins" in log_text(base, "sekret"), 3, "reload command")
    ok("got: css_cs2m_reload_admins" in log_text(base, "sekret"), "running server was told to reload admins")
    call(base, "PUT", f"/api/server/admins/{ME}", {"level": "full"}, token="sekret")
    ok(json.load(open(admins_file))[f"cs2m:{ME}"]["flags"] == ["@css/root", "@cs2m/lineups"], "full admin gets @css/root")
    for bad, why in [("123", "short SteamID"), ("7656119800000000x", "non-digits")]:
        code, _ = call(base, "PUT", f"/api/server/admins/{bad}", {"level": "full"}, token="sekret"); ok(code == 400, "rejected: " + why)
    code, _ = call(base, "PUT", f"/api/server/admins/{BOT}", {"level": "god"}, token="sekret"); ok(code == 400, "rejected: unknown level")

    # private server: everyone on the list may join, the plugin is told to check who is in, turned-away players are kept
    access = os.path.join(csgo, "addons/counterstrikesharp/configs/plugins/CaptureThrows/access.json")
    FRIEND = "76561198000000003"
    call(base, "PUT", f"/api/server/admins/{FRIEND}", {"name": "Pal", "level": "player"}, token="sekret")
    ok(json.load(open(access)) == {"private": True, "allowed": [ME, FRIEND]} and f"cs2m:{FRIEND}" not in json.load(open(admins_file)),
       "private by default: access.json lists admins and players; a player is no CounterStrikeSharp admin")
    code, r = call(base, "PUT", "/api/server/config", {"private": False}, token="sekret")
    ok(code == 200 and r["config"]["private"] is False and json.load(open(access))["private"] is False, "private can be switched off")
    wait(lambda: "got: css_cs2m_access" in log_text(base, "sekret"), 3, "access command")
    ok("got: css_cs2m_access" in log_text(base, "sekret"), "running server was told to check who is in")
    call(base, "PUT", "/api/server/config", {"private": True}, token="sekret")
    call(base, "POST", "/api/server/players", {"map": "de_dust2", "players": [], "turnedAway": [{"steamid": "76561198000000044", "name": "stranger", "at": 5}, {"steamid": "x"}]}, token="sekret")
    ta = call(base, "GET", "/api/server", token="sekret")[1]["players"]["turnedAway"]
    ok(ta == [{"steamid": "76561198000000044", "name": "stranger", "at": 5}], "turned-away players reported by the plugin show in the status: " + json.dumps(ta))
    call(base, "DELETE", f"/api/server/admins/{FRIEND}", token="sekret")
    call(base, "PUT", f"/api/server/admins/{BOT}", {"name": "Two"}, token="sekret")
    call(base, "DELETE", f"/api/server/admins/{ME}", token="sekret")
    aj = json.load(open(admins_file))
    ok(f"cs2m:{ME}" not in aj and f"cs2m:{BOT}" in aj and "hand" in aj, "removed admin is gone from admins.json")
    ok([a["steamid"] for a in json.load(open(os.path.join(data, "admins.json")))] == [BOT], "the manager keeps its list in admins.json in the data dir")
    call(base, "POST", "/api/server/stop", token="sekret")
    ok(call(base, "GET", "/api/server", token="sekret")[1]["players"] is None, "players are cleared when the server stops")
    call(base, "PUT", "/api/server/config", {"captureOpen": True}, token="sekret")
    call(base, "POST", "/api/server/start", token="sekret"); wait(lambda: "every player can record" in log_text(base, "sekret"), 5, "open start")
    ok(json.load(open(cfgfile))["RequireAdmin"] is False, "Everyone can record: written to the plugin config at start")
    call(base, "POST", "/api/server/stop", token="sekret")

    # switched off: start removes the line, so the server runs without plugins
    code, _ = call(base, "PUT", "/api/server/config", {"capture": False}, token="sekret")
    ok(code == 200, "capture can be switched off")
    call(base, "POST", "/api/server/start", token="sekret"); wait(lambda: "Server started" in log_text(base, "sekret").split("Removed Metamod")[-1], 5, "server output")
    ok("addons/metamod" not in open(gi).read() and open(gi).read() == GAMEINFO, "off: gameinfo.gi is back to the original")
    ok(call(base, "GET", "/api/server", token="sekret")[1]["capture"]["gameinfo"] is False, "status shows the line is gone")
    call(base, "POST", "/api/server/stop", token="sekret")
finally:
    p.terminate(); p.wait(5)

httpd.shutdown(); shutil.rmtree(work, ignore_errors=True)
print("\nFAILED" if fails else "\nall passed"); sys.exit(1 if fails else 0)
