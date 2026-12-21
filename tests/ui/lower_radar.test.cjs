// Maps with a lower radar (Nuke, Vertigo, Train) get an Upper / Lower switch over the map: it swaps the radar image,
// lineups on the other level fade, captured lineups go by their landing height, hand-placed ones by the level shown.
// usage: node lower_radar.test.cjs <daemon url>   (any running daemon without a token; needs jsdom; the map catalog is faked)
const [BASE] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0; const ok = (c, m) => { console.log((c ? "ok   " : "FAIL ") + m); if (!c) fails++; };
class ES { constructor() {} addEventListener() {} close() {} }
const api = async (method, path, body) => { const r = await fetch(BASE + path, { method, headers: { "content-type": "application/json" }, body: body && JSON.stringify(body) }); return r.status === 204 ? null : r.json(); };
const R = "https://example.invalid/radars/";
const CATALOG = { count: 2, maps: {
  de_nuke: { display_name: "Nuke", radar_paths: [R + "de_nuke_lower_radar_psd.png", R + "de_nuke_radar_psd.png"],
    radar_info: { pos_x: -3453, pos_y: 2887, scale: 7, verticalsections: { default: { AltitudeMax: 10000, AltitudeMin: -495 }, lower: { AltitudeMax: -495, AltitudeMin: -10000 } } } },
  de_dust2: { display_name: "Dust II", radar_paths: [R + "de_dust2_radar_psd.png"], radar_info: { pos_x: -2476, pos_y: 3239, scale: 4.4 } },
} };
(async () => {
  const errs = [];
  // a lineup captured in the game, landing at z -600 (Nuke's lower level), and one landing up top
  await api("PUT", "/api/db", { maps: { de_nuke: { plays: [], lineups: [
    { id: "low1", name: "Secret smoke", type: "smoke", throw: [0.4, 0.4], land: [0.5, 0.5], game: { pos: [0, 0, -400], land: [100, 100, -600] } },
    { id: "up1", name: "Outside smoke", type: "smoke", throw: [0.2, 0.2], land: [0.3, 0.3], game: { pos: [0, 0, -300], land: [100, 100, -380] } },
  ] } } });
  const dom = await require(process.env.JSDOM_PATH || "jsdom").JSDOM.fromURL(BASE, {
    runScripts: "dangerously", pretendToBeVisual: true,
    beforeParse(w) {
      w.fetch = (u, o) => String(u).includes("available.json") ? Promise.resolve(new Response(JSON.stringify(CATALOG), { headers: { "content-type": "application/json" } })) : fetch(new URL(u, BASE).href, o);
      w.EventSource = ES; w.ResizeObserver = class { observe() {} }; w.matchMedia = () => ({ matches: false });
      w.addEventListener("error", (e) => errs.push(e.message));
    },
  });
  const w = dom.window, $ = (id) => w.document.getElementById(id);
  const until = async (f, ms, what) => { const t = Date.now() + ms; while (Date.now() < t) { if (f()) return true; await sleep(100); } ok(false, "timed out: " + what); return false; };
  await until(() => $("mapsel").options.length === 2 && w.eval("!!srv"), 6000, "catalog and manager");
  const pickMap = (k) => { $("mapsel").value = k; $("mapsel").dispatchEvent(new w.Event("change", { bubbles: true })); };
  const bg = () => $("map").querySelector("image") && $("map").querySelector("image").getAttribute("href");
  const op = (name) => { const g = [...$("map").querySelectorAll("g[opacity]")].find(x => x.innerHTML.includes("i-smoke") && x.querySelector("circle") && Math.abs(+x.querySelector("circle").getAttribute("cx") - (name === "low1" ? 500 : 300)) < 1); return g ? +g.getAttribute("opacity") : null; };

  pickMap("de_dust2");
  ok($("levels").hidden, "Dust II has no lower radar: no switch");
  pickMap("de_nuke");
  ok(!$("levels").hidden && $("lvup").getAttribute("aria-pressed") === "true", "Nuke shows Upper / Lower, Upper on");
  ok(bg() === R + "de_nuke_radar_psd.png", "upper radar shown: " + bg());
  ok(op("up1") === 1 && op("low1") === 0.25, `on Upper the lineup landing below fades (${op("low1")}), the other does not (${op("up1")})`);
  $("lvlo").click();
  ok(bg() === R + "de_nuke_lower_radar_psd.png" && $("lvlo").getAttribute("aria-pressed") === "true", "Lower swaps in the lower radar");
  ok(op("low1") === 1 && op("up1") === 0.25, "on Lower it is the other way round");

  // a lineup placed by hand while Lower is shown belongs to the lower level
  w.eval("toPt = e => [e.mx, e.my]; svg.setPointerCapture = () => {}");
  const tool = (name) => [...$("tools").querySelectorAll("button")].find(b => b.textContent.trim() === name);
  tool("Smoke") && tool("Smoke").click();
  w.eval("ui.tool = 'smoke'");
  const click = (x, y) => { for (const t of ["pointerdown", "pointerup", "click"]) { const e = new w.MouseEvent(t, { button: 0, bubbles: true, clientX: x, clientY: y }); e.mx = x; e.my = y; e.pointerId = 1; $("map").dispatchEvent(e); } };
  click(700, 700); click(720, 760);
  const made = w.eval("JSON.stringify(M().lineups.find(l => !['low1', 'up1'].includes(l.id)) || null)");
  ok(made !== "null" && JSON.parse(made).level === "lower", "a lineup placed on Lower is saved with level lower: " + made);
  $("lvup").click();
  ok(bg() === R + "de_nuke_radar_psd.png", "back to Upper");
  pickMap("de_dust2"); pickMap("de_nuke");
  ok($("lvup").getAttribute("aria-pressed") === "true", "changing map starts on Upper");

  ok(errs.length === 0, "no script errors" + (errs.length ? ": " + errs.join("; ") : ""));
  console.log(fails ? `\n${fails} FAILED` : "\nall passed");
  process.exit(fails ? 1 : 0);
})();
