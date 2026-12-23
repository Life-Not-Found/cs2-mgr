// A flash lineup can have a bot to blind: Add bot to blind, a click on the map puts it there (world x, y; facing the throw
// spot), the map draws it, Remove takes it away; the trainer feed carries it as target; /flashbot in game
// (POST /api/trainer/lineup/bot) reaches the page as an SSE "lineup" with bot.
// usage: node flash_bot.test.cjs <daemon url>   (any running daemon without a token; needs jsdom)
const [BASE] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0; const ok = (c, m) => { console.log((c ? "ok   " : "FAIL ") + m); if (!c) fails++; };
class ES { constructor() {} addEventListener() {} close() {} }
const api = async (method, path, body) => { const r = await fetch(BASE + path, { method, headers: { "content-type": "application/json" }, body: body && JSON.stringify(body) }); const t = await r.text(); let j = null; try { j = t ? JSON.parse(t) : null; } catch (e) { j = t; } return { status: r.status, j }; };
(async () => {
  const errs = [];
  const radar = { pos_x: -2476, pos_y: 3239, scale: 4.4 };
  const L = (id, type) => ({ id, name: id, type, throw: [0.3, 0.6], land: [0.5, 0.4], stand: "", aim: "", how: "", notes: "", game: { pos: [-1000, 600, 0], ang: [0, 0, 0], land: [-276, 1437, 40] } });
  await api("PUT", "/api/db", { maps: { de_dust2: { radar, plays: [], lineups: [L("Pop flash", "flash"), L("Window smoke", "smoke")] } } });
  const dom = await require(process.env.JSDOM_PATH || "jsdom").JSDOM.fromURL(BASE, {
    runScripts: "dangerously", pretendToBeVisual: true,
    beforeParse(w) {
      w.fetch = (u, o) => fetch(new URL(u, BASE).href, o); w.EventSource = ES; w.ResizeObserver = class { observe() {} }; w.matchMedia = () => ({ matches: false });
      w.addEventListener("error", (e) => errs.push(e.message));
    },
  });
  const w = dom.window, $ = (id) => w.document.getElementById(id);
  const until = async (f, ms, what) => { const t = Date.now() + ms; while (Date.now() < t) { if (await f()) return true; await sleep(100); } ok(false, "timed out: " + what); return false; };
  await until(() => $("tools").querySelectorAll("button").length && w.eval("M().lineups.length") === 2, 6000, "the lineups loaded");
  w.eval('toPt = e => [e.mx, e.my]; svg.setPointerCapture = () => {}; ui.vb = { x: 0, y: 0, s: 1000 }; ui.tool = "look"');
  const ev = (type, x, y) => { const e = new w.MouseEvent(type, { button: 0, bubbles: true, clientX: x, clientY: y }); e.mx = x; e.my = y; e.pointerId = 1; $("map").dispatchEvent(e); };
  const sel = (id) => w.eval(`ui.lineup = ${JSON.stringify(id)}; ui_()`);
  const bot = () => JSON.parse(w.eval('JSON.stringify(nade() && nade().bot || null)'));

  sel("Window smoke");
  ok($("fbot").hidden, "a smoke has no bot to blind");
  sel("Pop flash");
  ok(!$("fbot").hidden && $("fbot").textContent === "Add bot to blind" && $("fbotx").hidden && $("fbotn").hidden, "a recorded flash offers one");
  $("fbot").click();
  ok($("fbot").textContent === "Click the map…" && $("hint").textContent.includes("where the enemy stands"), "it asks for a click on the map");
  ev("pointerdown", 600, 300); ev("pointerup", 600, 300);
  const b = bot(), wx = Math.round(radar.pos_x + 0.6 * 1024 * radar.scale), wy = Math.round(radar.pos_y - 0.3 * 1024 * radar.scale);
  ok(b && b.pos.length === 2 && b.pos[0] === wx && b.pos[1] === wy, `placed at the clicked spot in world units: ${b && b.pos} (${wx}, ${wy})`);
  const yaw = Math.round(Math.atan2(600 - wy, -1000 - wx) * 180 / Math.PI);
  ok(b && b.yaw === yaw && b.crouch === false, `facing where the flash is thrown from: ${b && b.yaw} (${yaw})`);
  ok(w.eval("ui.lineup") === "Pop flash", "the click did not pick anything else");
  const pin = () => { const t = $("map").querySelector(".botmark").getAttribute("transform").match(/translate\(([-\d.]+) ([-\d.]+)\) rotate\(([-\d.]+)\)/); return t.slice(1).map(Number); };
  ok($("map").querySelector(".botmark path") && Math.abs(pin()[0] - 600) < 1 && Math.abs(pin()[1] - 300) < 1, "the map draws the bot as a pin: " + pin());
  ok(pin()[2] === -yaw, "its point is where it looks");
  ok($("map").querySelector(".botmark path").getAttribute("fill") === "#f5e663", "yellow, like flashes");
  // Turn: drag the handle past the point; up on the map is world yaw 90.
  const on = (el, type, x, y) => { const e = new w.MouseEvent(type, { button: 0, bubbles: true }); e.mx = x; e.my = y; e.pointerId = 1; el.dispatchEvent(e); };
  on($("map").querySelector('.bothandle[data-h="turn"]'), "pointerdown", 0, 0); ev("pointermove", 600, 200); ev("pointerup", 600, 200);
  ok(bot().yaw === 90 && pin()[2] === -90 && $("hint").textContent.includes("90°"), "dragging the handle turns it: " + bot().yaw);
  on($("map").querySelector('.bothandle[data-h="turn"]'), "pointerdown", 0, 0); ev("pointermove", 500, 300); ev("pointerup", 500, 300);
  ok(Math.abs(bot().yaw) === 180, "and the other way: " + bot().yaw);
  ok(JSON.stringify(bot().pos) === JSON.stringify([wx, wy]), "turning does not move it");
  // Move: drag the pin.
  on($("map").querySelector('.bothandle[data-h="move"] path'), "pointerdown", 0, 0); ev("pointermove", 650, 350); ev("pointerup", 650, 350);
  ok(bot().pos[0] === Math.round(radar.pos_x + 0.65 * 1024 * radar.scale) && Math.abs(bot().yaw) === 180 && w.eval("ui.lineup") === "Pop flash", "dragging the pin moves it, still looking the same way");
  w.eval("undo()"); ok(bot().pos[0] === wx, "undo puts it back");
  ok($("fbot").textContent === "Move bot" && !$("fbotx").hidden && !$("fbotn").hidden, "then Move bot, Remove bot and a note");
  sel("Window smoke"); ok(!$("map").querySelector(".botmark"), "only the selected flash draws its bot"); sel("Pop flash");

  await until(async () => { const t = (await api("GET", "/api/trainer")).j; const l = t && t.maps[0] && t.maps[0].lineups.find(x => x.id === "Pop flash"); return l && l.target && Math.abs(l.targetYaw) === 180 && l.target[0] === wx; }, 4000, "saved");
  const t = (await api("GET", "/api/trainer")).j.maps[0].lineups;
  ok(JSON.stringify(t.find(x => x.id === "Pop flash").target) === JSON.stringify([wx, wy]) && Math.abs(t.find(x => x.id === "Pop flash").targetYaw) === 180, "the trainer feed carries it as the target, turned");
  ok(!("target" in t.find(x => x.id === "Window smoke")), "the smoke has none");

  // /flashbot in game
  ok((await api("POST", "/api/trainer/lineup/bot", { id: "Window smoke", bot: { pos: [1, 2, 3], yaw: 0 } })).status === 409, "a smoke cannot have one");
  ok((await api("POST", "/api/trainer/lineup/bot", { id: "Pop flash", bot: { pos: [1] } })).status === 400, "a bad spot is refused");
  ok((await api("POST", "/api/trainer/lineup/bot", { id: "nope", bot: null })).status === 404, "an unknown lineup is 404");
  const r = await api("POST", "/api/trainer/lineup/bot", { id: "Pop flash", bot: { pos: [100, 200, 30], yaw: 90, crouch: true } });
  ok(r.status === 200 && r.j.bot.crouch === true, "/flashbot here saves it");
  w.eval(`replacedLineup(${JSON.stringify(r.j)})`);
  ok(JSON.stringify(bot().pos) === "[100,200,30]" && $("hint").textContent.includes("bot to blind now"), "the page takes it from the event");
  const db = (await api("GET", "/api/db")).j, fl = db.maps.de_dust2.lineups.find(l => l.id === "Pop flash");
  ok(fl.bot && fl.bot.yaw === 90 && !fl.resync, "kept in the playbook, without moving the lineup's markers");
  w.eval('replacedLineup({ id: "Pop flash", bot: null })');
  ok(!bot() && $("fbot").textContent === "Add bot to blind", "/flashbot off takes it away");
  $("fbot").click(); ev("pointerdown", 500, 500); ev("pointerup", 500, 500);
  ok(bot(), "placed again");
  $("fbotx").click();
  ok(!bot() && !$("map").querySelector(".botmark") && $("hint").textContent.includes("by where it lands"), "Remove bot takes it away");
  $("fbot").click(); w.document.dispatchEvent(new w.KeyboardEvent("keydown", { key: "Escape" }));
  ok($("fbot").textContent === "Add bot to blind" && !w.eval("ui.botFor"), "Esc cancels the click");

  ok(errs.length === 0, "no page errors " + errs.join("; "));
  console.log(fails ? `${fails} failed` : "all passed");
  process.exit(fails ? 1 : 0);
})();
