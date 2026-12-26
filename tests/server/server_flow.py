#!/usr/bin/env python3
"""End to end test of the server module with a fake SteamCMD and a fake server. Run from the repo root:
   python3 tests/server/server_flow.py target/debug/cs2-manager"""
import re, json, os, subprocess, sys, time, urllib.request, urllib.error, tempfile, shutil, tarfile, threading, http.server, functools
BIN = os.path.abspath(sys.argv[1]); HERE = os.path.dirname(os.path.abspath(__file__)); FAKE = os.path.join(HERE, "fake-steamcmd.sh")
fails = 0
# Minimal PATH for runs that must not find steamcmd: bash and coreutils wherever they live (NixOS has no /bin/bash).
BASE_PATH = ":".join(dict.fromkeys([os.path.dirname(shutil.which(c)) for c in ("bash", "mkdir")] + ["/usr/bin", "/bin"]))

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
def log_text(base):
    return "\n".join(l["text"] for l in call(base, "GET", "/api/server/log?since=0")[1]["lines"])
def sleepers(base):
    """The fake server's children that still run: only its own (other tests may run beside this one)."""
    said = re.findall(r"child sleeper (\d+)", log_text(base))
    assert said, "the fake server says which child it started"
    return [p for p in said if os.path.exists(f"/proc/{p}/cmdline") and b"sleep" in open(f"/proc/{p}/cmdline", "rb").read()]

