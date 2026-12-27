#!/usr/bin/env python3
"""--browser (start and show the page, or only show it when a manager runs) and --stop, in a build without the window.
The browser is a fake xdg-open that notes the address. Linux only. Run from the repo root:
   python3 tests/server/open_flow.py target/debug/cs2-mgr"""
import os, subprocess, sys, tempfile, time, urllib.error, urllib.request
BIN = os.path.abspath(sys.argv[1]); BASE = "http://127.0.0.1:7993"; fails = 0
def ok(c, m):
    global fails
    print(("ok   " if c else "FAIL ") + m)
    if not c: fails += 1
def wait(pred, secs=8):
    t = time.time() + secs
    while time.time() < t:
        if pred(): return True
        time.sleep(0.1)
    return False
with tempfile.TemporaryDirectory() as tmp:
    log = os.path.join(tmp, "opened"); fake = os.path.join(tmp, "xdg-open")
    with open(fake, "w") as f: f.write(f"#!/usr/bin/env bash\necho \"$1\" >> '{log}'\n")
    os.chmod(fake, 0o755)
    env = {**os.environ, "PATH": tmp + ":" + os.environ["PATH"], "CS2M_BIND": "127.0.0.1:7993", "CS2M_DATA_DIR": os.path.join(tmp, "data"), "CS2M_TOKEN": "s3cret"}
    opened = lambda: open(log).read().split() if os.path.exists(log) else []
    run = lambda *a: subprocess.run([BIN, *a], env=env, capture_output=True, text=True, timeout=15)
    r = run("--stop"); ok(r.returncode == 0 and "not running" in r.stdout, "--stop with nothing running says so")
    m = subprocess.Popen([BIN, "--browser"], env=env, stdout=subprocess.DEVNULL)
    try:
        ok(wait(lambda: opened() == [BASE + "/?token=s3cret"]), "--browser starts the manager and shows its page")
        r = run("--browser"); ok(r.returncode == 0 and wait(lambda: len(opened()) == 2) and m.poll() is None, "--browser again only shows the page")
        def quit(headers, body=b"{}"):
            try: return urllib.request.urlopen(urllib.request.Request(BASE + "/api/quit", method="POST", data=body, headers=headers)).status
            except urllib.error.HTTPError as e: return e.code
        ok(quit({"Content-Type": "application/json"}) == 401, "closing it needs the token")
        ok(quit({"Authorization": "Bearer s3cret", "Content-Type": "text/plain"}) == 415 and m.poll() is None, "a form on another website cannot close it")
        r = run("--stop"); ok(r.returncode == 0 and wait(lambda: m.poll() is not None) and m.returncode == 0, "--stop closes it")
    finally:
        if m.poll() is None: m.kill()
print("all passed" if not fails else f"{fails} failed"); sys.exit(1 if fails else 0)
