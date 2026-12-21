// The Route tool draws by default (drag on the map, thinned to the points that shape it) and its little menu switches to
// clicking points; the choice is remembered. Right-drag still pans while drawing.
// usage: node route_draw.test.cjs <daemon url>   (any running daemon without a token; needs jsdom)
const [BASE] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0; const ok = (c, m) => { console.log((c ? "ok   " : "FAIL ") + m); if (!c) fails++; };
class ES { constructor() {} addEventListener() {} close() {} }
const api = async (method, path, body) => { const r = await fetch(BASE + path, { method, headers: { "content-type": "application/json" }, body: body && JSON.stringify(body) }); return r.status === 204 ? null : r.json(); };
(async () => {
  const errs = [];
  let sendMaps; const mapsLate = new Promise(r => { sendMaps = () => r(new Response(JSON.stringify({ maps: { de_dust2: { display_name: "Dust II", radar_paths: ["de_dust2.png"] } } }))); });   // the map list arrives when the test says so
  await api("PUT", "/api/db", { maps: { de_dust2: { lineups: [], plays: [] } } });
  const dom = await require(process.env.JSDOM_PATH || "jsdom").JSDOM.fromURL(BASE, {
    runScripts: "dangerously", pretendToBeVisual: true,
    beforeParse(w) {
      w.fetch = (u, o) => String(u).endsWith("available.json") ? mapsLate : fetch(new URL(u, BASE).href, o); w.EventSource = ES; w.ResizeObserver = class { observe() {} }; w.matchMedia = () => ({ matches: false });
      w.addEventListener("error", (e) => errs.push(e.message));
    },
  });
  const w = dom.window, $ = (id) => w.document.getElementById(id);
  const until = async (f, ms, what) => { const t = Date.now() + ms; while (Date.now() < t) { if (f()) return true; await sleep(100); } ok(false, "timed out: " + what); return false; };
  await until(() => $("tools").querySelectorAll("button").length && !$("pill").hidden, 6000, "tools, and the saved data loaded");
  // jsdom has no layout: map coordinates come straight from the test's events.
  w.eval("toPt = e => [e.mx, e.my]; svg.setPointerCapture = () => {}");
  const ev = (type, x, y, button = 0) => { const e = new w.MouseEvent(type, { button, bubbles: true, clientX: x, clientY: y }); e.mx = x; e.my = y; e.pointerId = 1; $("map").dispatchEvent(e); };
  const paths = () => JSON.parse(w.eval("JSON.stringify(stp() ? stp().paths : [])"));
  const tool = (name) => [...$("tools").querySelectorAll("button")].find(b => b.textContent.trim() === name).click();
  const opt = (name) => [...$("routeopts").querySelectorAll("button")].find(b => b.textContent === name);

  ok($("routeopts").hidden, "the route menu is hidden for other tools");
  $("newPlay").click();   // New play picks Route
  tool("Look");
  ok($("map").classList.contains("look") && !$("map").style.cursor, "Look has the hand cursor");
  tool("Smoke");
  ok(!$("map").classList.contains("look"), "other tools drop the hand");
  tool("Route");

  ok(!$("routeopts").hidden && opt("Draw").getAttribute("aria-pressed") === "true", "Route shows its menu, Draw on by default");
  ok($("hint").textContent.includes("Drag on the map"), "the hint explains drawing");

  // A shaky L: right along y=100, then down x=400; dozens of samples, tiny jitter.
  ev("pointerdown", 100, 100);
  for (let x = 104; x <= 400; x += 6) ev("pointermove", x, 100 + (x % 12 ? 0.4 : -0.4));
  ok(w.eval("stp().paths[0].pts.filter(q => q[2] !== undefined).length") === 1, "no key point per sample while still drawing");
  const marks = () => $("map").innerHTML.split("rotate(45").length - 1;
  ok(marks() === 1, "while drawing only the start has a diamond, none follows the mouse");
  for (let y = 106; y <= 400; y += 6) ev("pointermove", 400 + (y % 12 ? 0.4 : -0.4), y);
  ev("pointerup", 400, 400);
  let p = paths()[0];
  ok(p && p.p === 0, "drawn on player 1");
  ok(p && p.pts.length >= 3 && p.pts.length <= 6, `thinned to the corners: ${p && p.pts.length} points`);
  const near = (q, x, y) => Math.abs(q[0] - x) < 0.003 && Math.abs(q[1] - y) < 0.003;
  ok(p && near(p.pts[0], 0.1, 0.1) && near(p.pts[p.pts.length - 1], 0.4, 0.4), "starts and ends where the stroke did");
  ok(p && p.pts.some(q => near(q, 0.4, 0.1)), "keeps the corner");
  ok(p && p.pts[0][2] === 0 && p.pts[p.pts.length - 1][2] > 0 && p.pts.slice(1, -1).every(q => q[2] === undefined), "only the stroke's ends are key points (timed)");
  ok(marks() === 2, "once drawn the end has one too");
  ok(w.eval("ui.tool") === "look", "a drawn stroke goes back to Look");
  tool("Route");
  // a second stroke continues the route: its end becomes a key, its start (the join) does not add one
  { const n0 = p.pts.length; ev("pointerdown", 400, 400); for (let x = 406; x <= 600; x += 6) ev("pointermove", x, 400); ev("pointerup", 600, 400);
    const q = paths()[0], keys = q.pts.filter(z => z[2] !== undefined).length;
    ok(keys === 3 && q.pts[n0][2] === undefined, `a continued stroke adds one key, at its end (${keys} keys)`);
    $("undo").click(); }
  const tt = () => JSON.parse(w.eval("JSON.stringify(times(stp().paths[0]))"));
  ok(tt().every((t, i, a) => i === 0 || t > a[i - 1]), "the points between get times along the way");

  // Timeline: one thick bar for the player, diamonds only on key points; a key point moves the timing of the points around it.
  const lane = () => [...$("tlbody").querySelectorAll(".lane")].find(l => l.textContent.includes("P1"));
  ok(lane().querySelectorAll(".rbar").length === 1 && lane().querySelectorAll(".key").length === 2, "the timeline shows a bar and two key points");
  w.HTMLElement.prototype.getBoundingClientRect = () => ({ left: 0, top: 0, width: 1000, height: 20, right: 1000, bottom: 20 });
  const tMax = w.eval("tlMax"), mid = tt()[1];
  lane().querySelector(".ax").dispatchEvent(new w.MouseEvent("dblclick", { bubbles: true, clientX: mid / tMax * 1000 }));
  p = paths()[0];
  ok(p.pts[1][2] !== undefined && lane().querySelectorAll(".key").length === 3, "double-clicking the bar makes the nearest point a key point");
  const end = p.pts[p.pts.length - 1][2];
  w.eval("stp().paths[0].pts[1][2] = " + (end - 0.2)); const late = tt()[1];
  w.eval("stp().paths[0].pts[1][2] = 0.5"); const early = tt()[1];
  ok(early === 0.5 && late > early, "the key point's time is where the player is at that spot");
  lane().querySelectorAll(".key")[1].dispatchEvent(new w.MouseEvent("dblclick", { bubbles: true }));
  ok(paths()[0].pts[1][2] === undefined && lane().querySelectorAll(".key").length === 2, "double-clicking a key point removes it");
  ok($("map").querySelector(".player") && !$("map").querySelector("polygon"), "no arrows, on the route or the player");

  // A second stroke carries on from the end of the route.
  const n = p.pts.length;
  tool("Route"); ev("pointerdown", 400, 450); ev("pointermove", 400, 480); ev("pointermove", 400, 520); ev("pointerup", 400, 520);
  p = paths()[0];
  ok(p.pts.length > n && near(p.pts[p.pts.length - 1], 0.4, 0.52), "a new stroke adds to the same route");

  // Right-drag pans and draws nothing.
  const before = JSON.stringify(paths()), vb = w.eval("ui.vb.x");
  ev("pointerdown", 500, 500, 2); ev("pointermove", 540, 500, 2); ev("pointerup", 540, 500, 2);
  ok(JSON.stringify(paths()) === before, "right-drag does not draw");

  // Undo takes back the whole last stroke.
  $("undo").click();
  ok(paths()[0].pts.length === n, "undo removes the last stroke in one go");

  // Points mode: clicks add single points; the choice is remembered.
  tool("Route"); opt("Points").click();
  ok(opt("Points").getAttribute("aria-pressed") === "true" && w.localStorage.getItem("cs2m-routemode") === "points", "Points picked and remembered");
  ok($("hint").textContent.includes("Click the map"), "the hint explains clicking");
  ev("pointerdown", 600, 600); ev("pointerup", 600, 600);
  p = paths()[0];
  ok(p.pts.length === n + 1 && near(p.pts[p.pts.length - 1], 0.6, 0.6), "a click adds one point");
  tool("Look");
  ok($("routeopts").hidden, "the menu goes away with another tool");
  opt("Draw").click();
  ok(w.localStorage.getItem("cs2m-routemode") === "draw", "back to Draw");

  // Editing a placed route: a square corner of 21 points, drawn at walking speed.
  const speed = w.eval("SPEED"), len = q => q.reduce((d, p, i) => i ? d + Math.hypot(p[0] - q[i - 1][0], p[1] - q[i - 1][1]) : 0, 0), path = () => paths()[0].pts;
  const put = () => { w.eval("ui.tool = 'look'; stp().paths = [{ p: 0, pts: Array.from({ length: 21 }, (_, i) => i <= 10 ? [.2 + i * .02, .2] : [.4, .2 + (i - 10) * .02]) }]; const e_ = stp().paths[0]; e_.pts[0][2] = 0; e_.pts[20][2] = Math.round(.4 / SPEED * 10) / 10; ui_()"); };
  const drag = (x, y, X, Y) => { ev("pointerdown", x, y); for (let i = 1; i <= 8; i++) ev("pointermove", x + (X - x) * i / 8, y + (Y - y) * i / 8); ev("pointerup", X, Y); };
  const click = (x, y) => { ev("pointerdown", x, y); ev("pointerup", x, y); }, handles = () => $("map").querySelectorAll(".routept").length;
  const key = (k, o = {}, el = w.document.body) => el.dispatchEvent(new w.KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...o }));
  put(); ok(handles() === 0, "no handles before editing");
  click(300, 200); ok(w.eval("ui.routeEdit") && opt("Edit").getAttribute("aria-pressed") === "true" && handles() === 3, "a click on a route with Look edits it: handles at its bends only (" + handles() + " for 21 points)");
  ok(path().length === 21, "that changes nothing yet");
  drag(400, 200, 500, 150); p = path();
  ok(p.length === 21 && near(p[10], .5, .15) && near(p[0], .2, .2) && near(p[20], .4, .4) && near(p[5], .35, .175) && near(p[15], .45, .275), "dragging a bend takes the points around it along, the ends stay");
  ok(Math.abs(p[20][2] - len(p) / speed) < .11, "a longer way takes longer at the same speed");
  $("undo").click(); ok(near(path()[10], .4, .2) && w.eval("ui.routeEdit"), "Undo puts it back, still editing");
  key("z", { ctrlKey: true, shiftKey: true }); ok(near(path()[10], .5, .15), "Ctrl+Shift+Z does it again");
  key("z", { ctrlKey: true }); ok(near(path()[10], .4, .2), "Ctrl+Z takes it back");
  key("y", { ctrlKey: true }); ok(near(path()[10], .5, .15), "Ctrl+Y does it again too"); key("z", { ctrlKey: true });
  $("pname").focus(); key("Z", { ctrlKey: true, shiftKey: true }, $("pname")); ok(near(path()[10], .4, .2), "in a text field the keys are the field's own");
  drag(310, 200, 310, 260); p = path(); ok(p.length === 22 && p.some(q => near(q, .31, .26)) && near(p[11], .4, .2) && handles() === 4, "dragging the line adds a bend there");
  key("z", { ctrlKey: true, shiftKey: true }); ok(path().length === 22, "a new change clears what could be done again");
  w.eval("editRoute.at = 0"); ev("dblclick", 310, 260); ok(handles() === 3 && path().length < 22 && near(path()[0], .2, .2), "a double-click on a bend removes it");
  ev("pointerdown", 400, 200, 2); ev("pointerup", 400, 200, 2); p = path(); ok(p.length === 2 && near(p[1], .4, .4), "so does a right-click: only the ends are left");
  ev("dblclick", 300, 300); p = path(); ok(p.length === 3 && near(p[1], .3, .3) && handles() === 3, "a double-click on the line adds a handle there, on a straight piece too");
  drag(300, 300, 300, 200); $("undo").click(); ok(near(path()[1], .3, .3) && handles() === 3, "it can be dragged, and Undo keeps the handle");
  ev("dblclick", 300, 300); ok(path().length === 2 && handles() === 2, "another double-click takes it away");
  key("Escape"); ok(w.eval("ui.tool") === "look" && handles() === 0, "Esc ends it");
  put(); w.eval("stp().paths[0].pts[20][2] = 9"); click(300, 200); drag(400, 200, 500, 150); ok(path()[20][2] === 9, "a time of its own stays"); click(700, 700); ok(w.eval("ui.tool") === "look" && !w.eval("ui.routeEdit"), "a click beside the route ends it");
  // Draw, started on the route
  put(); tool("Route"); ok(!w.eval("ui.routeEdit"), "Route draws again");
  ev("pointerdown", 260, 200); ev("pointermove", 260, 300); ev("pointermove", 400, 300); ev("pointerup", 400, 300); p = path();
  ok(near(p[0], .2, .2) && near(p[p.length - 1], .4, .4) && p.some(q => near(q, .26, .3)) && !p.some(q => near(q, .4, .2)), "drawn from the route back onto it: only that part is replaced");
  $("undo").click(); ok(path().length === 21, "undone in one go");
  tool("Route"); ev("pointerdown", 400, 300); ev("pointermove", 260, 300); ev("pointermove", 260, 200); ev("pointerup", 260, 200); p = path();
  ok(near(p[0], .2, .2) && near(p[p.length - 1], .4, .4) && p.findIndex(q => near(q, .26, .3)) > 0 && !p.some(q => near(q, .4, .2)), "the same drawn the other way round");
  put(); tool("Route"); ev("pointerdown", 300, 200); ev("pointermove", 300, 400); ev("pointermove", 300, 600); ev("pointerup", 300, 600); p = path();
  ok(near(p[0], .2, .2) && near(p[p.length - 1], .3, .6) && !p.some(q => near(q, .4, .2)) && p[p.length - 1][2] > 0, "drawn away from the route: the rest is replaced");
  // The point at the end: a stroke from there carries the same route on
  const ends = () => $("map").querySelectorAll(".routeend").length;
  put(); ok(ends() === 0, "Look: no point to carry on from"); tool("Route"); ok(ends() === 1, "Route picked: a point at the route's end");
  const was = JSON.stringify(path()), undos = w.eval("hist.length");
  click(403, 402); ok(JSON.stringify(path()) === was && w.eval("ui.tool") === "move" && w.eval("hist.length") === undos, "a click on it changes nothing");
  ev("pointerdown", 406, 403); ev("pointermove", 450, 400); ok(ends() === 0, "hidden while drawing"); ev("pointermove", 500, 460); ev("pointerup", 500, 460); p = path();
  ok(paths().length === 1 && JSON.stringify(p.slice(0, 21)) === was && p.length === 23 && near(p[21], .45, .4) && near(p[22], .5, .46), "a stroke from it adds to the same route, with no doubled point: " + p.length);
  $("undo").click(); ok(JSON.stringify(path()) === was, "undone in one go");
  // Key points: hover shows them on the route, dragging slides them along it
  { w.eval("stp().paths = [{ p: 0, pts: [[.2, .2, 0], [.4, .2, 2], [.4, .4], [.6, .4, 6]] }]; ui.routeEdit = false; ui.tool = 'look'; ui.t = 0; ui_()");
    const keyEl = i => lane().querySelectorAll(".key")[i], over = el => el.dispatchEvent(new w.MouseEvent("pointerover", { bubbles: true })), hot = () => $("map").querySelector(".hotkey");
    ok(!hot(), "no key point is lit"); over(keyEl(1));
    ok(hot() && hot().textContent.includes("P1 2.0 s") && hot().querySelector("circle").getAttribute("cx") === "400", "a key point under the mouse on the timeline lights up on the route");
    over(lane()); ok(!hot(), "and goes out again");
    over($("map").querySelector('rect.keypt[data-i="1"]')); ok(keyEl(1).classList.contains("hot") && !keyEl(0).classList.contains("hot"), "under the mouse on the map it lights up on the timeline");
    drag(400, 200, 410, 300); ok(JSON.stringify(path()) === "[[0.2,0.2,0],[0.4,0.2],[0.4,0.3,2],[0.4,0.4],[0.6,0.4,6]]", "dragged along the route: it keeps its time, the route its shape: " + JSON.stringify(path()));
    ok(lane().querySelectorAll(".key").length === 3 && !hot() && !w.eval("ui.routeEdit"), "still three key points");
    drag(400, 300, 500, 402); ok(JSON.stringify(path()) === "[[0.2,0.2,0],[0.4,0.2],[0.4,0.4],[0.5,0.4,2],[0.6,0.4,6]]", "round the corner, leaving nothing behind on the straight piece: " + JSON.stringify(path()));
    $("undo").click(); ok(path().length === 5 && path()[2][2] === 2, "undone in one go");
    drag(600, 400, 550, 410); p = path(); ok(near(p[p.length - 1], .55, .4) && p[p.length - 1][2] === 6, "the end slid back shortens the route, its time stays");
    drag(200, 200, 300, 200); p = path(); ok(near(p[0], .3, .2) && p[0][2] === 0 && near(p[1], .4, .2), "the start too");
    click(400, 300); ok(w.eval("ui.routeEdit"), "a click on a key point still opens editing"); key("Escape"); }
  // The map list arrives while a play is open: it stays open
  { const open = w.eval("ui.play"), step = w.eval("ui.step"), undos = w.eval("hist.length"); const listed = () => w.eval("!!catalog.de_dust2"); ok(!!open && !listed(), "a play is open before the map list is there");
    sendMaps(); await until(listed, 4000, "map list");
    ok(w.eval("ui.play") === open && w.eval("ui.step") === step && w.eval("hist.length") === undos, "the late map list leaves it open, Undo too"); }
  // Playback: no routes, only the players; one whose route starts later waits at its start
  { const keep = w.eval("JSON.stringify(cur().steps)"), n1 = () => $("map").querySelectorAll("polyline").length;
    const at = () => Object.fromEntries([...$("map").querySelectorAll(".player")].map(g => [g.querySelector("text").textContent, g.getAttribute("transform").match(/[\d.]+/g).map(Number)]));
    const is = (q, x, y) => !!q && Math.abs(q[0] - x) < 1 && Math.abs(q[1] - y) < 1;
    w.eval(`(() => { const st = cur().steps; st.length = 1; Object.assign(st[0], { lineups: [], paths: [{ p: 0, pts: [[.2, .2, 0], [.4, .2, 4]] }, { p: 1, pts: [[.5, .5, 2], [.7, .5, 4]] }] });
      st.push({ ...JSON.parse(JSON.stringify(st[0])), id: "second", paths: [{ p: 1, pts: [[.7, .5, 0], [.7, .7, 2]] }, { p: 2, pts: [[.8, .8, 1], [.9, .8, 2]] }] }); st.forEach(s => ui.vis.add(s.id)); ui.step = st[0].id; ui.t = 0; ui_(); })()`);
    ok(n1() > 0, "stopped at the start the routes show");
    w.eval("ui.t = 1; draw()"); let a = at();
    ok(n1() === 0 && !$("map").innerHTML.includes("rotate(45"), "in playback the routes and their diamonds are hidden");
    ok(is(a[1], 250, 200) && is(a[2], 500, 500), "player 1 walks, player 2 waits at the start of the later route: " + JSON.stringify(a));
    ok(is(a[3], 800, 800), "a player whose first route is in a later step stands at its start");
    w.eval("ui.t = 3; draw()"); ok(is(at()[2], 600, 500), "then player 2 walks too");
    w.eval("ui.t = seq()[1].o + 1; draw()"); a = at();
    ok(is(a[1], 400, 200) && is(a[2], 700, 600) && is(a[3], 800, 800), "next step: player 1, without a route there, stays where they ended: " + JSON.stringify(a));
    w.eval("ui.tool = 'look'; ui.t = 1; draw()"); click(300, 200); ok(!w.eval("ui.routeEdit") && w.eval("ui.t") === 1, "a click where a hidden route runs does not open it");
    w.eval("ui.t = dur() - .05; start()"); for (let i = 0; i < 40 && w.eval("ui.playing"); i++) await new Promise(r => setTimeout(r, 50));
    ok(!w.eval("ui.playing") && w.eval("ui.t") === 0 && n1() > 0 && $("play").textContent === "Play", "played to the end: the routes are back");
    w.eval("ui.t = 1; draw()"); tool("Route"); ok(w.eval("ui.t") === 0 && n1() > 0, "picking a tool while paused shows them too"); w.eval("ui.tool = 'look'");
    w.eval(`cur().steps = ${keep}; ui.step = cur().steps[0].id; ui_()`); }
  const other = JSON.stringify(paths()); w.eval("ui.player = 3; ui.tool = 'move'; ui_()"); opt("Edit").click(); ok($("hint").textContent.includes("Player 4 has no route") && JSON.stringify(paths()) === other, "nothing to edit: says so"); w.eval("ui.player = 0; ui_()");

  // key diamonds on the map at the route's start and end too
  ok($("map").innerHTML.split("rotate(45").length - 1 >= 2, "the route's start and end are marked as key points on the map");

  // side panels: fold, unfold, drag to resize, drag shut; remembered
  const lw = () => w.document.body.style.getPropertyValue("--lw"), rw = () => w.document.body.style.getPropertyValue("--rw");
  ok(lw() === "236px" && rw() === "280px", "panels start at their usual widths");
  $("lfold").click(); ok(w.document.body.classList.contains("lc") && lw() === "52px" && $("lfold").textContent === "›", "the arrow makes the plays panel compact: " + lw());
  const shown = id => w.getComputedStyle($(id)).display !== "none", body = w.document.body, railB = (r, k) => $(r).querySelector(`[data-kind="${k}"]`);
  ok(shown("lrail") && !shown("plays") && ["map", "plays", "steps", "notes", "share"].every(k => railB("lrail", k)), "compact is a rail of icons: " + [...$("lrail").querySelectorAll("button")].map(b => b.getAttribute("aria-label")).join(" | "));
  const playId = w.eval("ui.play");
  railB("lrail", "plays").click();
  ok(!$("pop").hidden && $("pop").querySelectorAll(".item").length >= 3 && railB("lrail", "plays").getAttribute("aria-expanded") === "true" && lw() === "52px", "Plays opens a popover beside the rail, the panel stays compact");
  [...$("pop").querySelectorAll(".item")].find(b => b.textContent.startsWith("Everything (no play)")).click();
  ok($("pop").hidden && w.eval("ui.play") === null && body.classList.contains("lc") && lw() === "52px", "a pick closes the popover and never expands the panel");
  railB("lrail", "plays").click(); [...$("pop").querySelectorAll(".item")][1].click();
  ok(w.eval("ui.play") === playId && $("pop").hidden, "picks the play again");
  railB("lrail", "notes").click();
  ok($("mnotes").parentNode === $("pop"), "Map notes borrows the notes box");
  w.document.dispatchEvent(new w.KeyboardEvent("keydown", { key: "Escape" }));
  ok($("pop").hidden && $("mnotes").parentNode === $("mn"), "Esc closes it and puts the notes box back");
  railB("lrail", "steps").click(); $("map").dispatchEvent(new w.MouseEvent("pointerdown", { bubbles: true }));
  ok($("pop").hidden, "a click on the map closes a popover");
  $("lfold").click(); ok(!w.document.body.classList.contains("lc") && lw() === "236px", "and shows it again");
  w.eval("HTMLElement.prototype.setPointerCapture = () => {}");
  const gev = (id, type, x) => { const e = new w.MouseEvent(type, { button: 0, bubbles: true, clientX: x }); e.pointerId = 1; $(id).dispatchEvent(e); };
  gev("rgrip", "pointerdown", 1000); gev("rgrip", "pointermove", 900); gev("rgrip", "pointerup", 900);
  ok(rw() === "380px", "dragging the edge widens the lineups panel: " + rw());
  gev("rgrip", "pointerdown", 1000); gev("rgrip", "pointermove", 1300); gev("rgrip", "pointerup", 1300);
  ok(w.document.body.classList.contains("rc") && rw() === "52px", "dragging it nearly shut makes it compact: " + rw());
  ok(shown("rrail") && !shown("nades") && railB("rrail", "nades"), "compact lineups panel is a rail");
  railB("rrail", "nades").click();
  ok(!$("pop").hidden && $("pop").querySelector(".types") && w.getComputedStyle($("right")).width !== "380px" && rw() === "52px", "Lineups opens a popover with type filters");
  w.document.dispatchEvent(new w.KeyboardEvent("keydown", { key: "Escape" }));
  $("rgrip").dispatchEvent(new w.MouseEvent("dblclick", { bubbles: true }));
  ok(!w.document.body.classList.contains("rc") && rw() === "380px", "double-click brings it back at its width");
  ok(JSON.parse(w.localStorage.getItem("cs2m-panels")).r === 380, "kept per browser");

  // the timeline lives in the play bar, which folds to one row; no Hide panels button
  ok($("tl").parentNode === $("bar") && !$("clean"), "timeline is part of the play bar, Hide panels is gone");
  w.eval("renderTL()");
  if (!$("tl").hidden) ok(w.getComputedStyle($("scrub")).display === "none", "with a timeline the full bar has no slider of its own");
  $("bfold").click();
  ok(w.getComputedStyle($("scrub")).display !== "none", "compact bar keeps the slider");
  ok(w.document.body.classList.contains("bc") && w.getComputedStyle($("tl")).display === "none" && JSON.parse(w.localStorage.getItem("cs2m-panels")).bc === true, "compact play bar hides the timeline");
  $("bfold").click();
  ok(!w.document.body.classList.contains("bc") && $("bfold").getAttribute("aria-label") === "Compact play bar", "and shows it again");

  // zoom to a box: everything in it ends up inside the view
  w.eval("fitView(100, 600, 900, 700)"); const fv = JSON.parse(w.eval("JSON.stringify(ui.vb)"));
  ok(fv.x <= 100 && fv.x + fv.s >= 900 && fv.y <= 600 && fv.y + fv.s >= 700, "a long lineup fits in the view (was a fixed 420 square): " + JSON.stringify(fv));
  w.eval("fitView(500, 500, 520, 520)"); ok(JSON.parse(w.eval("JSON.stringify(ui.vb)")).s >= 140, "a short one does not zoom past the zoom limit");

  ok(errs.length === 0, "no page errors " + errs.join("; "));
  // Lineup share code: copy the selected lineup, load it back, and the old throw JSON still loads
  w.eval(`addThrow({ name: "Share test", type: "flash", throw: [0.2, 0.3], land: [0.4, 0.5], aim: "the antenna", game: { pos: [1, 2, 3], player: "Bob", steamid: "76561198000000001" } })`);
  $("lexp").click(); await new Promise(r => setTimeout(r, 50));
  ok(!$("img") && !$("annot") && [...$("left").querySelectorAll("h2")].map(h => h.textContent).filter(x => /^(Map|Share|Import)/.test(x)).join("|") === "Map|Share|Import / export", "the left panel: Map on top, Import / export under Share");
  const code = JSON.parse($("lio").value || "{}");
  ok(!/Bob|7656119/.test($("lio").value) && code.game.pos[2] === 3, "the code does not say who threw it");
  ok(code.kind === "cs2m-lineup" && code.map === "de_dust2" && code.name === "Share test" && !("id" in code) && !("media" in code), "Copy this lineup puts a lineup code in the box");
  const n0 = w.eval("M().lineups.length");
  $("limp").click(); await new Promise(r => setTimeout(r, 50));
  const got = w.eval("M().lineups.at(-1)");
  ok(w.eval("M().lineups.length") === n0 + 1 && got.name === "Share test" && got.type === "flash" && got.aim === "the antenna" && $("lio").value === "", "Load code adds the lineup");
  $("lio").value = '{"name":"Old paste","throw":[0.1,0.1],"land":[0.2,0.2]}'; $("limp").click(); await new Promise(r => setTimeout(r, 50));
  ok(w.eval("M().lineups.at(-1).name") === "Old paste", "a throw as JSON still loads");
  ok(!$("paste") && !$("addpaste"), "the Paste a throw box is gone");
  console.log(fails ? `\n${fails} failed` : "\nall passed");
  process.exit(fails ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(1); });
