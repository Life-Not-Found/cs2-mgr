// Captures waiting to be imported show on the map while the pointer is over them (another map's captures show that map meanwhile).
// usage: node capture_preview.test.cjs <daemon url>   (any running daemon without a token; needs jsdom)
const [BASE] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0; const ok = (c, m) => { console.log((c ? "ok   " : "FAIL ") + m); if (!c) fails++; };
class ES { constructor() {} addEventListener() {} close() {} }
const api = async (method, path, body) => { const r = await fetch(BASE + path, { method, headers: { "content-type": "application/json" }, body: body && JSON.stringify(body) }); const t = await r.text(); return t ? JSON.parse(t) : null; };
(async () => {
  const errs = [];
  for (const c of await api("GET", "/api/inbox")) await api("DELETE", "/api/inbox/" + c.id);
  await api("PUT", "/api/db", { maps: { de_dust2: { radar: { pos_x: -2476, pos_y: 3239, scale: 4.4 }, lineups: [] } } });
  const path = [[-500, 1000, 100, 0], [-300, 1200, 150, 0.5], [-100, 1400, 0, 1]];
  await api("POST", "/api/throw", { type: "smoke", map: "de_dust2", name: "Xbox smoke", game: { pos: [-500, 1000, 64], land: [-100, 1400, 0], path, bounces: [1], run: [[-700, 800, 0, 0], [-500, 1000, 0, 1]] } });
  await api("POST", "/api/throw", { type: "flash", map: "de_mirage", name: "Mirage flash", game: { pos: [0, 0, 0], land: [10, 10, 0] } });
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
  await until(() => card("Xbox smoke") && card("Mirage flash"), 6000, "captures listed");
  await until(() => w.eval('Object.keys(catalog).length > 0'), 8000, "the online map list (it would reset the map halfway)");
  w.eval('if (ui.map !== "de_dust2") useMap("de_dust2")');
  const svg = () => $("map").innerHTML;
  ok(!svg().includes("Xbox smoke"), "not on the map before hovering");
  card("Xbox smoke").dispatchEvent(new w.Event("mouseenter"));
  ok(svg().includes("Xbox smoke") && svg().includes("<polyline"), "hovering draws it with its flight path and name");
  ok(svg().includes("runup"), "a running throw shows its run-up");
  card("Xbox smoke").dispatchEvent(new w.Event("mouseleave"));
  ok(!svg().includes("Xbox smoke"), "gone when the pointer leaves");
  // Another map: shown while the pointer is on the card, back afterwards, kept by Import.
  w.eval('catalog = { de_dust2: catalog.de_dust2 || {}, de_mirage: { radar_paths: ["http://x/mirage.png"], radar_info: { pos_x: -3230, pos_y: 1713, scale: 5 } } }; $("mapsel").replaceChildren(...["de_dust2", "de_mirage"].map(k => new Option(k, k))); $("mapsel").value = "de_dust2"; ui.vb = { x: 100, y: 100, s: 500 }; draw()');
  const before = svg(), hover = (n, e) => card(n).dispatchEvent(new w.Event(e)), box = () => $("map").getAttribute("viewBox");
  hover("Mirage flash", "mouseenter");
  ok(svg().includes("mirage.png") && svg().includes("Mirage flash") && $("mapsel").value === "de_mirage" && box() === "0 0 1000 1000", "hovering a capture from another map shows that map with it");
  ok(w.eval("ui.map") === "de_dust2", "without really switching");
  hover("Mirage flash", "mouseleave"); ok(svg().includes("mirage.png"), "a moment's grace when leaving");
  hover("Mirage flash", "mouseenter"); await sleep(300); ok(svg().includes("mirage.png"), "coming back in time (or onto the next one) never shows the open map");
  hover("Mirage flash", "mouseleave"); await sleep(300);
  ok(svg() === before && $("mapsel").value === "de_dust2" && box() === "100 100 500 500", "leaving goes back to the map as it was, zoom included");
  const click = (n, t) => [...card(n).querySelectorAll("button")].find(b => b.textContent === t).click();
  await api("POST", "/api/throw", { type: "route", map: "de_mirage", name: "Mirage route", game: { path: [[0, 0, 0, 0], [500, 0, 0, 2]] } });
  await api("POST", "/api/throw", { type: "he", map: "de_mirage", name: "Mirage he", game: { pos: [0, 0, 0], land: [10, 10, 0] } });
  w.eval('api("/api/inbox").then(r => r.json()).then(j => { inbox = j; renderInbox(); })'); await until(() => card("Mirage he"), 3000, "more captures");
  hover("Mirage he", "mouseenter"); click("Mirage he", "Discard");
  ok(svg() === before && $("mapsel").value === "de_dust2", "discarding it goes back too");
  hover("Mirage route", "mouseenter"); click("Mirage route", "Import"); hover("Mirage route", "mouseleave");
  ok(w.eval("ui.map") === "de_mirage" && $("mapsel").value === "de_mirage", "importing a route stays on its map");
  w.eval('useMap("de_dust2"); showMapName("de_dust2")');
  hover("Mirage flash", "mouseenter"); click("Mirage flash", "Import");
  ok(w.eval("ui.map") === "de_mirage" && $("mapsel").value === "de_mirage" && w.eval("M().lineups.length") === 1 && !w.eval("ui.preview"), "importing a lineup stays on its map");
  ok(box() !== "0 0 1000 1000" && w.eval("ui.vb.s") < 1000, "and the view moves to the imported lineup: " + box());
  // Previewing another capture: the selected lineup steps back (no throw line, no selected ring), only the preview is in full.
  await api("POST", "/api/throw", { type: "smoke", map: "de_mirage", name: "Mirage smoke", game: { pos: [200, 200, 0], land: [300, 300, 0] } });
  w.eval('api("/api/inbox").then(r => r.json()).then(j => { inbox = j; renderInbox(); })'); await until(() => card("Mirage smoke"), 3000, "another capture");
  const selLine = () => /<line[^>]*stroke="#f5e663"/.test(svg());
  ok(w.eval("!!ui.lineup") && selLine(), "the imported flash is selected, its throw line drawn");
  hover("Mirage smoke", "mouseenter");
  ok(!selLine() && svg().includes("Mirage smoke"), "previewing another capture hides the selected one's details");
  hover("Mirage smoke", "mouseleave");
  ok(selLine(), "and they come back after");
  // A click on a card (not its buttons) zooms to it; one from another map opens that map first.
  w.eval('ui.vb = { x: 0, y: 0, s: 1000 }; draw()');
  hover("Mirage smoke", "mouseenter"); card("Mirage smoke").querySelector("div").click();
  ok(w.eval("ui.vb.s") < 1000 && w.eval("ui.map") === "de_mirage", "clicking a capture card zooms to it: " + box());
  await api("POST", "/api/throw", { type: "smoke", map: "de_dust2", name: "Dust smoke", game: { pos: [-500, 1000, 64], land: [-100, 1400, 0] } });
  w.eval('api("/api/inbox").then(r => r.json()).then(j => { inbox = j; renderInbox(); })'); await until(() => card("Dust smoke"), 3000, "a capture on another map");
  hover("Dust smoke", "mouseenter"); card("Dust smoke").querySelector("div").click(); hover("Dust smoke", "mouseleave"); await sleep(300);
  ok(w.eval("ui.map") === "de_dust2" && $("mapsel").value === "de_dust2" && w.eval("ui.vb.s") < 1000, "one from another map opens that map and zooms to it: " + box());
  const vb = box(); [...card("Dust smoke").querySelectorAll("button")].find(b => b.textContent === "Discard").click();
  ok(box() === vb, "its buttons do not zoom");
  // The list has a heading per grenade, in a fixed order.
  w.eval('M().lineups = ["he", "molly", "smoke", "flash", "smoke"].map((type, i) => ({ id: "g" + i, name: "n" + i, type, throw: [.1, .1], land: [.2, .2] })); ui_()');
  ok([...$("nades").children].map(e => e.textContent.trim()).join("|") === "Smokes (2)|n2|n4|Flashes (1)|n3|Mollies (1)|n1|HE (1)|n0", "lineups grouped: smokes, flashes, mollies, HE: " + [...$("nades").children].map(e => e.textContent.trim()).join("|"));
  ok(errs.length === 0, "no page errors " + errs.join("; "));
  for (const c of await api("GET", "/api/inbox")) await api("DELETE", "/api/inbox/" + c.id);
  console.log(fails ? `\n${fails} failed` : "\nall passed");
  process.exit(fails ? 1 : 0);
})();
