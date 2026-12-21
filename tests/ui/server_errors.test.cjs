// The start error must stay visible across the panel's once-a-second refresh, and the panel must say whether the
// server is listening. usage: node server_errors.test.cjs <daemon url> <install dir> <game port>
// The daemon runs with CS2M_DISTRO=nixos and no steam-run on PATH, and cs2.sh in <install dir> is unrunnable.
const { JSDOM } = require(process.env.JSDOM_PATH || "jsdom");
const dgram = require("dgram");
const [BASE, INST, PORT] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0; const ok = (c, m) => { console.log((c ? "ok   " : "FAIL ") + m); if (!c) fails++; };
(async () => {
  const errs = []; let clip = "";
  const dom = await JSDOM.fromURL(BASE, { runScripts: "dangerously", pretendToBeVisual: true, beforeParse(w) {
    w.fetch = (u, o) => fetch(new URL(u, BASE).href, o); w.EventSource = class { addEventListener() {} };
    w.ResizeObserver = class { observe() {} }; w.matchMedia = () => ({ matches: false });
    Object.defineProperty(w.navigator, "clipboard", { value: { writeText: async (t) => { clip = t; } } });
    w.addEventListener("error", (e) => errs.push(e.message));
  } });
  const w = dom.window, $ = (id) => w.document.getElementById(id);
  const until = async (f, ms) => { const t = Date.now() + ms; while (Date.now() < t) { if (f()) return true; await sleep(100); } return false; };
  await until(() => !$("srvbtn").hidden, 6000);
  $("srvbtn").click(); await until(() => $("sstat").textContent === "Installed, stopped", 4000);
  $("sstart").click();
  await until(() => !$("serr").hidden, 3000);
  ok(!$("serr").hidden && $("serr").textContent.includes("steam-run"), "start error shown: " + $("serr").textContent.slice(0, 70) + "…");
  await sleep(3500); // three refresh cycles
  ok(!$("serr").hidden && $("serr").textContent.includes("steam-run"), "still shown after three refreshes (it used to vanish within a second)");
  $("scopylog").click(); await until(() => clip, 3000);
  ok(clip.includes("platform: linux / nixos") && clip.includes("last exit:") && clip.includes("interpreter (/bin/bash)"), "Copy log gives platform, last exit and the log lines");
  const upd = async o => { const f0 = w.fetch; w.fetch = async () => ({ ok: true, status: 200, json: async () => o }); await w.eval("updateCheck()"); w.fetch = f0; return $("upd"); };
  ok(!(await upd({ newer: true, latest: "9.0.0", current: "0.3.0", url: "https://github.com/a/b/releases" })).hidden && $("upd").textContent === "New version 9.0.0" && $("upd").href === "https://github.com/a/b/releases", "a newer version: a link in the header");
  ok((await upd({ newer: false, latest: "0.3.0", url: "https://github.com/a/b/releases" })).hidden && (await upd({ newer: true, latest: "9", url: "javascript:alert(1)" })).hidden, "up to date, or a link elsewhere: nothing");
  // Where the manager can install it (Windows): asks once per version, the link asks again
  const inst = { newer: true, latest: "9.0.0", current: "0.3.0", url: "https://github.com/a/b/releases", canInstall: true, stopsServer: true, players: 2 };
  const menu = () => $("choose").hidden ? "" : $("choose").textContent, item = t => [...$("choose").querySelectorAll("button")].find(b => b.textContent.startsWith(t));
  await upd(inst);
  ok(/Version 9.0.0 is out. Update now\?/.test(menu()) && menu().includes("stops the game server, with 2 players on it") && w.document.activeElement !== item("Update now"), "asks whether to update, without taking the keyboard: " + menu());
  item("Later").click(); await upd(inst);
  ok(menu() === "" && !$("upd").hidden, "Later: not asked again for this version, the link stays");
  const f1 = w.fetch, posts = []; w.fetch = async (u, o) => { if (o && o.method === "POST") { posts.push(u); return { ok: false, statusText: "x", json: async () => ({ error: "cannot write there" }) }; } return { ok: true, json: async () => inst }; };
  $("upd").dispatchEvent(new w.MouseEvent("click", { bubbles: true, cancelable: true })); await until(() => menu(), 2000); item("Update now").click(); await until(() => /Not updated/.test($("hint").textContent), 2000);
  ok(posts.join() === "/api/update" && $("hint").textContent.includes("cannot write there") && $("upd").textContent === "New version 9.0.0", "the link asks again; a failed update says why");
  w.fetch = f1; await upd({ newer: false });
  const cl = (t, n) => w.eval(`cleanLog(${JSON.stringify(t)}, ${JSON.stringify(n || [])})`);
  const dirty = ['"Bob Smith<2><[U:1:12345678]><CT>" ChangeTeam()', "Client 'Bob Smith' connected @ 203.0.113.9:27005 steamid:76561198000000001", "[All Chat][Bob Smith (12345678)]: my number is 555", "udp/ip : 127.0.0.2:27015 (public 203.0.113.7:27015)",
    '> sv_password "hunter2"', "sv_password = hunter2", "steamid : [G:1:1712] (85568392937164329)", "Loading /home/bob/x and C:\\Users\\bob\\y", "version 1.42.0.2", "[All Chat][Console (0)]: Hi"].join("\n");
  const cleaned = cl(dirty);
  ok(!/Bob|12345678|203\.0|7656119|8556|hunter2|555|bob/.test(cleaned) && cleaned.includes("127.0.0.2") && cleaned.includes("1.42.0.2") && cleaned.includes("[Console (0)]: Hi"), "a copied log names nobody: " + cleaned.replace(/\n/g, " | "));
  ok($("slogfile").textContent.includes("server-"), "the log file path is shown: " + $("slogfile").textContent.slice(-40));
  // now the user fixes it: set the wrapper, start again
  $("swrap").value = "bash"; $("sform").dispatchEvent(new w.Event("input", { bubbles: true })); $("ssave").click();   // bash from PATH: NixOS has no /bin/bash
  await until(() => $("hint").textContent.includes("saved"), 3000);
  $("sstart").click();
  await until(() => $("sstat").textContent.startsWith("Starting"), 4000);
  ok($("sstat").textContent === `Starting… waiting for port ${PORT}`, "running but not yet listening: " + $("sstat").textContent);
  ok($("sconnect").getAttribute("aria-disabled") === "false" && $("sconnect").title.includes("still starting"), "Connect works but warns it will probably time out");
  ok($("serr").hidden, "the old start error is cleared once the server runs");
  const sock = dgram.createSocket("udp4"); await new Promise((r) => sock.bind(+PORT, "0.0.0.0", r));
  await until(() => $("sstat").textContent.startsWith("Running"), 4000);
  ok($("sstat").textContent === `Running, ready on port ${PORT}` && $("sconnect").title === "", "when the port is open: " + $("sstat").textContent);
  sock.close();
  $("sstop").click(); await until(() => $("sstat").textContent === "Installed, stopped", 12000);
  ok(errs.length === 0, "no script errors" + (errs.length ? ": " + errs.join("; ") : ""));
  process.exit(fails ? 1 : 0);
})().catch((e) => { console.log("TEST ERROR", e); process.exit(1); });
