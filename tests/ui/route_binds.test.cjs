// Routes recorded in game (/route) show in Captures, preview on hover, and import onto the selected player of a play;
// the Key binds card turns keys into one console line.
// usage: node route_binds.test.cjs <daemon url>   (any running daemon without a token; needs jsdom)
const [BASE] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0; const ok = (c, m) => { console.log((c ? "ok   " : "FAIL ") + m); if (!c) fails++; };
class ES { constructor() {} addEventListener() {} close() {} }
const api = async (method, path, body) => { const r = await fetch(BASE + path, { method, headers: { "content-type": "application/json" }, body: body && JSON.stringify(body) }); return r.status === 204 ? null : r.json(); };
(async () => {
  const errs = [];
  for (const c of await api("GET", "/api/inbox")) await api("DELETE", "/api/inbox/" + c.id);
  await api("PUT", "/api/db", { maps: { de_dust2: { radar: { pos_x: -2476, pos_y: 3239, scale: 4.4 }, lineups: [], plays: [] } } });
  // A walk with many close points: the import keeps one every ~12 px and the last.
  const path = []; for (let i = 0; i <= 40; i++) path.push([-1000 + i * 25, 500 + i * 10, 0, i * 0.125]);
  const r = await api("POST", "/api/throw", { type: "route", map: "de_dust2", name: "Long A walk", game: { path, team: "T", player: "Player", steamid: "1" }, t: { length: 5 } });
  ok(r && r.type === "route" && r.id, "the manager accepts route captures");
  const bad = await fetch(BASE + "/api/throw", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ type: "walk" }) });
  ok(bad.status === 400, "other types are still refused");
  const dom = await require(process.env.JSDOM_PATH || "jsdom").JSDOM.fromURL(BASE, {
    runScripts: "dangerously", pretendToBeVisual: true,
    beforeParse(w) {
      w.fetch = (u, o) => fetch(new URL(u, BASE).href, o); w.EventSource = ES; w.ResizeObserver = class { observe() {} }; w.matchMedia = () => ({ matches: false });
      w.addEventListener("error", (e) => errs.push(e.message));
    },
  });
  const w = dom.window, $ = (id) => w.document.getElementById(id);
  const until = async (f, ms, what) => { const t = Date.now() + ms; while (Date.now() < t) { if (f()) return true; await sleep(100); } ok(false, "timed out: " + what); return false; };
  const card = (name) => [...$("inbox").querySelectorAll(".cap")].find(c => c.textContent.includes(name));
  await until(() => card("Long A walk"), 6000, "route listed");
  w.eval('if (ui.map !== "de_dust2") useMap("de_dust2")');
  ok(card("Long A walk").textContent.includes("Route, 5 s, T"), "the card says it is a route, how long and which side");
  card("Long A walk").dispatchEvent(new w.Event("mouseenter"));
  ok($("map").innerHTML.includes("Long A walk") && $("map").innerHTML.includes("<polyline"), "hovering draws the route");
  card("Long A walk").dispatchEvent(new w.Event("mouseleave"));

  // Import without a play: asks for one and keeps the capture
  [...card("Long A walk").querySelectorAll("button")].find(b => b.textContent === "Import").click();
  ok(card("Long A walk"), "without a play it stays in Captures");
  // Make a play, import: a menu asks which player (player 1 is selected, the route goes to player 3)
  $("newPlay").click();
  [...card("Long A walk").querySelectorAll("button")].find(b => b.textContent === "Import").click();
  ok(!$("choose").hidden && $("choose").querySelectorAll("button").length === 5 && card("Long A walk"), "Import asks which player, nothing imported yet");
  [...$("choose").querySelectorAll("button")].find(b => b.textContent.startsWith("Player 3")).click();
  await until(() => !card("Long A walk"), 3000, "imported");
  ok($("choose").hidden && w.eval("ui.player") === 2, "the menu closes; player 3 is selected");
  ok(!$("toast").hidden && $("toast").textContent.includes("player 3"), "the message shows in a bubble: " + $("toast").textContent);
  const pa = w.eval("JSON.stringify(stp().paths)");
  const paths = JSON.parse(pa), p3 = paths.find(q => q.p === 2);
  ok(p3 && p3.pts.length >= 2 && p3.pts.length < path.length, `on player 3, thinned out: ${p3 && p3.pts.length} of ${path.length} points`);
  ok(p3 && p3.pts[0][2] === 0 && p3.pts[p3.pts.length - 1][2] === 5, "real timing kept: 0 s to 5 s");
  ok(p3 && p3.pts.slice(1, -1).every(q => q[2] === undefined), "key points only at the start and the end");
  const last = p3.pts[p3.pts.length - 1], want = [(-1000 + 40 * 25 + 2476) / 4.4 / 1024, (3239 - (500 + 400)) / 4.4 / 1024];
  ok(Math.abs(last[0] - want[0]) < 0.001 && Math.abs(last[1] - want[1]) < 0.001, "ends where the walk ended (radar coordinates)");

  // Key binds
  ok($("bdlist").querySelectorAll("input").length >= 8 && $("bdcopy").disabled, "the binds card lists the commands; nothing to copy yet");
  // Every command of the plugin's own /menu is in the page's list and, unless it needs something typed after it or is rarely used, in the key binds
  const cs = require("fs").readFileSync(require("path").join(__dirname, "../../plugin/CaptureThrows/Help.cs"), "utf8");
  const cmds = [...cs.matchAll(/^    new\("\w+", "([^"]+)"(?:.*Alias: "([^"]+)")?/gm)].map(m => [m[1], m[2]]), typed = ["name", "rcon", "l", "team", "start", "ready win", "ready skip"];
  const table = [...w.document.querySelectorAll("table.cmds code")].map(c => c.textContent).join(" , ").replace("/train smokes|flashes|mollies|he", "/train smokes , /train flashes , /train mollies , /train he") + " ";
  const noRow = cmds.flat().filter(c => c && !new RegExp("/" + c + "[ ,|]").test(table)), bound = w.eval("BINDS.map(b => b[0].slice(4))");
  const noKey = cmds.filter(([n, a]) => !typed.includes(n) && !bound.some(b => [n, a].includes(b) || b.startsWith(n + " "))).map(c => c[0]);
  const gone = bound.filter(b => !cmds.some(([n, a]) => [n, a].includes(b) || [n, a].includes(b.split(" ")[0])));
  ok(cmds.length > 40 && !noRow.length, `all ${cmds.length} commands are in the list on the Server tab` + (noRow.length ? ": missing " + noRow : ""));
  ok(!noKey.length && !gone.length, "and in the key binds" + (noKey.length ? ": missing " + noKey : "") + (gone.length ? ": gone " + gone : ""));
  const key = (cmd, v) => { const i = $("bd-" + cmd); i.value = v; i.dispatchEvent(new w.Event("input")); };
  key("css_noclip", "N"); key("css_clear", "k");
  ok($("bdline").value === 'bind "n" "css_noclip"; bind "k" "css_clear"', "one console line: " + $("bdline").value);
  ok(w.eval("unbindLine()") === 'unbind "n"; unbind "k"; bind "n" "css_noclip"; bind "k" "css_clear"' && !$("bdclear").disabled, "Clear conflicting binds unbinds those keys first: " + w.eval("unbindLine()"));
  // Copy shows it on the button and in a line under the row (the hint bar is on another tab)
  let clip = null; Object.defineProperty(w.navigator, "clipboard", { configurable: true, value: { writeText: async t => { clip = t; } } });
  $("bdclear").click(); await sleep(50);
  const msg = $("bdline").closest(".row").nextElementSibling;
  ok(clip === w.eval("unbindLine()") && $("bdclear").textContent === "Copied ✓" && msg && msg.classList.contains("copymsg") && /Copied with unbinds/.test(msg.textContent),
    "Clear conflicting binds copies and says so: " + $("bdclear").textContent + " / " + (msg && msg.textContent));
  $("bdcopy").click(); await sleep(50);
  ok(clip === $("bdline").value && $("bdcopy").textContent === "Copied ✓" && /Copied\. Paste/.test(msg.textContent), "Copy says so too");
  await sleep(1700); ok($("bdcopy").textContent === "Copy" && $("bdclear").textContent === "Clear conflicting binds", "the labels come back");
  Object.defineProperty(w.navigator, "clipboard", { configurable: true, value: { writeText: async () => { throw new Error("denied"); } } });
  w.document.execCommand = () => false;
  $("bdcopy").click(); await sleep(50);
  ok($("bdcopy").textContent === "Copy failed" && msg.classList.contains("bad") && msg.textContent.includes('bind "n" "css_noclip"'), "no clipboard: shows the line to copy by hand");
  key("css_bot", 'x"; quit'); ok($("bdline").value === 'bind "n" "css_noclip"; bind "k" "css_clear"; bind "xquit" "css_bot"', "quotes, ; and spaces are dropped from keys: " + $("bdline").value);
  key("css_bot", ""); key("css_noclip", ""); key("css_clear", "");
  ok($("bdcopy").disabled && $("bdclear").disabled, "cleared");

  ok(errs.length === 0, "no page errors " + errs.join("; "));
  for (const c of await api("GET", "/api/inbox")) await api("DELETE", "/api/inbox/" + c.id);
  console.log(fails ? `\n${fails} failed` : "\nall passed");
  process.exit(fails ? 1 : 0);
})();
