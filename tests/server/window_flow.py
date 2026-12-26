#!/usr/bin/env python3
"""The manager's own window (cargo feature `window`): it opens, comes to the front on a second start, sends links to the
browser, saves files, asks before it closes and takes the manager with it. Needs Xvfb, openbox and xdotool. The page is the real
one plus a few lines that run what this test sends. Run from the repo root, in `nix develop`:
   cargo build --features window --target-dir target/window
   nix shell nixpkgs#xvfb nixpkgs#openbox nixpkgs#xdotool -c python3 tests/server/window_flow.py target/window/debug/cs2-manager"""
import json, os, queue, signal, subprocess, sys, tempfile, threading, time, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
BIN = os.path.abspath(sys.argv[1]); PORT = 7994; BASE = f"http://127.0.0.1:{PORT}"; fails = 0
def ok(c, m):
    global fails
    print(("ok   " if c else "FAIL ") + m, flush=True)
    if not c: fails += 1
    return c
def wait(pred, secs=10):
    t = time.time() + secs
    while time.time() < t:
        v = pred()
        if v: return v
        time.sleep(0.1)
    return False

# What the page should run, and what came out of it.
todo, done = queue.Queue(), queue.Queue()
class Remote(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def reply(self, body):
        self.send_response(200); self.send_header("Access-Control-Allow-Origin", "*"); self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
    def do_GET(self):
        try: self.reply(todo.get(timeout=0.3).encode())
        except (queue.Empty, OSError):
            try: self.reply(b"")
            except OSError: pass
    def do_POST(self):
        b = self.rfile.read(int(self.headers["Content-Length"])); self.reply(b""); done.put(json.loads(b))
remote = ThreadingHTTPServer(("127.0.0.1", 0), Remote); threading.Thread(target=remote.serve_forever, daemon=True).start()
R = f"http://127.0.0.1:{remote.server_port}/"
SCRIPT = """<script>(async () => { for (;;) { let c = ""; try { c = await (await fetch("%s")).text(); } catch (e) { await new Promise(r => setTimeout(r, 200)); }
  if (!c) continue; let v; try { v = await (0, eval)(c); } catch (e) { v = "error: " + e.message; } await fetch("%s", { method: "POST", body: JSON.stringify(v === undefined ? null : v) }); } })();</script>""" % (R, R)
def page(js, secs=15):
    while not done.empty(): done.get()
    todo.put(js)
    try: return done.get(timeout=secs)
    except queue.Empty:
        while not todo.empty(): todo.get()
        return "no answer"

with tempfile.TemporaryDirectory() as tmp:
    log = os.path.join(tmp, "opened"); home = os.path.join(tmp, "home"); ui = os.path.join(tmp, "ui"); data = os.path.join(tmp, "data"); bin_ = os.path.join(tmp, "bin")
    for d in (home + "/.config", home + "/Downloads", ui, bin_): os.makedirs(d)
    with open(home + "/.config/user-dirs.dirs", "w") as f: f.write('XDG_DOWNLOAD_DIR="$HOME/Downloads"\n')
    with open(bin_ + "/xdg-open", "w") as f: f.write(f"#!/usr/bin/env bash\necho \"$1\" >> '{log}'\n")
    os.chmod(bin_ + "/xdg-open", 0o755)
    with open("crates/daemon/ui/index.html") as f, open(ui + "/index.html", "w") as g: g.write(f.read() + SCRIPT)
    r, w = os.pipe()
    x = subprocess.Popen(["Xvfb", "-displayfd", str(w), "-screen", "0", "1600x1000x24", "-dpi", "96", "-nolisten", "tcp"], pass_fds=[w], stderr=subprocess.DEVNULL)
    os.close(w); display = ":" + os.read(r, 16).decode().strip()
    env = {k: v for k, v in os.environ.items() if k not in ("WAYLAND_DISPLAY", "XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME")}
    env.update(PATH=bin_ + ":" + env["PATH"], HOME=home, DISPLAY=display, GDK_BACKEND="x11", CS2M_BIND=f"127.0.0.1:{PORT}", CS2M_DATA_DIR=data, CS2M_TOKEN="s3cret",
               CS2M_UPDATE_CHECK="0", CS2M_CS2_CLIENT="", LIBGL_ALWAYS_SOFTWARE="1", NO_AT_BRIDGE="1")
    wm = subprocess.Popen(["openbox"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    opened = lambda: open(log).read().split() if os.path.exists(log) else []
    def start(*a, **e):
        time.sleep(0.4)   # a page that is gone may still be waiting for a command: it must not get the next one
        return subprocess.Popen([BIN, "--ui-dir", ui, *a], env={**env, **e}, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    run = lambda *a: subprocess.run([BIN, *a], env=env, capture_output=True, text=True, timeout=20)
    def windows():
        p = subprocess.run(["xdotool", "search", "--onlyvisible", "--name", "^CS2//MGR$"], env=env, capture_output=True, text=True); return p.stdout.split()
    def close(n=0): subprocess.run(["xdotool", "windowquit", windows()[n]], env=env, check=True)
    def click(html, js="1"):   # a real click: the web view only lets those open anything new
        page(f"document.body.insertAdjacentHTML('beforeend', `<div id=t style='position:fixed;left:0;top:0;z-index:9999;background:red;font-size:40px'>{html}</div>`); {js}")
        time.sleep(0.3); subprocess.run(["xdotool", "mousemove", "--window", windows()[0], "30", "25", "click", "1"], env=env, check=True); time.sleep(0.3); page("$('t').remove(); 1")
    def health():
        try: return urllib.request.urlopen(BASE + "/api/health", timeout=2).status == 200
        except OSError: return False
    gone = lambda p, secs=10: wait(lambda: p.poll() is not None, secs)
    procs = []
    try:
        m = start("--open"); procs.append(m)
        ok(wait(windows, 20), "--open opens a window"); ok(page("srv = srv, JSON.stringify(cs2mWin)", 25) == '{"mine":true,"stopsServer":false}', "the page knows it is in the window that owns the manager")
        ok(not opened(), "and no browser")
        ok(wait(lambda: page("!!srv") is True), "the page reaches the manager (with its token)")
        entry = home + "/.local/share/applications/cs2-manager.desktop"; t = open(entry).read() if os.path.exists(entry) else ""
        ok(f'Exec="{BIN}" --open' in t and "NoDisplay=true" in t and open(t.split("Icon=")[1].split("\n")[0]).read().startswith("<svg"), "the desktop finds its icon")
        r = run("--open"); ok(r.returncode == 0 and m.poll() is None and len(windows()) == 1 and not opened(), "a second start only shows that window")
        click("<button onclick=open('https://example.com/a','_blank','noopener')>button</button>"); ok(wait(lambda: opened() == ["https://example.com/a"]), "a new tab goes to the browser")
        page("location.href = 'steam://connect/1.2.3.4:27015'; 1"); ok(wait(lambda: len(opened()) == 2 and opened()[1] == "steam://connect/1.2.3.4:27015"), "a steam:// link goes to Steam")
        click("<a href='https://example.com/b' target='_blank' rel='noopener'>link</a>"); click("<a href='https://example.com/c'>link</a>"); ok(wait(lambda: opened()[2:] == ["https://example.com/b", "https://example.com/c"]), "links go to the browser")
        page("location.href = 'file:///etc/hostname'; 1"); time.sleep(0.5)
        ok(page("location.origin") == BASE and len(opened()) == 4, "the window stays on the manager, and nothing else is handed on")
        page("THEME.set('own', { bg: '#eff1f5', ink: '#4c4f69', acc: '#1e66f5' }); 1"); ok(wait(lambda: (json.load(open(data + "/window.json")) if os.path.exists(data + "/window.json") else {}).get("bg") == "#eff1f5") and json.load(open(data + "/window.json"))["light"] is True, "the window follows the page's theme and keeps it for the next start")
        page("THEME.set('dark'); 1")
        said = page("saveFile('Surf.cs2m-gamemode.json', '{\"a\":1}\\n')"); f = home + "/Downloads/Surf.cs2m-gamemode.json"
        ok(said == f" Saved as {f}." and open(f).read() == '{"a":1}\n', f"a file is written to Downloads: {said}")
        ok("(2)" in str(page("saveFile('Surf.cs2m-gamemode.json', 'x')")) and open(f).read() == '{"a":1}\n', "and never over another one")
        print("     https in the page (needs a network):", page("fetch(REPO).then(r => 'works', e => e.message)"))
        print("     clipboard:", page("navigator.clipboard ? navigator.clipboard.writeText('hello').then(() => 'ok', e => e.name) : 'none'"))
        print("     WebGL 2:", page("!!document.createElement('canvas').getContext('webgl2')"), " video:", page("['video/mp4; codecs=\"avc1.42E01E\"','video/webm; codecs=\"vp9\"'].map(t => document.createElement('video').canPlayType(t)).join(' ')"))

        # closing: unsaved gamemode, then what is still on its way to the disk
        page("draftDirty = true; 1"); close()
        ok(wait(lambda: page("!$('cfdlg').hidden && $('cflines').textContent.includes('not saved')")), "closing with unsaved changes asks")
        time.sleep(3.5); ok(m.poll() is None, "and waits for the answer")
        page("$('cfno').click(); 1"); time.sleep(0.5); ok(m.poll() is None and windows() and page("$('cfdlg').hidden"), "Cancel keeps it open")
        page("draftDirty = false; db.windowTest = 42; save(); 1"); close()
        ok(gone(m) and m.returncode == 0, "closing it ends the manager"); ok(not health(), "for real")
        ok(json.load(open(data + "/db.json")).get("windowTest") == 42, "the last change was saved first")
        size = json.load(open(data + "/window.json")); ok(size == {"width": 1440.0, "height": 900.0, "maximized": False, "light": False, "bg": "#0b0d0f"}, f"its size is kept: {size}")

        # a page that hangs cannot keep the window open
        pkg = os.path.join(tmp, "pkg"); os.makedirs(pkg + "/applications"); open(pkg + "/applications/cs2-manager.desktop", "w").close(); dirs = pkg + ":" + env.get("XDG_DATA_DIRS", "/usr/share")
        json.dump({"width": 1000.0, "height": 700.0, "maximized": False}, open(data + "/window.json", "w"))
        m = start("--open", XDG_DATA_DIRS=dirs); procs.append(m); wait(windows, 20); ok(not os.path.exists(entry), "an installed package's icon replaces ours"); at = page("innerWidth + \"x\" + innerHeight", 25); ok(at == "1000x700", f"it opens at the size it had: {at}")
        todo.put("for (;;) {}"); time.sleep(1); t = time.time(); close(); ok(gone(m, 12), f"a page that hangs does not keep it open ({time.time() - t:.1f} s)")

        # a manager without a window
        while not todo.empty(): todo.get()
        s = start("--headless"); procs.append(s); ok(wait(health), "--headless runs without one"); ok(not windows(), "no window")
        w1 = start("--open"); procs.append(w1); ok(wait(windows, 20) and page("cs2mWin.mine", 25) is False, "--open then opens a window on it")
        close(); ok(gone(w1) and w1.returncode == 0 and health(), "closing that one leaves the manager running")
        r = run("--browser"); ok(r.returncode == 0 and wait(lambda: opened()[4:] == [BASE + "/?token=s3cret"]), "--browser shows it in the browser")
        run("--stop"); ok(gone(s), "--stop")

        m = start("--open"); procs.append(m); ok(wait(windows, 20) and page("1", 25) == 1, "a window again")
        r = run("--stop"); ok(r.returncode == 0 and gone(m) and m.returncode == 0, "--stop closes the window with the manager")
        m = start("--open"); procs.append(m); wait(windows, 20); m.send_signal(signal.SIGTERM); ok(gone(m) and m.returncode == 0, "SIGTERM too")
        m = start("--open", CS2M_BIND="nonsense"); procs.append(m); ok(wait(windows, 20) and m.poll() is None, "a start that fails says so in a window")
        close(); ok(gone(m) and m.returncode == 1 and "bind must look like" in m.stderr.read(), "and exits with 1")
        two = [start("--open"), start("--open")]; procs += two; ok(wait(lambda: any(p.poll() == 0 for p in two), 20) and wait(windows, 20) and len(windows()) == 1, "two starts at once give one window")
        run("--stop"); ok(all(gone(p) for p in two), "closed")
        r = subprocess.run([BIN, "--open"], env={**env, "DISPLAY": ":987", "CS2M_BIND": "nonsense"}, capture_output=True, text=True, timeout=20); ok(r.returncode == 1 and "bind must" in r.stderr, "no display: it goes on without a window")
    finally:
        for p in procs:
            if p.poll() is None: p.kill()
        wm.terminate(); x.terminate()
print("all passed" if not fails else f"{fails} failed", flush=True); os._exit(1 if fails else 0)
