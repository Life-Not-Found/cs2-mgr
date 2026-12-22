#!/usr/bin/env python3
"""The Windows build under Wine: "Use the CS2 you play on" when Windows refuses links. CS2M_LINKS_ADMIN=1 makes the
manager's own links fail as they do without Developer Mode, so it starts itself as admin (ShellExecuteEx, runas) and
that helper makes them. Wine runs it without a prompt. Run from the repo root:
   python3 tests/server/win/links_flow.py dist/cs2-mgr.exe"""
import json, os, shutil, subprocess, sys, tempfile, time, urllib.request, urllib.error
EXE = os.path.abspath(sys.argv[1])
fails = 0
def ok(c, m):
    global fails
    print(("ok   " if c else "FAIL ") + m)
    if not c: fails += 1
work = tempfile.mkdtemp(prefix="cs2m-winlinks-")
lib = os.path.join(work, "SteamLibrary/steamapps"); client = os.path.join(lib, "common/Counter-Strike Global Offensive")
for rel, body in [("game/csgo/pak01_000.vpk", b"PAK" * 1000), ("game/csgo/pak01_dir.vpk", b"DIR"), ("game/csgo/maps/de_dust2.vpk", b"DUST"),
                  ("game/csgo/gameinfo.gi", b"GameInfo\n"), ("game/csgo/steam.inf", b"PatchVersion=1.42.0.2\n"), ("game/bin/win64/cs2.exe", b"MZ")]:
    os.makedirs(os.path.dirname(os.path.join(client, rel)), exist_ok=True); open(os.path.join(client, rel), "wb").write(body)
open(os.path.join(lib, "appmanifest_730.acf"), "w").write('"AppState"\n{\n\t"StateFlags"\t\t"4"\n\t"installdir"\t\t"Counter-Strike Global Offensive"\n\t"buildid"\t\t"1"\n\t"InstalledDepots"\n\t{\n\t\t"2347770"\n\t\t{\n\t\t}\n\t\t"2347771"\n\t\t{\n\t\t}\n\t}\n}\n')
inst = os.path.join(work, "server files")
win = lambda p: "Z:" + p.replace("/", "\\")
port = 7942; base = f"http://127.0.0.1:{port}"
env = dict(os.environ, WINEPREFIX=os.path.join(work, "prefix"), WINEDEBUG="-all", CS2M_NEED_GB="0", CS2M_UPDATE_CHECK="0", CS2M_CS2_CLIENT=win(client), CS2M_LINKS_ADMIN="1")
def call(method, path, body=None):
    r = urllib.request.Request(base + path, method=method, data=None if body is None else json.dumps(body).encode(), headers={"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=30) as x: return x.status, json.loads(x.read() or b"null")
    except urllib.error.HTTPError as e:
        raw = e.read()
        try: return e.code, json.loads(raw or b"null")
        except ValueError: return e.code, {"error": raw.decode(errors="replace")}
    except (OSError, ValueError): return 0, None
def wait(pred, secs):
    t = time.time() + secs
    while time.time() < t:
        if pred(): return True
        time.sleep(0.3)
    return False
def log(): return [l["text"] for l in (call("GET", "/api/server/log?since=0")[1] or {}).get("lines", [])]
proc = subprocess.Popen(["wine", EXE, "--data-dir", win(os.path.join(work, "data")), "--bind", f"127.0.0.1:{port}"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    ok(wait(lambda: call("GET", "/api/health")[0] == 200, 60), "the manager runs under Wine")
    s = call("GET", "/api/server")[1]
    ok(s["gameFiles"]["cs2"] and not s["gameFiles"]["cs2"]["problem"], f"the Windows CS2 stand-in is found: {s['gameFiles']['cs2']}")
    call("PUT", "/api/server/config", {"installDir": win(inst), "autoUpdate": False, "capture": False})
    code, s = call("POST", "/api/server/install", {"gameFiles": "cs2"}); ok(code == 200, "setup started")
    ok(wait(lambda: not call("GET", "/api/server")[1]["installing"], 60), "setup ended")
    s = call("GET", "/api/server")[1]
    ok(not s["install"]["error"], f"setup finished: {s['install']['error']}")
    ok(any("asks you once now to allow 3 links" in l for l in log()) and any("3 links made as admin" in l for l in log()), "the links went through the admin helper")
    # Wine keeps a Windows symlink as an empty file named <name> plus one character, with the link in the
    # user.WINEREPARSE attribute (tag IO_REPARSE_TAG_SYMLINK, target path in UTF-16)
    for rel in ["game/csgo/pak01_000.vpk", "game/csgo/pak01_dir.vpk", "game/csgo/maps/de_dust2.vpk"]:
        d, name = os.path.split(os.path.join(inst, rel))
        got = [f for f in os.listdir(d) if f.startswith(name) and len(f) == len(name) + 1]
        rp = os.getxattr(os.path.join(d, got[0]), "user.WINEREPARSE") if got else b""
        ok(rp[:4] == bytes.fromhex("0c0000a0") and rel.split("/")[-1].encode("utf-16-le") in rp, f"{rel}: a Windows symlink to the client's file")
    ok(os.path.isfile(os.path.join(inst, "game/csgo/gameinfo.gi")) and not os.path.islink(os.path.join(inst, "game/csgo/gameinfo.gi")), "gameinfo.gi is a copy")
    ok(not os.path.exists(os.path.join(inst, "cs2m-links.json")), "no job file left")
    ok(not any("/" in l for l in log() if l.startswith("Using CS2")), "paths shown with Windows separators: " + next((l for l in log() if l.startswith("Using CS2")), ""))
    # a Windows PC: replacing existing links failed with "file already exists" (os error 183). Point the server at a
    # second copy of CS2, so every link is replaced.
    call("POST", "/api/quit"); time.sleep(2); proc.kill(); subprocess.run(["wineserver", "-k"], env=env)
    client2 = client + " copy"; shutil.copytree(client, client2)
    env["CS2M_CS2_CLIENT"] = win(client2)
    proc = subprocess.Popen(["wine", EXE, "--data-dir", win(os.path.join(work, "data")), "--bind", f"127.0.0.1:{port}"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    ok(wait(lambda: call("GET", "/api/health")[0] == 200, 60), "the manager runs again")
    code, s = call("POST", "/api/server/install", {"gameFiles": "cs2"}); ok(code == 200, "Update from CS2 started")
    ok(wait(lambda: not call("GET", "/api/server")[1]["installing"], 60), "it ended")
    s = call("GET", "/api/server")[1]
    ok(not s["install"]["error"] and any("3 links made as admin" in l for l in log()[-6:]), f"every existing link was replaced: {s['install']['error']}")
    d, name = os.path.split(os.path.join(inst, "game/csgo/pak01_dir.vpk"))
    got = [f for f in os.listdir(d) if f.startswith(name) and len(f) == len(name) + 1]
    ok(len(got) == 1 and "copy".encode("utf-16-le") in os.getxattr(os.path.join(d, got[0]), "user.WINEREPARSE"), "and points at the second copy")
finally:
    lines = log(); call("POST", "/api/quit"); time.sleep(2); proc.kill()
    subprocess.run(["wineserver", "-k"], env=env)
    if fails: print("\n".join(lines[-20:]))
    if not os.environ.get("KEEP"): shutil.rmtree(work, ignore_errors=True)
    else: print("kept", work)
print(f"\n{fails} failed" if fails else "\nall passed"); sys.exit(1 if fails else 0)
