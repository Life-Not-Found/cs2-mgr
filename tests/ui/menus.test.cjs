// Dropdowns: the manager draws the list itself (mouse and keys), the <select> keeps its value and change event. The
// Playbook's map list has only the maps CS2 has, plus maps with something of yours on them.
// usage: node menus.test.cjs <daemon url>   (any running daemon without a token; needs jsdom; the map catalog is faked)
const [BASE] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0; const ok = (c, m) => { console.log((c ? "ok   " : "FAIL ") + m); if (!c) fails++; };
class ES { constructor() {} addEventListener() {} close() {} }
const api = async (method, path, body) => { const r = await fetch(BASE + path, { method, headers: { "content-type": "application/json" }, body: body && JSON.stringify(body) }); return r.status === 204 ? null : r.json(); };
const map = (name, k) => [k, { display_name: name, radar_paths: [`https://example.invalid/${k}_radar_psd.png`], radar_info: { pos_x: -2476, pos_y: 3239, scale: 4.4 } }];
const CATALOG = { maps: Object.fromEntries([map("Dust", "de_dust"), map("Dust II", "de_dust2"), map("Nuke", "de_nuke"), map("Ancient", "de_ancient"), map("Ancient", "de_ancient_night"), map("Grail", "de_grail"), map("Golden", "de_golden"), map("Office", "cs_office")]) };
(async () => {
  const errs = [];
  await api("PUT", "/api/db", { maps: { de_golden: { plays: [], lineups: [{ id: "g1", name: "Smoke", type: "smoke", throw: [0.4, 0.4], land: [0.5, 0.5] }] }, de_dust: { plays: [], lineups: [] } } });
  const dom = await require(process.env.JSDOM_PATH || "jsdom").JSDOM.fromURL(BASE, {
    runScripts: "dangerously", pretendToBeVisual: true,
    beforeParse(w) {
      w.fetch = (u, o) => String(u).includes("available.json") ? Promise.resolve(new Response(JSON.stringify(CATALOG), { headers: { "content-type": "application/json" } })) : fetch(new URL(u, BASE).href, o);
      w.EventSource = ES; w.ResizeObserver = class { observe() {} }; w.matchMedia = () => ({ matches: false });
      w.addEventListener("error", (e) => errs.push(e.message));
    },
  });
  const w = dom.window, $ = (id) => w.document.getElementById(id), sel = $("mapsel"), box = $("menu");
  const until = async (f, ms, what) => { const t = Date.now() + ms; while (Date.now() < t) { if (f()) return true; await sleep(50); } ok(false, "timed out: " + what); return false; };
  const maps = () => [...sel.options].map(o => o.value).join();
  const down = (e) => { const p = new w.MouseEvent("pointerdown", { bubbles: true, cancelable: true }); e.dispatchEvent(p); const m = new w.MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 0 }); e.dispatchEvent(m); return m.defaultPrevented; };
  const key = (k, e = w.document.activeElement) => e.dispatchEvent(new w.KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
  const row = (text) => [...box.querySelectorAll("[role=option]")].find(d => d.textContent === text), on = () => (box.querySelector(".on") || {}).textContent;

  await until(() => w.eval("!!srv && !!modesInfo.stockMaps") && sel.options.length > 2, 6000, "catalog and manager");
  ok(maps() === "de_ancient,de_ancient_night,de_dust2,de_golden,cs_office,de_nuke".split(",").sort((a, b) => maps().indexOf(a) - maps().indexOf(b)).join() && !/de_dust,|de_grail/.test(maps()), "only CS2's maps and the one with a lineup on it: " + maps());
  ok([...sel.options].some(o => o.textContent === "Ancient (Night)"), "Ancient at night is named, not shown as a file name");
  w.eval("showMapName('de_grail')"); ok(sel.value === "de_grail", "a capture's map that is not in the list still shows its name");
  w.eval("showMapName(ui.map)"); ok(sel.value === "de_dust2" && !maps().includes("de_grail"), "and leaves the list again");

  let changes = 0; sel.addEventListener("change", () => changes++);
  ok(down(sel) && !box.hidden && box.querySelectorAll("[role=option]").length === 6, "a click opens our list, not the browser's");
  ok(row("Dust II").getAttribute("aria-selected") === "true" && on() === "Dust II", "the current map is marked");
  down(sel); ok(box.hidden, "a second click closes it");
  down(sel); row("Nuke").click();
  ok(box.hidden && sel.value === "de_nuke" && changes === 1 && w.eval("ui.map") === "de_nuke", "a click on a map opens it");
  down(sel); down(w.document.body); ok(box.hidden && changes === 1, "a click elsewhere closes it and changes nothing");

  key("Enter", sel); ok(!box.hidden && on() === "Nuke", "Enter opens it on the current one");
  key("ArrowUp"); const up = on(); key("Home"); ok(up !== "Nuke" && on() === "Ancient", "arrows and Home move");
  key("d"); key("u"); ok(on() === "Dust II", "typing goes to the name"); key("Escape"); ok(box.hidden && sel.value === "de_nuke", "Escape keeps the old one");
  key("ArrowDown", sel); key("d"); key("Enter"); ok(sel.value === "de_dust2" && changes === 2, "Enter takes it");

  const how = $("how"); how.value = "";
  let typed = 0; how.addEventListener("input", () => typed++);
  ok(!down(how) && !box.hidden && row("Jump throw, left click"), "the throw field shows its suggestions in the same list");
  row("Jump throw, left click").click(); ok(how.value === "Jump throw, left click" && typed === 1 && box.hidden, "and takes one");

  const g = w.document.createElement("select"); g.innerHTML = '<optgroup label="Mine"><option value="a">A</option></optgroup><optgroup label="More"><option value="b" disabled>B</option><option value="c">C</option></optgroup>'; w.document.body.append(g);
  down(g); ok(box.querySelectorAll(".ph").length === 2, "groups keep their headings"); row("B").click(); ok(g.value === "a" && !box.hidden, "a disabled one cannot be taken");
  key("ArrowDown"); ok(on() === "C", "and the keys skip it"); key("Tab"); ok(box.hidden, "Tab closes it");

  // the list, the message bubble and the small choice menu show on every tab
  const seen = (e) => { for (; e; e = e.parentElement) if (e.hidden || w.getComputedStyle(e).display === "none") return false; return true; };
  for (const [t, id] of [["playbook", "mapsel"], ["server", "spick"], ["modes", "ptype"], ["tools", "xh-style"]]) {
    w.eval(`tab("${t}")`); await sleep(300);
    const s = $(id); down(s); ok(!box.hidden && seen(box), `${t}: its dropdown shows its list`); key("Escape");
    w.eval("say('hello'); choose(document.body, 'Pick', [{ label: 'One', act() {} }])"); ok(seen($("toast")) && seen($("choose")), `${t}: messages and choices show`); w.eval("closeChoose()");
  }
  w.eval("tab('server')"); await sleep(300);
  const sp = $("spick"), other = [...sp.options].find(o => o.value !== sp.value); down(sp); row(other.textContent).click(); await sleep(1500);
  ok(sp.value === other.value, "the picked gamemode stays picked while the page refreshes: " + sp.value);

  // Switch to it: the picked gamemode stays shown while the manager works on it, and nothing pops up over it
  const seenPicks = new Set(), real = w.fetch, was = w.eval("ss"), run = sp.value;
  w.eval(`presetsSt.running = "versus"; ss = { ...ss, installed: true, running: true, listening: true, pid: 7, session: { ...(ss.session || {}), presetId: "versus", map: "de_dust2" } }; clearInterval(sTimer); clearInterval(pillTimer)`);
  const next = JSON.stringify({ ...was, installed: true, running: true, listening: true, pid: 7, launch: "switch", session: { presetId: run, map: "de_dust2" }, config: { ...was.config, activePreset: run } });
  let answer; w.fetch = (u, o) => String(u).includes("/launch") ? new Promise(r => { answer = () => r(new Response(next, { headers: { "content-type": "application/json" } })); }) : String(u).endsWith("/api/server") ? Promise.resolve(new Response(next, { headers: { "content-type": "application/json" } })) : real(u, o);
  w.eval("say('before'); $('toast').hidden = true; renderSpick()");
  ok($("sstart").textContent === "Switch to it", "another gamemode offers the switch"); $("sstart").click();
  for (let i = 0; i < 5; i++) { await sleep(60); w.eval("renderSpick(); showJob()"); seenPicks.add(sp.value); }
  ok([...seenPicks].join() === run && /Switching/.test($("sstart").textContent), `while it switches the picker stays on ${run}: ${[...seenPicks]}, button: ${$("sstart").textContent}`);
  answer(); await sleep(400); w.eval("renderSpick()");
  ok(sp.value === run && $("toast").hidden, "and after it, without a popup: " + $("toast").textContent);

  ok(errs.length === 0, "no script errors" + (errs.length ? ": " + errs.join("; ") : ""));
  console.log(fails ? `\n${fails} FAILED` : "\nall passed");
  process.exit(fails ? 1 : 0);
})();
