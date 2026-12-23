// Lineups that land on top of each other: hovering the pile spreads them in a ring (names, lines back to the spot), a click
// picks one, leaving closes it; a tap with no hover first opens the ring. A lone lineup is picked as before.
// usage: node lineup_fan.test.cjs <daemon url>   (any running daemon without a token; needs jsdom)
const [BASE] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0; const ok = (c, m) => { console.log((c ? "ok   " : "FAIL ") + m); if (!c) fails++; };
class ES { constructor() {} addEventListener() {} close() {} }
const api = async (method, path, body) => { const r = await fetch(BASE + path, { method, headers: { "content-type": "application/json" }, body: body && JSON.stringify(body) }); const t = await r.text(); return t ? JSON.parse(t) : null; };
(async () => {
  const errs = [];
  const L = (id, name, type, land) => ({ id, name, type, throw: [0.1, 0.9], land, stand: "", aim: "", how: "", notes: "" });
  await api("PUT", "/api/db", { maps: { de_dust2: { plays: [], lineups: [
    L("a", "Window smoke", "smoke", [0.5, 0.5]), L("b", "Pop flash", "flash", [0.505, 0.5]), L("c", "Deep flash", "flash", [0.5, 0.512]),
    L("d", "Lone molly", "molly", [0.2, 0.2]),
  ] } } });
  const dom = await require(process.env.JSDOM_PATH || "jsdom").JSDOM.fromURL(BASE, {
    runScripts: "dangerously", pretendToBeVisual: true,
    beforeParse(w) {
      w.fetch = (u, o) => fetch(new URL(u, BASE).href, o); w.EventSource = ES; w.ResizeObserver = class { observe() {} }; w.matchMedia = () => ({ matches: false });
      w.addEventListener("error", (e) => errs.push(e.message));
    },
  });
  const w = dom.window, $ = (id) => w.document.getElementById(id);
  const until = async (f, ms, what) => { const t = Date.now() + ms; while (Date.now() < t) { if (f()) return true; await sleep(100); } ok(false, "timed out: " + what); return false; };
  await until(() => $("tools").querySelectorAll("button").length && w.eval("M().lineups.length") === 4, 6000, "the lineups loaded");
  w.eval('toPt = e => [e.mx, e.my]; svg.setPointerCapture = () => {}; ui.vb = { x: 0, y: 0, s: 1000 }; ui.tool = "look"; draw()');
  const ev = (type, x, y) => { const e = new w.MouseEvent(type, { button: 0, bubbles: true, clientX: x, clientY: y }); e.mx = x; e.my = y; e.pointerId = 1; $("map").dispatchEvent(e); };
  const click = (x, y) => { ev("pointerdown", x, y); ev("pointerup", x, y); };
  const fanned = () => [...$("map").querySelectorAll(".fan .fanned")].map(g => g.dataset.id);
  const spot = (id) => JSON.parse(w.eval(`JSON.stringify(fanOut(ui.vb.s / 1000).at.filter(q => q.l.id === "${id}").map(q => [q.x, q.y])[0])`));

  ok(!fanned().length, "no ring before hovering");
  ev("pointermove", 502, 503);
  ok(fanned().join() === "a,b,c", "hovering the pile spreads its three lineups: " + fanned().join());
  const bAt = () => { const c = $("map").querySelector('.fanned[data-id="b"] circle[r="11"]'); return c && [+c.getAttribute("cx"), +c.getAttribute("cy")]; };
  const b0 = bAt(); await sleep(300); const b1 = bAt();
  ok(b0 && b1 && Math.hypot(b0[0] - 505, b0[1] - 500) < Math.hypot(b1[0] - 505, b1[1] - 500) - 5, `the markers slide out from their spot: ${b0} -> ${b1}`);
  ok(!$("map").querySelector(".fan > circle"), "no dark disc behind the ring");
  ok(!fanned().includes("d"), "the lone one stays out");
  ok($("map").querySelector(".fan").textContent.includes("Deep flash"), "with their names");
  ok($("map").querySelectorAll(".fan line").length === 3, "each with a line back to where it lands");
  const [bx, by] = spot("b");
  ok(Math.hypot(bx - 505, by - 500) > 15 && Math.hypot(bx - 505, by - 500) < 35, "spread a little away from the spot");
  ev("pointermove", bx, by);
  ok(fanned().length === 3, "moving onto a spread marker keeps the ring open");
  click(bx, by);
  ok(w.eval("ui.lineup") === "b", "a click picks it");
  ok(fanned().length === 3, "the ring stays while the pointer is in it");
  click(500, 500);
  ok(w.eval("ui.lineup") === "b", "a click inside the ring beside the markers changes nothing");
  ev("pointermove", 900, 900);
  ok(fanned().length === 3, "leaving slides it back in");
  await sleep(300);
  ok(!fanned().length && w.eval("ui.lineup") === "b", "then it is closed, the pick stays");
  ok(/<line[^>]*stroke="#f5e663"/.test($("map").innerHTML), "the picked flash draws its throw line");

  // No hover first (touch): the first tap opens the ring, the second picks.
  click(500, 505);
  ok(fanned().length === 3 && w.eval("ui.lineup") === "b", "a tap on the pile opens the ring without picking");
  const [cx, cy] = spot("c"); click(cx, cy);
  ok(w.eval("ui.lineup") === "c", "a tap on a spread marker picks it");
  $("map").dispatchEvent(new w.MouseEvent("pointerleave")); await sleep(300);
  ok(!fanned().length, "the pointer leaving the map closes it");

  ev("pointermove", 200, 200);
  ok(!fanned().length, "a lone lineup does not spread");
  click(200, 200);
  ok(w.eval("ui.lineup") === "d", "and is picked with one click");

  // Zoomed in far enough the markers no longer touch: no ring.
  w.eval("ui.vb = { x: 425, y: 425, s: 150 }; draw()");
  ev("pointermove", 500, 500);
  ok(!fanned().length, "zoomed in, the markers are apart: no ring");
  w.eval("ui.vb = { x: 0, y: 0, s: 1000 }; draw()");
  ev("pointermove", 502, 503);
  ok(fanned().length === 3, "zoomed out again it spreads");
  [...$("tools").querySelectorAll("button")].find(b => b.textContent.trim() === "Smoke").click();
  ok(!fanned().length, "another tool closes it");

  ok(errs.length === 0, "no page errors " + errs.join("; "));
  console.log(fails ? `${fails} failed` : "all passed");
  process.exit(fails ? 1 : 0);
})();