work = tempfile.mkdtemp(prefix="cs2m-flow-"); data = os.path.join(work, "data"); inst = os.path.join(work, "install dir")  # note the space
port = 7931; base = f"http://127.0.0.1:{port}"
env = dict(os.environ, CS2M_NEED_GB="0", FAKE_FIRST_FAIL="1", FAKE_MARKER=os.path.join(work, "marker"))
proc = subprocess.Popen([BIN, "--data-dir", data, "--bind", f"127.0.0.1:{port}"], env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
try:
    wait(lambda: call(base, "GET", "/api/health")[0] == 200 if True else 0, 5, "daemon up")
    s = call(base, "GET", "/api/server")[1]
    ok(s["installed"] is False and s["running"] is False, f"fresh status: not installed, not running (os={s['platform']['os']}, distro={s['platform']['distro'] or '-'})")
    ok(call(base, "POST", "/api/server/start")[0] == 409, "starting before installing is refused")
    ok(call(base, "PUT", "/api/server/config", {"port": 80})[0] == 400, "port 80 rejected")
    ok(call(base, "PUT", "/api/server/config", {"map": "de_dust2; rm -rf"})[0] == 400, "unsafe map name rejected")
    ok(call(base, "PUT", "/api/server/config", {"installDir": "relative/path"})[0] == 400, "relative install dir rejected")
    code, s = call(base, "PUT", "/api/server/config", {"installDir": inst, "steamcmd": FAKE, "wrapper": "env FAKE_MARK=wrapped", "map": "de_mirage", "port": 27016, "maxPlayers": 12, "gameAlias": "casual", "lan": True, "cheats": False, "gslt": "ABC123", "host": "192.168.1.10", "extraArgs": "+bot_quota 0"})
    ok(code == 200 and s["config"]["port"] == 27016, "config saved")
    ok(s["connect"]["url"] == "steam://connect/192.168.1.10:27016" and s["connect"]["console"] == "connect 192.168.1.10:27016", "connect link built from host and port: " + s["connect"]["url"])
    ok(json.load(open(os.path.join(data, "server.json")))["map"] == "de_mirage", "config persisted to server.json")

    # ---- install (first SteamCMD run fails like a self-update, second run installs)
    code, s = call(base, "POST", "/api/server/install")
    ok(code == 200 and s["installing"], "install started")
    ok(call(base, "POST", "/api/server/install")[0] == 409, "second install while running is refused")
    seen = []; phases = []
    def prog():
        st = call(base, "GET", "/api/server")[1]
        phases.append(st["install"]["phase"] or "")
        if st["install"]["percent"] is not None: seen.append(st["install"]["percent"])
        return not st["installing"] and st
    s = wait(prog, 30, "install to finish")
    ok(s and s["installed"] and s["install"]["error"] is None and s["install"]["phase"] == "done", "install finished and the server files exist")
    ok(any(0 < p < 100 for p in seen), f"progress was visible while installing (saw {sorted(set(round(p) for p in seen))[:8]})")
    txt = log_text(base)
    ok("trying once more" in txt, "a failed first SteamCMD run was retried (and the failure line was kept in the log)")
    ok("progress: 50.00" in txt and txt.count("progress: 50.") <= 2, "progress lines were logged, de-duplicated by whole percent")
    ok(txt.count("Extracting package") <= 2 and txt.count("Installing update") <= 2 and txt.count("Downloading update") <= 12, f"SteamCMD self-update noise is collapsed over two runs ({txt.count('Downloading update')} download lines instead of 16, {txt.count('Extracting package')} extract lines instead of 6)")
    ok(any("updating SteamCMD" in ph for ph in phases), "self-update shows as its own phase: " + ", ".join(sorted(set(phases))))
    ok("Using SteamCMD at" in txt and "Success! App '730'" in txt, "SteamCMD output streamed into the log")
    ok(f"SteamCMD HOME={os.path.join(data, 'steam-home')}" in txt, "SteamCMD runs with the manager's own HOME, not the desktop Steam client's")

    # ---- run
    code, s = call(base, "POST", "/api/server/start")
    ok(code == 200 and s["running"] and s["pid"], f"server started (pid {s['pid']})")
    ok(call(base, "POST", "/api/server/start")[0] == 409, "second start refused")
    ok(call(base, "POST", "/api/server/install")[0] == 409, "install refused while running")
    wait(lambda: "Server started" in log_text(base), 5, "server output")
    txt = log_text(base)
    expect = "-dedicated -console -usercon -port 27016 -maxplayers 12 +game_alias casual +map de_mirage +sv_lan 1 +sv_cheats 0 +sv_setsteamaccount ABC123 +bot_quota 0"
    ok(("FAKE-CS2 args: " + expect) in txt, "launch arguments are exactly what we expect")
    ok("<token>" in txt and txt.count("ABC123") == 1, "the server token is hidden in the manager's own log line (only the server echo shows it)")
    ok(f"cwd: {inst}/game" in txt, "server runs in the game folder, even with a space in the install path")
    ok(f"server HOME={os.path.join(data, 'steam-home')}" in txt, "the server runs with the manager's own HOME too")
    ok("FAKE_MARK=wrapped" in txt, "launch wrapper prefix was applied")
    ok(call(base, "POST", "/api/server/command", {"cmd": "status"})[0] == 200 and wait(lambda: "got: status" in log_text(base), 3, "command echo"), "console command reaches the server")
    ok(call(base, "POST", "/api/server/command", {"cmd": "a\nb"})[0] == 400, "multi line commands rejected")
    t0 = time.time(); code, s = call(base, "POST", "/api/server/stop")
    ok(code == 200 and not s["running"] and time.time() - t0 < 6, f"graceful stop with quit ({time.time() - t0:.1f}s)")
    ok("bye" in log_text(base), "server said bye")
    time.sleep(0.3); ok(not sleepers(base), "no stray child processes after stop")
    ok(call(base, "GET", "/api/server")[1]["lastExit"]["code"] == 0, "exit code recorded")

    # ---- stubborn server: ignores quit and SIGTERM, must be killed with its children
    call(base, "PUT", "/api/server/config", {"wrapper": "env FAKE_STUBBORN=1"})
    ok(call(base, "POST", "/api/server/start")[0] == 200, "started a stubborn server")
    wait(lambda: "Server started" in log_text(base), 5, "stubborn output")
    t0 = time.time(); code, s = call(base, "POST", "/api/server/stop")
    ok(code == 200 and not s["running"], f"stubborn server stopped by escalation ({time.time() - t0:.1f}s)")
    ok("ignored quit" in log_text(base) and "Forcing" in log_text(base), "escalation steps are in the log")
    time.sleep(0.3); ok(not sleepers(base), "the whole process tree is gone, including the child")
finally:
    proc.terminate()
    try: proc.wait(5)
    except Exception: proc.kill()

# ---- the manager downloads SteamCMD itself when none is on PATH
work2 = tempfile.mkdtemp(prefix="cs2m-dl-"); srvdir = os.path.join(work2, "serve"); os.makedirs(srvdir)
with tarfile.open(os.path.join(srvdir, "steamcmd_linux.tar.gz"), "w:gz") as t:
    ti = tarfile.TarInfo("steamcmd.sh"); data_ = open(FAKE, "rb").read(); ti.size = len(data_); ti.mode = 0o644
    import io; t.addfile(ti, io.BytesIO(data_))
handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=srvdir)
httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 8099), handler); threading.Thread(target=httpd.serve_forever, daemon=True).start()
env2 = dict(os.environ, CS2M_NEED_GB="0", CS2M_STEAMCMD_URL="http://127.0.0.1:8099/steamcmd_linux.tar.gz", PATH=BASE_PATH)
port2 = 7932; base2 = f"http://127.0.0.1:{port2}"
proc = subprocess.Popen([BIN, "--data-dir", os.path.join(work2, "data"), "--bind", f"127.0.0.1:{port2}"], env=env2, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    wait(lambda: call(base2, "GET", "/api/health")[0] == 200, 5, "daemon 2 up")
    call(base2, "PUT", "/api/server/config", {"installDir": os.path.join(work2, "inst")})
    ok(call(base2, "GET", "/api/server")[1]["steamcmd"]["found"] is None, "no SteamCMD anywhere at first")
    call(base2, "POST", "/api/server/install")
    s = wait(lambda: (lambda st: (not st["installing"]) and st)(call(base2, "GET", "/api/server")[1]), 30, "install with managed steamcmd")
    txt = log_text(base2)
    ok(s and s["installed"], "install worked with a SteamCMD the manager downloaded")
    ok("Downloading it from Valve" in txt and os.access(os.path.join(work2, "data", "steamcmd", "steamcmd.sh"), os.X_OK), "downloaded, unpacked and made executable")
finally:
    proc.terminate(); httpd.shutdown()

# ---- off loopback the manager refuses to let API clients change which programs it runs
work3 = tempfile.mkdtemp(prefix="cs2m-net-"); port3 = 7933; base3 = f"http://127.0.0.1:{port3}"
proc = subprocess.Popen([BIN, "--data-dir", work3, "--bind", f"0.0.0.0:{port3}", "--token", "t"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    wait(lambda: call(base3, "GET", "/api/health")[0] == 200, 5, "daemon 3 up")
    def auth(m, p, b=None):
        r = urllib.request.Request(base3 + p, method=m, data=None if b is None else json.dumps(b).encode(), headers={"Content-Type": "application/json", "Authorization": "Bearer t"})
        try:
            with urllib.request.urlopen(r) as x: return x.status
        except urllib.error.HTTPError as e: return e.code
    ok(call(base3, "GET", "/api/server")[0] == 401, "server API needs the token")
    ok(auth("PUT", "/api/server/config", {"wrapper": "sh -c evil"}) == 400, "wrapper cannot be changed over the network")
    ok(auth("PUT", "/api/server/config", {"steamcmd": "/tmp/x"}) == 400, "steamcmd path cannot be changed over the network")
    ok(auth("PUT", "/api/server/config", {"map": "de_nuke"}) == 200, "ordinary settings still can")
finally:
    proc.terminate()
shutil.rmtree(work, ignore_errors=True); shutil.rmtree(work2, ignore_errors=True); shutil.rmtree(work3, ignore_errors=True)
print("\nFAILED" if fails else "\nall passed"); sys.exit(1 if fails else 0)
