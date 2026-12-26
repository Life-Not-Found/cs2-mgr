#!/usr/bin/env python3
"""The Windows build under Wine: commands reach the server (over RCON, as with the real one; the console when RCON is
not up), its output and answers come back, and Stop ends it with quit. Needs wine and a stand-in server built from
fake-cs2.c (see its header; build it with -mwindows too, as cs2.exe is a windowed program). Run from the repo root:
   python3 tests/server/win/console_flow.py dist/cs2-mgr.exe path/to/fake-cs2.exe"""
import json, os, shutil, subprocess, sys, tempfile, time, urllib.request, urllib.error
EXE, FAKE = map(os.path.abspath, sys.argv[1:3])
fails = 0
def ok(c, m):
    global fails
    print(("ok   " if c else "FAIL ") + m)
    if not c: fails += 1
work = tempfile.mkdtemp(prefix="cs2m-win-"); inst = os.path.join(work, "install dir")
os.makedirs(os.path.join(inst, "game/bin/win64")); shutil.copy(FAKE, os.path.join(inst, "game/bin/win64/cs2.exe"))
win = lambda p: "Z:" + p.replace("/", "\\")
port = 7941; base = f"http://127.0.0.1:{port}"
env = dict(os.environ, **({"CS2M_NO_PTY": "1"} if os.environ.get("PIPES") else {}), WINEPREFIX=os.path.join(work, "prefix"), WINEDEBUG="-all", CS2M_NEED_GB="0", CS2M_UPDATE_CHECK="0")
def call(method, path, body=None):
    r = urllib.request.Request(base + path, method=method, data=None if body is None else json.dumps(body).encode(), headers={"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=30) as x: return x.status, json.loads(x.read() or b"null")
    except urllib.error.HTTPError as e:
        raw = e.read()
        try: return e.code, json.loads(raw or b"null")
        except ValueError: return e.code, {"error": raw.decode(errors="replace")}
    except (OSError, ValueError): return 0, None
seen = []
def log():
    got = call("GET", "/api/server/log?since=0")[1]
    if got: seen[:] = [l["text"] for l in got.get("lines", [])]
    return seen
def wait(pred, secs):
    t = time.time() + secs
    while time.time() < t:
        if pred(): return True
        time.sleep(0.2)
    return False
proc = subprocess.Popen(["wine", EXE, "--data-dir", win(os.path.join(work, "data")), "--bind", f"127.0.0.1:{port}", "--headless"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    ok(wait(lambda: call("GET", "/api/health")[0] == 200, 60), "the manager runs under Wine")
    code, _ = call("PUT", "/api/server/config", {"installDir": win(inst), "autoUpdate": False, "capture": False})
    ok(code == 200, "pointed at the stand-in server")
    code, s = call("POST", "/api/server/start"); ok(code == 200, f"started: {s}")
    ok(wait(lambda: any("FAKE-CS2 args" in l for l in log()), 30), "its output arrives")
    args = next(l for l in log() if "FAKE-CS2 args" in l)
    ok("+rcon_password <token>" in args, f"a new RCON password each start, never in the log: {args}")
    code, _ = call("POST", "/api/server/command", {"cmd": "status"}); ok(code == 200, "sent status")
    ok(wait(lambda: any(l == "got: status" for l in log()), 10), "a console command reaches it")
    ok(any(l.startswith("players  :") for l in log()), "and its answer comes back")
    ok(any(l == "rcon login ok" for l in log()) and any('command "status"' in l for l in log()), "over RCON, with the right password")
    ok(not any("GetNumberOfConsoleInputEvents" in l for l in log()), "it has a real console (no GetNumberOfConsoleInputEvents lines)")
    ok(not any("\x1b" in l or "\x07" in l for l in log()), "no console escape codes in the log")
    t0 = time.time(); code, _ = call("POST", "/api/server/stop")
    ok(wait(lambda: any(l.startswith("Server exited") for l in log()), 20), "Stop ends it")
    ok(any(l == "got: quit" for l in log()) and not any("ignored quit" in l for l in log()), f"through quit, in {time.time() - t0:.1f} s")
    ok(any(l == "Server exited with code 0" for l in log()), "with exit code 0")
finally:
    log(); call("POST", "/api/quit"); time.sleep(2); proc.kill()
    subprocess.run(["wineserver", "-k"], env=env)
    if fails: print("\n".join(seen[-30:]))
    shutil.rmtree(work, ignore_errors=True)
print(f"\n{fails} failed" if fails else "\nall passed"); sys.exit(1 if fails else 0)
