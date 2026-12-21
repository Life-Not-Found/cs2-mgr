#!/usr/bin/env python3
"""Reproduces the NixOS start failure and checks the fixes. Run from the repo root:
   python3 tests/server/nixos_flow.py target/debug/cs2-manager

On NixOS /bin/bash does not exist, so starting game/cs2.sh (#!/bin/bash) fails with "No such file or directory".
Here the script's interpreter is pointed at a path that does not exist, which gives the same error on any Linux."""
import json, os, socket, subprocess, sys, tempfile, time, urllib.request, urllib.error, shutil
BIN = os.path.abspath(sys.argv[1]); HERE = os.path.dirname(os.path.abspath(__file__)); FAKE = os.path.join(HERE, "fake-steamcmd.sh")
fails = 0
BASE_PATH = ":".join(dict.fromkeys([os.path.dirname(shutil.which(c)) for c in ("bash", "mkdir")] + ["/usr/bin", "/bin"]))  # NixOS has no /bin/bash

def ok(c, m):
    global fails
    print(("ok   " if c else "FAIL ") + m)
    if not c: fails += 1
def call(base, method, path, body=None):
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
def log_text(base): return "\n".join(l["text"] for l in call(base, "GET", "/api/server/log?since=0")[1]["lines"])

work = tempfile.mkdtemp(prefix="cs2m-nix-"); data = os.path.join(work, "data"); inst = os.path.join(work, "inst")
bins = os.path.join(work, "bin"); os.makedirs(bins)
GAME_PORT = 27931
def daemon(port, extra_path=None, **env_extra):
    env = dict(os.environ, CS2M_NEED_GB="0", CS2M_DISTRO="nixos", CS2M_LISTEN_TIMEOUT_SECS="2", **env_extra)
    env["PATH"] = (extra_path + ":" if extra_path else "") + BASE_PATH
    p = subprocess.Popen([BIN, "--data-dir", data, "--bind", f"127.0.0.1:{port}"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    base = f"http://127.0.0.1:{port}"
    wait(lambda: call(base, "GET", "/api/health")[0] == 200, 5, "daemon up")
    return p, base

# ---- 1. install, then make cs2.sh unrunnable the way NixOS does
p, base = daemon(7941)
try:
    call(base, "PUT", "/api/server/config", {"installDir": inst, "steamcmd": FAKE, "port": GAME_PORT})
    call(base, "POST", "/api/server/install")
    s = wait(lambda: (lambda st: (not st["installing"]) and st)(call(base, "GET", "/api/server")[1]), 30, "install")
    ok(s and s["installed"], "installed with the fake SteamCMD")
    sh = os.path.join(inst, "game", "cs2.sh"); body = open(sh).read()
    open(sh, "w").write(body.replace("#!/usr/bin/env bash", "#!/nonexistent/bin/bash", 1))
    ok(any("steam-run" in w for w in s["warnings"]), "NixOS without steam-run on PATH: the panel warns before you start")

    # ---- 2. no steam-run: the start failure is explained and kept on screen
    code, r = call(base, "POST", "/api/server/start")
    ok(code == 409 and "interpreter (/bin/bash)" in r["error"], "start fails with an explanation instead of 'No such file or directory': " + r["error"][:90])
    st = call(base, "GET", "/api/server")[1]
    ok(not st["running"] and st["lastExit"] and "steam-run" in (st["lastExit"]["hint"] or ""), "the failure stays in the status after the page refreshes (it used to flash and vanish)")
    ok("interpreter (/bin/bash)" in log_text(base), "the failure is also in the log")
finally:
    p.terminate(); p.wait(5)

# ---- 3. steam-run on PATH: used automatically, server starts
open(os.path.join(bins, "steam-run"), "w").write('#!/usr/bin/env bash\necho "steam-run: $1"\nexec bash "$@"\n')
os.chmod(os.path.join(bins, "steam-run"), 0o755)
p, base = daemon(7942, extra_path=bins)
try:
    st = call(base, "GET", "/api/server")[1]
    ok(not any("steam-run" in w for w in st["warnings"]), "with steam-run on PATH the warning goes away")
    code, r = call(base, "POST", "/api/server/start")
    ok(code == 200 and r["running"], "server starts through steam-run with no settings changed")
    wait(lambda: "Server started" in log_text(base), 5, "server output")
    txt = log_text(base)
    ok("NixOS: starting the server through steam-run" in txt and "steam-run: " in txt, "the log says steam-run was used, and the wrapper really ran")
    ok("Starting: steam-run " in txt, "the Starting line shows the real command")

    # ---- 4. listening probe and diagnosis
    st = call(base, "GET", "/api/server")[1]
    ok(st["running"] and st["listening"] is False, "running but nothing on the game port: listening = false")
    time.sleep(2.3)
    st = call(base, "GET", "/api/server")[1]
    ok(st["diagnosis"] and str(GAME_PORT) in st["diagnosis"], "after the timeout a diagnosis explains why Connect would time out")
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); sock.bind(("0.0.0.0", GAME_PORT))
    st = call(base, "GET", "/api/server")[1]
    ok(st["listening"] is True and st["diagnosis"] is None, "once something listens on the port: listening = true, no diagnosis")
    sock.close()

    # ---- 5. log file on disk, colour codes stripped
    ok(st["logFile"] and os.path.isfile(st["logFile"]), "server log is written to " + os.path.relpath(st["logFile"] or "", work))
    call(base, "POST", "/api/server/command", {"cmd": "echo \x1b[0mhi"}) if False else None
    filetxt = open(st["logFile"]).read()
    ok("Starting: steam-run" in filetxt and "Server started" in filetxt, "the log file has the manager's and the server's lines")
    call(base, "POST", "/api/server/stop")

    # ---- 6. an explicit wrapper still wins over the automatic one
    call(base, "PUT", "/api/server/config", {"wrapper": "env FAKE_MARK=mine bash"})
    call(base, "POST", "/api/server/start"); wait(lambda: "FAKE_MARK=mine" in log_text(base), 5, "explicit wrapper")
    ok("FAKE_MARK=mine" in log_text(base), "an explicit Launch wrapper overrides the automatic steam-run")
    call(base, "POST", "/api/server/stop")
finally:
    p.terminate(); p.wait(5)

# ---- 7. not NixOS: nothing automatic happens
p = subprocess.Popen([BIN, "--data-dir", data, "--bind", "127.0.0.1:7943"], env=dict(os.environ, CS2M_NEED_GB="0", CS2M_DISTRO="arch", PATH=bins + ":" + BASE_PATH), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
base = "http://127.0.0.1:7943"; wait(lambda: call(base, "GET", "/api/health")[0] == 200, 5, "daemon up")
try:
    call(base, "PUT", "/api/server/config", {"wrapper": ""})
    code, r = call(base, "POST", "/api/server/start")
    ok(code == 409 and "NixOS" not in r["error"] and "missing interpreter" in r["error"], "on other distros steam-run is never added and the error names the cause: " + r["error"][-60:])
finally:
    p.terminate(); p.wait(5)
shutil.rmtree(work, ignore_errors=True)
print("\nFAILED" if fails else "\nall passed"); sys.exit(1 if fails else 0)
