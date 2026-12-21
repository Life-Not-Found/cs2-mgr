#!/usr/bin/env python3
"""The server host keeps the server when the manager closes; a manager started later picks it up; with no manager the
host stops the server once nobody is on it (Steam's server query, faked here). Fake SteamCMD and fake server. Run from
the repo root:
   python3 tests/server/shutdown_flow.py target/debug/cs2-manager"""
import json, os, signal, socket, subprocess, sys, threading, time, urllib.request, urllib.error, tempfile
BIN = os.path.abspath(sys.argv[1]); HERE = os.path.dirname(os.path.abspath(__file__)); FAKE = os.path.join(HERE, "fake-steamcmd.sh")
fails = 0

def ok(c, m):
    global fails
    print(("ok   " if c else "FAIL ") + m)
    if not c: fails += 1
def call(base, method, path, body=None):
    r = urllib.request.Request(base + path, method=method, data=None if body is None else json.dumps(body).encode(), headers={"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(r) as x: return x.status, json.loads(x.read() or b"null")
    except urllib.error.HTTPError as e: return e.code, json.loads(e.read() or b"null")
    except urllib.error.URLError: return 0, None
def wait(pred, secs, what):
    t = time.time() + secs
    while time.time() < t:
        v = pred()
        if v: return v
        time.sleep(0.15)
    ok(False, "timed out: " + what); return None
def log_text(base): return "\n".join(l["text"] for l in call(base, "GET", "/api/server/log?since=0")[1]["lines"])
def procs(pat, where):
    out = []
    for p in subprocess.run(["pgrep", "-f", "--", pat], capture_output=True, text=True).stdout.split():
        try:
            if where in open(f"/proc/{p}/cmdline", errors="replace").read(): out.append(p)
        except OSError: pass
    return out
def servers(): return procs("-dedicated", inst)
def hosts(): return procs("__host", data)

# Steam's server query (A2S_INFO) on the game port: `humans` players, no bots; None = no answer.
GAME_PORT = 27941; humans = [None]
def a2s():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.bind(("127.0.0.1", GAME_PORT)); s.settimeout(0.2)
    while True:
        try: q, addr = s.recvfrom(1400)
        except socket.timeout: continue
        if humans[0] is None: continue
        s.sendto(b"\xff\xff\xff\xffI\x11fake\x00de_dust2\x00csgo\x00Counter-Strike 2\x00\xda\x02" + bytes([humans[0], 16, 0]) + b"dl", addr)
threading.Thread(target=a2s, daemon=True).start()

work = tempfile.mkdtemp(prefix="cs2m-shut-"); data = os.path.join(work, "data"); inst = os.path.join(work, "inst")
port = 7936; base = f"http://127.0.0.1:{port}"
env = dict(os.environ, CS2M_NEED_GB="0", FAKE_KEEP="1", CS2M_HOST_GRACE="2")
def daemon():
    p = subprocess.Popen([BIN, "--data-dir", data, "--bind", f"127.0.0.1:{port}"], env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    wait(lambda: call(base, "GET", "/api/health")[0] == 200, 5, "daemon up")
    return p

proc = daemon()
try:
    call(base, "PUT", "/api/server/config", {"installDir": inst, "steamcmd": FAKE, "port": GAME_PORT, "autoUpdate": False, "capture": False, "wrapper": "env"})
    call(base, "POST", "/api/server/install"); wait(lambda: (lambda s: not s["installing"] and s["installed"])(call(base, "GET", "/api/server")[1]), 30, "install")
    call(base, "POST", "/api/presets/practice/launch")
    ok(wait(lambda: servers() and "Server started" in log_text(base), 6, "server up") and hosts(), "the server runs under its host")

    # 1. closing the manager leaves the server running, at once
    humans[0] = 1
    # an open page (its event stream) must not hold the manager up
    import socket
    page = socket.create_connection(("127.0.0.1", port)); page.sendall(b"GET /api/events HTTP/1.1\r\nHost: x\r\nAccept: text/event-stream\r\n\r\n"); page.recv(100)
    t0 = time.time(); proc.send_signal(signal.SIGINT)
    ok(wait(lambda: proc.poll() is not None, 5, "manager exit") and time.time() - t0 < 3 and servers(), f"Ctrl-C with a page open: the manager exits at once ({time.time() - t0:.1f}s), the server keeps running")
    ok("keeps running and stops once nobody is on it" in proc.stdout.read(), "the terminal says so")

    # 2. a manager started later picks it up: gamemode, console, log
    time.sleep(8)
    ok(servers(), "with a player on, the host keeps the server without a manager")
    proc = daemon()
    s = call(base, "GET", "/api/server")[1]
    ok(s["running"] and s["session"]["presetId"] == "practice" and "Picked up the running server (Practice" in log_text(base), "the next manager picks it up with its gamemode")
    ok(wait(lambda: "Server started" in log_text(base), 3, "old log"), "and shows the end of its log so far")
    call(base, "POST", "/api/server/command", {"cmd": "status"})
    ok(wait(lambda: "got: status" in log_text(base), 4, "console"), "the console reaches it")
    humans[0] = 0; time.sleep(8)
    ok(servers(), "with a manager attached, an empty server keeps running")

    # 3. Stop works on a picked-up server
    call(base, "POST", "/api/server/stop")
    ok(wait(lambda: not servers() and not hosts(), 10, "stopped"), "Stop ends the server and its host")
    ok(wait(lambda: not call(base, "GET", "/api/server")[1]["running"] and "Server exited" in log_text(base), 3, "exit seen"), "the manager sees it exit")

    # 4. no manager and nobody on: the host quits the server
    humans[0] = 0
    call(base, "POST", "/api/presets/practice/launch"); wait(lambda: servers(), 6, "server again")
    # a manager restarted at once (it removes `attached` on the way out) is within the grace: the server stays
    proc.send_signal(signal.SIGTERM); wait(lambda: proc.poll() is not None, 5, "manager exit for restart"); time.sleep(1.2)
    proc = daemon(); time.sleep(4)
    ok(servers() and call(base, "GET", "/api/server")[1]["running"], "a manager restarted at once keeps an empty server (grace)")
    proc.send_signal(signal.SIGTERM); wait(lambda: proc.poll() is not None, 5, "manager exit 2")
    ok(wait(lambda: not servers() and not hosts(), 20, "host quits it"), "nobody on and no manager: the host quits the server")
    ok(json.load(open(os.path.join(data, "run", "exit.json"))).get("code") == 0 and "quitting the server" in open(os.path.join(data, "run", "host.log")).read(), "with quit (exit 0), noted in host.log")

    # 5. a killed manager is the same: one player keeps it, the player leaving ends it
    proc = daemon(); humans[0] = 1
    call(base, "POST", "/api/presets/practice/launch"); wait(lambda: servers(), 6, "server 3")
    proc.kill(); proc.wait(); time.sleep(8)
    ok(servers(), "SIGKILLed manager, player on: still running")
    humans[0] = 0
    ok(wait(lambda: not servers(), 20, "stops after the player"), "the player leaves: the host quits it")

    # 6. no answer from the server at all (three misses) counts as empty
    proc = daemon(); humans[0] = None
    call(base, "POST", "/api/presets/practice/launch"); wait(lambda: servers(), 6, "server 4")
    proc.kill(); proc.wait()
    ok(wait(lambda: not servers(), 30, "silent server stopped"), "a server that does not answer the query is stopped too")

    # 7. an older leftover (its host killed too) is still found, refused for Start, and ended by Stop
    proc = daemon(); humans[0] = 1
    call(base, "POST", "/api/presets/practice/launch"); wait(lambda: servers(), 6, "server 5")
    for h in hosts(): os.kill(int(h), signal.SIGKILL)
    proc.kill(); proc.wait(); time.sleep(0.5)
    proc = daemon()
    s = call(base, "GET", "/api/server")[1]
    ok(s["leftover"] and not s["running"], "a server without its host is a leftover")
    ok(call(base, "POST", "/api/server/start")[0] == 409, "Start is refused while it holds the port")
    call(base, "POST", "/api/server/stop")
    ok(wait(lambda: not servers(), 12, "leftover stopped"), "Stop ends it")
finally:
    for p in servers() + hosts():
        try: os.killpg(os.getpgid(int(p)), signal.SIGKILL)
        except OSError: pass
    if proc.poll() is None: proc.kill()
print("FAILED: %d" % fails if fails else "all ok"); sys.exit(1 if fails else 0)
