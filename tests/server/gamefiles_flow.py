#!/usr/bin/env python3
"""Game files from the CS2 on this PC (gamefiles.rs) end to end, with a fake CS2 client, fake SteamCMD and fake server.
Run from the repo root:  python3 tests/server/gamefiles_flow.py target/debug/cs2-manager
Checks: setup links .vpk files and copies the rest; the client never changes (path, inode, links, size, times, content);
a start follows a CS2 update; Steam still updating refuses a start; a switch to a separate copy and back; moving the
server to another drive (a copy, links kept) and on the same drive (a rename); a switch or move is refused until it is
confirmed, and its plan says what it deletes and moves; the Windows way keeps a separate copy's files of the same build."""
import hashlib, json, os, shutil, subprocess, sys, tempfile, time, urllib.error, urllib.parse, urllib.request
BIN = os.path.abspath(sys.argv[1]); HERE = os.path.dirname(os.path.abspath(__file__)); FAKE = os.path.join(HERE, "fake-steamcmd.sh")
fails = 0
def ok(c, m):
    global fails
    print(("ok   " if c else "FAIL ") + m)
    if not c: fails += 1
def call(method, path, body=None):
    r = urllib.request.Request(base + path, method=method, data=None if body is None else json.dumps(body).encode(), headers={"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(r) as x: return x.status, json.loads(x.read() or b"null")
    except urllib.error.HTTPError as e:
        raw = e.read()
        try: return e.code, json.loads(raw or b"null")
        except ValueError: return e.code, {"error": raw.decode(errors="replace")}
    except urllib.error.URLError: return 0, None
def wait(pred, secs, what):
    t = time.time() + secs
    while time.time() < t:
        v = pred()
        if v: return v
        time.sleep(0.15)
    ok(False, "timed out: " + what); return None
def status(): return call("GET", "/api/server")[1]
def log_text(): return "\n".join(l["text"] for l in call("GET", "/api/server/log?since=0")[1]["lines"])
def job(body):
    code, s = call("POST", "/api/server/install", body)
    if code != 200: ok(False, f"install refused: {s}"); return status()
    return wait(lambda: (lambda s: s if not s["installing"] else None)(status()), 30, "install job")
def plan(**q): return call("GET", "/api/server/install/plan?" + urllib.parse.urlencode(q))[1]
def snapshot(d):
    out = {}
    for root, dirs, files in os.walk(d):
        for f in files:
            p = os.path.join(root, f); st = os.lstat(p)
            out[os.path.relpath(p, d)] = (st.st_ino, st.st_nlink, st.st_size, st.st_mtime_ns, st.st_ctime_ns, hashlib.sha1(open(p, "rb").read()).hexdigest())
    return out
def links(d):
    return sorted(os.path.relpath(os.path.join(r, f), d) for r, ds, fs in os.walk(d) for f in fs + ds if os.path.islink(os.path.join(r, f)))
def put(p, data):  # how Steam changes a file: a new file renamed over the old one
    os.makedirs(os.path.dirname(p), exist_ok=True); open(p + ".new", "wb").write(data); os.replace(p + ".new", p)

work = tempfile.mkdtemp(prefix="cs2m-gamefiles-"); data = os.path.join(work, "data"); inst = os.path.join(work, "server files")
lib = os.path.join(work, "SteamLibrary", "steamapps"); client = os.path.join(lib, "common", "Counter-Strike Global Offensive")
ACF = '"AppState"\n{\n\t"appid"\t\t"730"\n\t"StateFlags"\t\t"%s"\n\t"installdir"\t\t"Counter-Strike Global Offensive"\n\t"buildid"\t\t"27459479"\n\t"InstalledDepots"\n\t{\n\t\t"2347770"\n\t\t{\n\t\t}\n\t\t"2347771"\n\t\t{\n\t\t}\n\t\t"2347773"\n\t\t{\n\t\t}\n\t}\n}\n'
# the fake client: the fake server program from fake-steamcmd.sh, plus game content
subprocess.run(["bash", FAKE, "+force_install_dir", client, "+login", "anonymous", "+app_update", "730", "+quit"], capture_output=True)
for rel, body in [("game/csgo/pak01_000.vpk", os.urandom(200_000)), ("game/csgo/pak01_dir.vpk", b"DIR"), ("game/csgo/maps/de_dust2.vpk", os.urandom(50_000)),
                  ("game/csgo/gameinfo.gi", b'"GameInfo"\n{\n\tFileSystem\n\t{\n\t\tSearchPaths\n\t\t{\n\t\t\tGame_LowViolence\tcsgo_lv\n\t\t\tGame\tcsgo\n\t\t}\n\t}\n}\n'),
                  ("game/csgo/steam.inf", b"ClientVersion=1\nPatchVersion=1.42.0.2\n"), ("game/csgo/cfg/server.cfg", b"// client's server.cfg\n"),
                  ("game/csgo/cfg/gamemode_competitive.cfg", b"mp_maxrounds 24\n"), ("game/csgo/replays/match.dem", b"demo"), ("game/bin/linuxsteamrt64/cs2", b"elf")]:
    put(os.path.join(client, rel), body)
open(os.path.join(lib, "appmanifest_730.acf"), "w").write(ACF % "4")

port = 7971; base = f"http://127.0.0.1:{port}"
env = dict(os.environ, CS2M_NEED_GB="0", CS2M_DISTRO="arch", CS2M_CS2_CLIENT=client, CS2M_UPDATE_CHECK="0")
proc = subprocess.Popen([BIN, "--data-dir", data, "--bind", f"127.0.0.1:{port}"], env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
try:
    wait(lambda: call("GET", "/api/health")[0] == 200, 5, "daemon up")
    s = status(); c2 = s["gameFiles"]["cs2"]
    ok(c2 and c2["dir"] == client and c2["problem"] is None and c2["version"] == "1.42.0.2", f"the CS2 on this PC is found and usable: {c2}")
    ok(s["gameFiles"]["source"] == "download", "a new install still defaults to a separate copy until the user picks")
    call("PUT", "/api/server/config", {"installDir": inst, "steamcmd": FAKE, "capture": False, "autoUpdate": False})
    before = snapshot(client)

    s = job({"gameFiles": "cs2", "plugin": False})
    ok(s["installed"] and not s["install"]["error"], f"setup from CS2 finished: {s['install']['error']}")
    ok(s["install"]["steps"] == ["Check your CS2", "Link the game files"] and s["install"]["step"] == 1, f"its steps: {s['install']['steps']}")
    ok(s["gameFiles"]["source"] == "cs2" and s["gameFiles"]["version"] == "1.42.0.2" and s["gameFiles"]["linkedFrom"], "status: linked to CS2 1.42.0.2")
    ok(links(inst) == sorted(["game/csgo/pak01_000.vpk", "game/csgo/pak01_dir.vpk", "game/csgo/maps/de_dust2.vpk"]), f"only the .vpk files are links: {links(inst)}")
    ok(os.readlink(os.path.join(inst, "game/csgo/pak01_000.vpk")) == os.path.join(client, "game/csgo/pak01_000.vpk"), "a link points at the client's file")
    ok(all(os.path.isfile(os.path.join(inst, p)) and not os.path.islink(os.path.join(inst, p)) for p in ["game/cs2.sh", "game/csgo/gameinfo.gi", "game/csgo/cfg/server.cfg", "game/bin/linuxsteamrt64/cs2"]),
       "the program, gameinfo.gi and cfg are the server's own copies")
    ok(not os.path.exists(os.path.join(inst, "game/csgo/replays")), "the client's replays are not taken")
    ok(snapshot(client) == before, "the client is unchanged after setup")
    ok(call("POST", "/api/server/install", {"gameFiles": "nonsense"})[0] in (400, 409), "an unknown game files choice is refused")

    code, s = call("POST", "/api/server/start")
    wait(lambda: "FAKE-CS2 args" in log_text(), 10, "server output"); ok(code == 200 and "FAKE-CS2 args" in log_text(), "the server starts from the linked files")
    # the manager writes its own lines into server.cfg; they must stay in the server's copy
    open(os.path.join(inst, "game/csgo/cfg/server.cfg"), "a").write("// manager line\n")
    call("POST", "/api/server/stop"); wait(lambda: not status()["running"], 15, "stop")
    ok(snapshot(client) == before, "the client is unchanged after a server run")

    # CS2 updates in Steam: a changed .vpk, a new one, one gone, a new version
    put(os.path.join(client, "game/csgo/pak01_000.vpk"), os.urandom(210_000)); put(os.path.join(client, "game/csgo/pak01_001.vpk"), b"NEW")
    os.remove(os.path.join(client, "game/csgo/maps/de_dust2.vpk")); put(os.path.join(client, "game/csgo/steam.inf"), b"ClientVersion=1\nPatchVersion=1.42.0.3\n")
    put(os.path.join(client, "game/csgo/cfg/gamemode_competitive.cfg"), b"mp_maxrounds 30\n")
    before = snapshot(client)
    code, s = call("POST", "/api/server/start")
    wait(lambda: "CS2 1.42.0.3 now" in log_text(), 10, "sync message"); ok("CS2 1.42.0.3 now" in log_text(), "a start brings the server to the client's new version")
    ok("game/csgo/pak01_001.vpk" in links(inst) and not os.path.lexists(os.path.join(inst, "game/csgo/maps/de_dust2.vpk")), "new .vpk linked, removed one gone")
    ok(open(os.path.join(inst, "game/csgo/cfg/gamemode_competitive.cfg")).read() == "mp_maxrounds 30\n", "changed cfg copied again")
    ok("// manager line" in open(os.path.join(inst, "game/csgo/cfg/server.cfg")).read(), "the server's own server.cfg is kept")
    call("POST", "/api/server/stop"); wait(lambda: not status()["running"], 15, "stop")
    ok(snapshot(client) == before, "the client is unchanged after following its update")

    open(os.path.join(lib, "appmanifest_730.acf"), "w").write(ACF % "6")
    code, s = call("POST", "/api/server/start")
    ok(code == 409 and "not finished" in (s or {}).get("error", ""), f"while Steam is still updating CS2, Start says so: {(s or {}).get('error')}")
    open(os.path.join(lib, "appmanifest_730.acf"), "w").write(ACF % "4")

    code, s = call("POST", "/api/server/install", {"gameFiles": "download"})
    ok(code == 409 and "confirm" in s.get("error", ""), f"a switch is refused until it is confirmed: {s}")
    code, s = call("PUT", "/api/server/config", {"gameFiles": "download"})
    ok(code == 400 and status()["gameFiles"]["source"] == "cs2", f"and the setting alone cannot switch an installed server: {s}")
    p = plan(gameFiles="download")
    ok(p["confirm"] and any("Deletes the 3 links" in l for l in p["lines"]), f"the plan says the links go: {p}")
    ok(plan(gameFiles="cs2") == {"confirm": False, "lines": []}, "nothing to confirm when nothing switches")
    s = job({"gameFiles": "download", "confirm": True})
    ok(s["installed"] and not s["install"]["error"] and s["install"]["steps"] == ["Get SteamCMD", "Download the server"], f"switch to a separate copy: {s['install']['error']}")
    ok(links(inst) == [] and not os.path.exists(os.path.join(inst, "cs2m-gamefiles.json")), "no links left; SteamCMD downloads those files")
    ok("links to CS2's files removed" in log_text(), "the log says the links were removed")
    # what SteamCMD would have downloaded: real .vpk files
    for rel in ["game/csgo/pak01_000.vpk", "game/csgo/pak01_dir.vpk", "game/csgo/pak01_001.vpk"]:
        shutil.copyfile(os.path.join(client, rel), os.path.join(inst, rel))
    p = plan(gameFiles="cs2")
    ok(p["confirm"] and any(l.startswith("Deletes 3 of the separate copy's game files") for l in p["lines"]) and any("SteamCMD stops" in l for l in p["lines"]), f"the plan says the copy's files become links: {p}")
    s = job({"gameFiles": "cs2", "confirm": True})
    ok("that space is free" in log_text(), "the log says the space is free")
    ok(s["gameFiles"]["source"] == "cs2" and len(links(inst)) == 3 and not s["install"]["error"], f"and back to the CS2 on this PC: {s['install']['error']}, links {links(inst)}")
    ok(snapshot(client) == before, "the client is unchanged after switching both ways")
    st = status()
    ok(not any("70 GB" in w for w in st["warnings"]), "no disk space warning for linked files")

    # moving the server: on the same drive (a rename), then to another (/dev/shm is its own filesystem: a copy)
    shm = tempfile.mkdtemp(prefix="cs2m-move-", dir="/dev/shm") if os.path.isdir("/dev/shm") else None
    ok(call("POST", "/api/server/install", {"installDir": os.path.join(inst, "sub"), "confirm": True})[0] == 409, "a move into the server's own folder is refused")
    p = plan(installDir=os.path.join(inst, "sub"))
    ok(not p["confirm"] and "inside" in p.get("error", ""), f"and its plan says why instead of asking: {p}")
    busy = os.path.join(work, "busy"); os.makedirs(busy); open(os.path.join(busy, "x"), "w").write("x")
    code, s = call("POST", "/api/server/install", {"installDir": busy, "confirm": True})
    ok(code == 409 and "not empty" in s.get("error", ""), f"a move into a folder with files is refused: {s}")
    ok(call("GET", "/api/server/space?dir=" + urllib.parse.quote(work))[1]["freeGb"] is not None, "free space for a typed folder")
    for to, how in [(os.path.join(work, "moved", "srv"), "moved")] + ([(os.path.join(shm, "srv"), "copied")] if shm else []):
        mine = open(os.path.join(inst, "game/csgo/cfg/server.cfg")).read()
        p = plan(installDir=to)
        ok(p["confirm"] and any(("(the same drive: at once)" if how == "moved" else f"then deletes {inst}") in l for l in p["lines"]), f"{how}: the plan says so: {p}")
        code, _ = call("POST", "/api/server/install", {"installDir": to})
        ok(code == 409, f"{how}: refused until confirmed")
        s = job({"gameFiles": "cs2", "installDir": to, "confirm": True})
        ok(not s["install"]["error"] and s["install"]["steps"] == ["Check your CS2", "Link the game files", "Move the server files"], f"{how}: move job {s['install']['error']} {s['install']['steps']}")
        ok(s["config"]["installDir"] == to and s["installed"] and not os.path.exists(inst), f"{how}: the server is in {to}, the old folder is gone")
        ok(f"Server files {how} to {to}" in log_text(), f"{how}: the log says so")
        ok(len(links(to)) == 3 and os.readlink(os.path.join(to, "game/csgo/pak01_000.vpk")) == os.path.join(client, "game/csgo/pak01_000.vpk"), f"{how}: the links still point at the client")
        ok(open(os.path.join(to, "game/csgo/cfg/server.cfg")).read() == mine, f"{how}: the server's own files came along")
        inst = to
    code, _ = call("POST", "/api/server/start")
    wait(lambda: status()["running"], 10, "start after the move"); ok(code == 200 and status()["running"], "the moved server starts")
    call("POST", "/api/server/stop"); wait(lambda: not status()["running"], 15, "stop")
    s = job({"gameFiles": "download", "installDir": os.path.join(work, "dl", "srv"), "confirm": True})
    ok(not s["install"]["error"] and s["install"]["steps"] == ["Move the server files", "Get SteamCMD", "Download the server"] and links(s["config"]["installDir"]) == [],
       f"to a separate copy in another folder: moved first, then downloaded there: {s['install']['error']} {s['install']['steps']}")
    ok(snapshot(client) == before, "the client is unchanged after the moves")
    proc.terminate(); proc.wait(5)

    # The Windows way, played on Linux: CS2's Windows server reads no data through a linked .vpk, so there every file is
    # copied (CS2M_GAMEFILES_COPY=1 does the same here). A folder an older version linked becomes copies at the next start.
    def daemon(copy, d):
        e = dict(env, CS2M_GAMEFILES_COPY="1") if copy else env
        p = subprocess.Popen([BIN, "--data-dir", d, "--bind", f"127.0.0.1:{port}"], env=e, stdout=subprocess.DEVNULL, stderr=subprocess.STDOUT)
        wait(lambda: call("GET", "/api/health")[0] == 200, 5, "daemon up"); return p
    data2 = os.path.join(work, "data2"); inst2 = os.path.join(work, "server two")
    proc = daemon(False, data2)
    call("PUT", "/api/server/config", {"installDir": inst2, "steamcmd": FAKE, "capture": False, "autoUpdate": False})
    s = job({"gameFiles": "cs2"})
    ok(not s["install"]["error"] and len(links(inst2)) == 3, f"linked first, as an older Windows version did: {s['install']['error']}")
    proc.terminate(); proc.wait(5)
    proc = daemon(True, data2)
    ok(status()["gameFiles"]["links"] is False, "the status says the files are copies")
    code, _ = call("POST", "/api/server/start"); wait(lambda: status()["running"], 10, "start")
    p0 = os.path.join(inst2, "game/csgo/pak01_000.vpk")
    ok(code == 200 and links(inst2) == [] and os.path.isfile(p0) and open(p0, "rb").read() == open(os.path.join(client, "game/csgo/pak01_000.vpk"), "rb").read(),
       "the start replaced the links with copies")
    ok("copied from CS2" in log_text(), "the log says they were copied")
    call("POST", "/api/server/stop"); wait(lambda: not status()["running"], 15, "stop")
    put(os.path.join(client, "game/csgo/pak01_009.vpk"), b"NEW")
    cb = snapshot(client)
    s = job({"gameFiles": "cs2"})
    p9 = os.path.join(inst2, "game/csgo/pak01_009.vpk")
    ok(not s["install"]["error"] and s["install"]["steps"] == ["Check your CS2", "Copy the game files"], f"Update from CS2 copies: {s['install']['error']} {s['install']['steps']}")
    ok(os.path.isfile(p9) and not os.path.islink(p9) and open(p9, "rb").read() == b"NEW", "a new .vpk is copied")
    ok(snapshot(client) == cb, "the client is unchanged by the copies")
    proc.terminate(); proc.wait(5)

    # The Windows way from a separate copy of the same CS2 build: its .vpk files are the same, so they stay (no copy,
    # same inode) and only take CS2's times; the space check counts what the folder grows by, not all of it.
    data3 = os.path.join(work, "data3"); inst3 = os.path.join(work, "server three")
    proc = daemon(True, data3)
    call("PUT", "/api/server/config", {"installDir": inst3, "steamcmd": FAKE, "capture": False, "autoUpdate": False})
    s = job({})
    for root, ds, fs in os.walk(os.path.join(client, "game")):
        for fn in fs:
            src = os.path.join(root, fn); dst = os.path.join(inst3, os.path.relpath(src, client))
            if not os.path.exists(dst): os.makedirs(os.path.dirname(dst), exist_ok=True); shutil.copyfile(src, dst)
    os.makedirs(os.path.join(inst3, "steamapps"), exist_ok=True)
    open(os.path.join(inst3, "steamapps", "appmanifest_730.acf"), "w").write(ACF % "4")
    ino = {r: os.stat(os.path.join(inst3, r)).st_ino for r in ["game/csgo/pak01_000.vpk", "game/csgo/pak01_009.vpk"]}
    p = plan(gameFiles="cs2")
    ok(p["confirm"] and any(l.startswith("Keeps ") and "the same as your CS2's" in l for l in p["lines"]), f"the plan says the same files stay: {p}")
    s = job({"gameFiles": "cs2", "confirm": True})
    ok(not s["install"]["error"] and "kept (the separate copy's" in log_text(), f"the switch kept them: {s['install']['error']}")
    ok(all(os.stat(os.path.join(inst3, r)).st_ino == i for r, i in ino.items()), "the same files, not copies")
    ok(all(os.stat(os.path.join(inst3, r)).st_mtime_ns == os.stat(os.path.join(client, r)).st_mtime_ns for r in ino), "with CS2's times now")
    ok(not os.path.exists(os.path.join(inst3, "steamapps", "appmanifest_730.acf")), "SteamCMD's record is gone")
    ok(snapshot(client) == cb, "the client is unchanged")
finally:
    proc.terminate(); proc.wait(5)
    shutil.rmtree(work, ignore_errors=True)
    if 'shm' in dir() and shm: shutil.rmtree(shm, ignore_errors=True)
print("all passed" if fails == 0 else f"{fails} failed")
sys.exit(1 if fails else 0)
