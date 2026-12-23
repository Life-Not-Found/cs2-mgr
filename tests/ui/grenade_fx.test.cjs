// Grenade effects and captured flight times: a smoke shows its cloud, a flash its range ring, a molotov its fire (for
// the selected lineup or the open step, and in playback while the grenade is active); a captured lineup's throw is
// always its real flight time before it lands, on the timeline and in playback.
// usage: node grenade_fx.test.cjs <daemon url>   (any running daemon without a token; needs jsdom; the map catalog is faked)
const [BASE] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0; const ok = (c, m) => { console.log((c ? "ok   " : "FAIL ") + m); if (!c) fails++; };
class ES { constructor() {} addEventListener() {} close() {} }
const api = async (method, path, body) => { const r = await fetch(BASE + path, { method, headers: { "content-type": "application/json" }, body: body && JSON.stringify(body) }); return r.status === 204 ? null : r.json(); };
const CATALOG = { count: 1, maps: { de_dust2: { display_name: "Dust II", radar_paths: ["https://example.invalid/de_dust2_radar_psd.png"], radar_info: { pos_x: -2476, pos_y: 3239, scale: 4.4 } } } };
(async () => {
  const errs = [];
  // captured smoke: 2.4 s in the air; a hand-placed flash and molotov
  const path = [[-1000, 1000, 100, 0], [-500, 800, 300, 1.2], [0, 600, 50, 2.4]];
  await api("PUT", "/api/db", { maps: { de_dust2: {
    lineups: [
      { id: "sm", name: "Xbox", type: "smoke", throw: [0.3, 0.3], land: [0.55, 0.55], game: { pos: [-1000, 1000, 100], land: [0, 600, 50], path } },
      { id: "fl", name: "Pop", type: "flash", throw: [0.2, 0.7], land: [0.3, 0.6] },
      { id: "mo", name: "Fire", type: "molly", throw: [0.7, 0.2], land: [0.75, 0.3] },
    ],
    plays: [{ id: "p1", name: "Exec", side: "T", notes: "", steps: [{ id: "s1", name: "Go", notes: "", paths: [], texts: [], lineups: ["sm", "fl"], lt: { fl: 1 } }] }],
  } } });
  const dom = await require(process.env.JSDOM_PATH || "jsdom").JSDOM.fromURL(BASE, {
    runScripts: "dangerously", pretendToBeVisual: true,
    beforeParse(w) {
      w.fetch = (u, o) => String(u).includes("available.json") ? Promise.resolve(new Response(JSON.stringify(CATALOG), { headers: { "content-type": "application/json" } })) : fetch(new URL(u, BASE).href, o);
      w.EventSource = ES; w.ResizeObserver = class { observe() {} }; w.matchMedia = () => ({ matches: false });
      w.addEventListener("error", (e) => errs.push(e.message));
    },
  });
  const w = dom.window, $ = (id) => w.document.getElementById(id), E = (s) => w.eval(s);
  const until = async (f, ms, what) => { const t = Date.now() + ms; while (Date.now() < t) { if (f()) return true; await sleep(100); } ok(false, "timed out: " + what); return false; };
  await until(() => $("mapsel").options.length >= 1 && E("!!srv"), 6000, "catalog and manager");
  $("mapsel").value = "de_dust2"; $("mapsel").dispatchEvent(new w.Event("change", { bubbles: true }));
  const fx = (t) => $("map").querySelectorAll(`circle[fill="url(#fx-${t})"]`).length;

  ok(E("flightOf(M().lineups.find(l => l.id === 'sm'))") === 2.4, "flight time comes from the capture's path");
  ok(fx("smoke") === 0 && fx("flash") === 0, "no play, nothing selected: no effect areas");
  E("ui.lineup = 'sm'; ui_()");
  ok(fx("smoke") === 1, "selected smoke shows its cloud");
  ok(!$("flightw").hidden && $("flightw").textContent.includes("2.40 s"), "lineup panel shows the flight: " + $("flightw").textContent);
  const r = +$("map").querySelector('circle[fill="url(#fx-smoke)"]').getAttribute("r"), want = 149 * 1000 / (4.4 * 1024);
  ok(Math.abs(r - want) < 0.5, `cloud is ~149 units across the radar's scale (${r} vs ${want.toFixed(1)})`);
  E("ui.lineup = 'mo'; ui_()");
  ok(fx("molly") === 1, "selected molotov shows its fire");

  E("pick('p1')"); E("ui.lineup = null; ui_()");
  const core = () => $("map").querySelectorAll('circle[fill="#fffbe0"]').length;
  ok(fx("smoke") === 1 && core() === 1 && fx("molly") === 0, "a play's open step shows its lineups' areas (flash: its core; not other lineups')");
  const s = "M().plays[0].steps[0]";
  ok(E(`ltime(${s}, 'sm')`) === 2.4 && E(`ttime(${s}, 'sm')`) === 0, "captured smoke with no time set: thrown at 0, lands at 2.4");
  E(`${s}.th = { sm: 0.1 }; ${s}.lt.sm = 5`);
  ok(Math.abs(E(`ttime(${s}, 'sm')`) - 2.6) < 1e-9, "landing at 5 s means thrown at 2.6 s (hand-set throw time ignored)");
  E(`${s}.lt.sm = 1`);
  ok(E(`ltime(${s}, 'sm')`) === 2.4, "it cannot land before its flight time");
  ok(Math.abs(E(`ttime(${s}, 'fl')`) - 0.2) < 1e-9, "hand-placed flash keeps the default 0.8 s");
  ok(String($("tl").innerHTML).includes("Flight 2.40 s"), "timeline bar names the captured flight");

  // playback: during the flight the grenade follows the path, after it the cloud shows, ~18 s later it is gone
  E(`${s}.lt.sm = 3; renderTL()`);
  E("ui.t = 1.8; draw()");   // 1.2 s into the flight: the path's middle point
  const mid = E("worldToNorm(M(), [-500, 800])").map(v => v * 1000);
  const dot = [...$("map").querySelectorAll('circle[r]')].find(c => Math.abs(+c.getAttribute("cx") - mid[0]) < 0.5 && Math.abs(+c.getAttribute("cy") - mid[1]) < 0.5);
  ok(!!dot && fx("smoke") === 0, "mid-flight the grenade is on the captured path and no cloud yet");
  E("ui.t = 4; draw()");
  ok(fx("smoke") === 1, "a second after landing the cloud is there");
  E("ui.t = 1.2; draw()");
  ok(fx("flash") === 1, "flash pops at 1 s and shows its ring briefly");
  E("ui.t = 3.5; draw()");
  ok(fx("flash") === 0, "flash ring gone after 2 s");

  // flash cone: added by hand, dragged by its handles, removed again
  E("ui.t = 0; stop(); ui.lineup = 'fl'; ui_()");
  ok(!$("conew").hidden && $("cone").textContent === "Add flash cone", "a flash offers Add flash cone");
  ok(fx("flash") === 1, "just selected, a flash without a cone plays its burst");
  await sleep(1200);
  ok(fx("flash") === 0 && core() === 1, "after the burst: a faint ring and the core stay");
  $("cone").click();
  const cone = () => $("map").querySelector('path[fill="url(#fxc-fl)"]');
  ok(!!cone() && $("cone").textContent === "Remove flash cone", "Add flash cone draws a cone");
  ok(JSON.stringify(E("M().lineups.find(l => l.id === 'fl').cone")) === JSON.stringify({ dir: -45, w: 70, len: 1500 }), "it points on along the throw, 70 degrees, 1500 units");
  ok($("map").querySelectorAll(".conehandle").length === 2, "the selected cone has a tip and an edge handle");
  E("toPt = e => [e.mx, e.my]; svg.setPointerCapture = () => {}");
  const ev = (t, el, x, y) => { const e = new w.MouseEvent(t, { button: 0, bubbles: true }); e.mx = x; e.my = y; e.pointerId = 1; el.dispatchEvent(e); };
  const [cx, cy] = E("fxCenter(M(), M().lineups.find(l => l.id === 'fl'))"), u = E("fxUnit(M())");
  ev("pointerdown", $("map").querySelector('.conehandle[data-h="tip"]'), 0, 0); ev("pointermove", $("map"), cx + 800 * u, cy); ev("pointerup", $("map"), cx + 800 * u, cy);
  let c = E("M().lineups.find(l => l.id === 'fl').cone");
  ok(c.dir === 0 && c.len === 800, "dragging the tip turns and shortens it: " + JSON.stringify(c));
  ev("pointerdown", $("map").querySelector('.conehandle[data-h="edge"]'), 0, 0); ev("pointermove", $("map"), cx, cy + 500 * u); ev("pointerup", $("map"), cx, cy + 500 * u);
  c = E("M().lineups.find(l => l.id === 'fl').cone");
  ok(c.w === 180, "dragging the edge widens it: " + JSON.stringify(c));
  E("ui.t = 1.2; draw()");
  ok(!!cone(), "in playback the cone shows when the flash pops");
  E("ui.t = 3.5; draw()");
  ok(!cone(), "and is gone after 2 s");
  E("ui.t = 0; draw()"); $("cone").click();
  ok(!cone() && E("!M().lineups.find(l => l.id === 'fl').cone"), "Remove flash cone takes it away");

  // a wallbang capture: imported like a throw, listed under Wallbangs, its spray dots and target on the map, no effect area
  const bang = { id: "wb1", type: "wallbang", map: "de_dust2", name: "Door", how: "AK-47, 5 shots",
    game: { pos: [-1000, 1000, 64], ang: [0, 0, 0], land: [-500, 1000, 64], weapon: "weapon_ak47", spray: [[-500, 990, 60], [-500, 1010, 70], [-500, 1000, 66]],
            normal: [1, 0, 0], target: [-300, 1000, 0], path: [[-1000, 1000, 64, 0], [-500, 1000, 64, 0.01], [-200, 1000, 40, 0.02]] } };
  E("pick(null)"); const lb = E(`addThrow(${JSON.stringify(bang)})`);
  ok(lb.type === "wallbang" && E("ui.lineup") === lb.id, "a wallbang capture imports as a wallbang lineup");
  ok($("map").querySelectorAll("circle.spray").length === 3 && !!$("map").querySelector("path.target"), "selected: a dot per bullet through the wall and the target");
  ok($("map").querySelectorAll('circle[fill^="url(#fx-"]').length === 0, "a wallbang has no effect area");
  ok([...w.document.querySelectorAll("#nades .lgrp")].some(e => e.className === "lgrp" && e.textContent === "Wallbangs (1)"), "listed under Wallbangs");
  E("ui.lineup = null; ui_()");
  ok($("map").querySelectorAll("circle.spray").length === 0, "not selected: no spray dots");
  E(`ui.preview = ${JSON.stringify(bang)}; draw()`);
  ok($("map").querySelectorAll("circle.spray").length === 3, "a wallbang capture's preview shows its spray too");
  E("ui.preview = null; draw()");
  // /adjust + /s in the game: the manager sends the new recording, the marker moves to where it now stands
  const moved = { ...bang.game, pos: [-900, 1100, 64] };
  E(`replacedLineup(${JSON.stringify({ id: lb.id, game: moved, prev: bang.game })})`);
  const l2 = E(`M().lineups.find(l => l.id === '${lb.id}')`), want2 = E(`worldToNorm(M(), [-900, 1100, 64])`);
  ok(l2.game.pos[0] === -900 && l2.prev && l2.throw[0] === want2[0] && l2.throw[1] === want2[1] && !l2.resync, "a replaced wallbang keeps the old one and moves its marker: " + JSON.stringify(l2.throw));

  ok(errs.length === 0, "no script errors" + (errs.length ? ": " + errs.join("; ") : ""));
  console.log(fails ? `\n${fails} FAILED` : "\nall passed");
  process.exit(fails ? 1 : 0);
})();
