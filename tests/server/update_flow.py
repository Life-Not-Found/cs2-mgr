#!/usr/bin/env python3
"""The manager replaces itself with a newer release (as on Windows; CS2M_UPDATE_ASSET turns it on here). GitHub and the new
version are fakes: the new one is a script that says 99.1.0, notes that it was started and runs the real binary. Linux.
   python3 tests/server/update_flow.py target/debug/cs2-manager"""
import hashlib, json, os, shutil, subprocess, sys, tempfile, threading, time, urllib.error, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
BIN = os.path.abspath(sys.argv[1]); BASE = "http://127.0.0.1:7992"; REPO = "https://github.com/someone/cs2-mgr"; fails = 0
def ok(c, m):
    global fails
    print(("ok   " if c else "FAIL ") + m)
    if not c: fails += 1
def wait(pred, secs=10):
    t = time.time() + secs
    while time.time() < t:
        if pred(): return True
        time.sleep(0.1)
    return False
def call(method, path, body=None, headers={"Content-Type": "application/json"}):
    try:
        with urllib.request.urlopen(urllib.request.Request(BASE + path, method=method, data=body, headers=headers)) as r: return r.status, json.loads(r.read() or b"null")
    except urllib.error.HTTPError as e:
        t = e.read()
        try: return e.code, json.loads(t)
        except ValueError: return e.code, t.decode()
    except urllib.error.URLError: return 0, None

work = tempfile.mkdtemp(prefix="cs2m-update-"); exe = os.path.join(work, "cs2-manager"); marker = os.path.join(work, "started")
served = [b""]; sha = [""]
def new_version(says, runs=True):
    real = os.path.join(work, "real"); shutil.copy(BIN, real)
    served[0] = (f'#!/usr/bin/env bash\n[ "$1" = --version ] && {{ echo "cs2-manager {says}"; exit; }}\necho "$@" > "{marker}"\nexec "{real}" "$@"\n' if runs else "not a program").encode()
    sha[0] = hashlib.sha256(served[0]).hexdigest()
class Hub(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):
        b = served[0] if self.path == "/file" else json.dumps({"tag_name": "v99.1.0", "html_url": REPO + "/releases/tag/v99.1.0",
            "assets": [{"name": "cs2-mgr.exe", "browser_download_url": REPO + "/releases/download/v99.1.0/cs2-mgr.exe", "digest": "sha256:" + sha[0]}]}).encode()
        self.send_response(200); self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
hub = ThreadingHTTPServer(("127.0.0.1", 0), Hub); threading.Thread(target=hub.serve_forever, daemon=True).start()
H = f"http://127.0.0.1:{hub.server_port}"
env = {**os.environ, "CS2M_UPDATE_REPO": REPO, "CS2M_RELEASES_URL": H + "/repos", "CS2M_UPDATE_DOWNLOAD": H + "/file"}
args = ["--data-dir", os.path.join(work, "my data"), "--bind", "127.0.0.1:7992"]
def start(**more):
    shutil.copy(BIN, exe)
    p = subprocess.Popen([exe, *args], env={**env, **more}, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    wait(lambda: call("GET", "/api/health")[0] == 200); return p
def stop(p): p.terminate(); p.wait(10)
original = open(BIN, "rb").read(); untouched = lambda: open(exe, "rb").read() == original and not os.path.exists(exe + ".new")
try:
    new_version("99.1.0"); p = start()
    u = call("GET", "/api/update")[1]; code, j = call("POST", "/api/update", b"{}")
    ok(u["newer"] and not u["canInstall"] and code == 409 and untouched(), "not where Nix or a checkout updates it: only the notice"); stop(p)

    asset = {"CS2M_UPDATE_ASSET": "cs2-mgr.exe"}
    for what, prepare, says in [
        ("a damaged download", lambda: (new_version("99.1.0"), sha.__setitem__(0, "0" * 64)), "checksum"),
        ("another version than the release says", lambda: new_version("98.0.0"), "98.0.0"),
        ("a file that does not start", lambda: new_version("", runs=False), "does not start")]:
        prepare(); p = start(**asset); u = call("GET", "/api/update")[1]; code, j = call("POST", "/api/update", b"{}")
        ok(u["canInstall"] and code == 409 and says in j["error"] and untouched() and p.poll() is None, f"{what} is refused, the old one runs on: {j}"); stop(p)

    new_version("99.1.0"); p = start(**asset)
    ok(call("POST", "/api/update", b"{}", {"Content-Type": "text/plain"})[0] == 415 and p.poll() is None, "a form on another website cannot start it")
    ok(call("POST", "/api/update", b"{}")[0] == 409, "nothing to install before it looked")
    call("GET", "/api/update"); code, j = call("POST", "/api/update", b"{}")
    ok(code == 200 and j["version"] == "99.1.0", "installed: " + json.dumps(j))
    ok(wait(lambda: p.poll() is not None) and p.returncode == 0 and wait(lambda: os.path.exists(marker)), "the old one closed, the new one started")
    ok(open(marker).read().strip() == " ".join(args), "with the same arguments")
    ok(wait(lambda: call("GET", "/api/health")[0] == 200) and open(exe, "rb").read() == served[0], "it answers, in the old one's place")
    call("POST", "/api/quit", b"{}"); wait(lambda: call("GET", "/api/health")[0] == 0)
    open(exe + ".old", "a").close(); p = start(); ok(wait(lambda: not os.path.exists(exe + ".old")), "the replaced program is removed at the next start"); stop(p)
finally:
    call("POST", "/api/quit", b"{}"); shutil.rmtree(work, ignore_errors=True)
print("all passed" if not fails else f"{fails} failed"); sys.exit(1 if fails else 0)
