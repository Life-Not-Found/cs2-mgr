// Drives "Go to in CS2" on a lineup and the "Who can join" choice (friends over the Steam relay) in jsdom against a
// real daemon with a fake SteamCMD and fake server.
// usage: node goto_friends.test.cjs <daemon url> <fake steamcmd> <install dir>   (daemon started with CS2M_NEED_GB=0)
const fs = require("fs"), path = require("path");
const [BASE, FAKE, INST] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0; const ok = (c, m) => { console.log((c ? "ok   " : "FAIL ") + m); if (!c) fails++; };
class ES { constructor() {} addEventListener() {} close() {} }
const api = async (method, path, body) => { const r = await fetch(BASE + path, { method, headers: { "content-type": "application/json" }, body: body && JSON.stringify(body) }); return r.status === 204 ? null : r.json(); };
(async () => {
  const errs = [];
  await api("PUT", "/api/server/config", { installDir: INST, steamcmd: FAKE, port: 27022, host: "127.0.0.1" });
  await api("POST", "/api/server/install");
  for (let i = 0; i < 100 && !(await api("GET", "/api/server")).installed; i++) await sleep(200);
  const game = { pos: [1, 2, 3], ang: [-10, 90, 0], land: [4, 5, 6] };
  await api("PUT", "/api/db", { maps: { de_dust2: { lineups: [
    { id: "win", name: "Window", type: "smoke", throw: [0.3, 0.3], land: [0.5, 0.5], how: "Jump throw", game },
    { id: "drawn", name: "Drawn", type: "flash", throw: [0.2, 0.2], land: [0.4, 0.4] }],
    jumps: [{ id: "xb", name: "Xbox", game: { pos: [1, 2, 3], ang: [0, 90, 0], land: [4, 5, 60], hops: [{ from: [1, 2, 3], speed: 250, to: [4, 5, 60] }], bases: [], path: [] } }] } } });
  const dom = await require(process.env.JSDOM_PATH || "jsdom").JSDOM.fromURL(BASE, {
    runScripts: "dangerously", pretendToBeVisual: true,
    beforeParse(w) {
      w.fetch = (u, o) => fetch(new URL(u, BASE).href, o); w.EventSource = ES; w.ResizeObserver = class { observe() {} }; w.matchMedia = () => ({ matches: false });
      w.addEventListener("error", (e) => errs.push(e.message));
    },
  });
  const w = dom.window, $ = (id) => w.document.getElementById(id);
  const until = async (f, ms, what) => { const t = Date.now() + ms; while (Date.now() < t) { if (f()) return true; await sleep(100); } ok(false, "timed out: " + what + "; the page says: " + $("hint").textContent); return false; };
  const btn = (name) => [...$("nades").querySelectorAll("button")].find(b => b.textContent.includes(name));
  await until(() => !$("srvbtn").hidden && btn("Window"), 6000, "manager and lineups loaded");

  // Go to in CS2
  btn("Drawn").click();
  ok($("gotol").hidden, "a lineup drawn on the radar only has no Go to button");
  btn("Window").click();
  ok(!$("gotol").hidden, "a lineup recorded in game has Go to in CS2");
  $("gotol").click();
  await until(() => $("hint").textContent.startsWith("Starting the server on de_dust2"), 4000, "go to answered");
  ok($("hint").textContent.includes("CS2 opens and joins when the server is ready"), "hint: " + $("hint").textContent.slice(0, 120));
  const g = await api("GET", "/api/server/goto");
  ok(g && g.map === "de_dust2" && g.lineup.id === "win", "the lineup waits for the plugin");
  const st = await api("GET", "/api/server");
  ok(st.running && st.session.map === "de_dust2", "the server runs on the lineup's map");

  [...$("jumps").querySelectorAll("button")][0].click();
  ok(!$("gotoj").hidden, "a skill jump has it too");
  $("gotoj").click();
  await until(() => $("hint").textContent.includes("where the jump starts") || $("hint").textContent.startsWith("Putting you on the spot"), 4000, "go to the jump answered");
  const gj = await api("GET", "/api/server/goto");
  ok(gj && gj.map === "de_dust2" && gj.jump && gj.jump.id === "xb" && !gj.lineup, "the jump waits for the plugin");

  // Playing with friends: who can join, the token steps
  $("srvbtn").click();
  await until(() => $("shost").value === "127.0.0.1", 4000, "settings form filled");
  ok($("sjoin").value === "lan" && $("stokenw").hidden, "home network by default: no token steps");
  ok(![...$("sjoin").options].some(o => o.value === "relay") && !$("sfrcopy") && !$("sfriends"), "no Steam relay choice, no Copy for friends");
  $("sjoin").value = "open"; $("sjoin").dispatchEvent(new w.Event("change", { bubbles: true }));
  const link = $("stokenw").querySelector("a");
  ok(!$("stokenw").hidden && link && link.href === "https://steamcommunity.com/dev/managegameservers" && link.target === "_blank", "Anyone with my address shows the token steps with a link to Steam's token page");
  ok($("sjoinq").dataset.tip.includes("port") && $("sjoinhelp").textContent.includes("token"), "explains port forwarding behind ?, says it needs a token: " + $("sjoinhelp").textContent);
  $("sfrsave").click();
  ok($("sfrnote").textContent.includes("Paste a server token first") && (await api("GET", "/api/server")).config.lan, "saving without a token asks for one");
  $("sgslt").value = "ABC123"; $("sgslt").dispatchEvent(new w.Event("input", { bubbles: true }));
  $("sfrsave").click();
  await until(() => $("sfrnote").textContent.startsWith("Saved"), 3000, "saved");
  const cfg = (await api("GET", "/api/server")).config;
  ok(!("relay" in cfg) && cfg.lan === false && cfg.gslt === "ABC123", "saved: open, token");
  ok($("sfrnote").textContent.includes("Restart"), "running: says restart to apply");

  await api("POST", "/api/server/stop");
  ok(errs.length === 0, "no script errors" + (errs.length ? ": " + errs.join("; ") : ""));
  console.log(fails ? `\n${fails} FAILED` : "\nall passed");
  process.exit(fails ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(1); });
