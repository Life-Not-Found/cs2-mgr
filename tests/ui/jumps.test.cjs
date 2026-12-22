// Skill jumps recorded in game (/rec): Captures preview, Import, the list with rename / delete / undo, and what
// the plugin gets from /api/trainer.
// usage: node jumps.test.cjs <daemon url>   (any running daemon without a token; needs jsdom)
const [BASE] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0; const ok = (c, m) => { console.log((c ? "ok   " : "FAIL ") + m); if (!c) fails++; };
class ES { constructor() {} addEventListener() {} close() {} }
const api = async (method, path, body) => { const r = await fetch(BASE + path, { method, headers: { "content-type": "application/json" }, body: body && JSON.stringify(body) }); const t = await r.text(); return t ? JSON.parse(t) : null; };
(async () => {
  const errs = [];
  await api("PUT", "/api/db", { maps: { de_dust2: { radar: { pos_x: -2476, pos_y: 3239, scale: 4.4 }, lineups: [], plays: [] } } });
  await api("POST", "/api/throw", { type: "jump", map: "de_dust2", name: "Xbox", game: { pos: [-500, 1000, 0], ang: [0, 45, 0], land: [-200, 1300, 60], path: [[-500, 1000, 0, 0], [-300, 1200, 0, 1], [-200, 1300, 60, 1.6]], hops: [{ from: [-300, 1200, 0], speed: 247.4, to: [-200, 1300, 60] }], steamid: "1" } });
  const dom = await require(process.env.JSDOM_PATH || "jsdom").JSDOM.fromURL(BASE, {
    runScripts: "dangerously", pretendToBeVisual: true,
    beforeParse(w) {
      w.fetch = (u, o) => fetch(new URL(u, BASE).href, o); w.EventSource = ES; w.ResizeObserver = class { observe() {} }; w.matchMedia = () => ({ matches: false });
      w.addEventListener("error", (e) => errs.push(e.message));
    },
  });
  const w = dom.window, $ = (id) => w.document.getElementById(id);
  const until = async (f, ms, what) => { const t = Date.now() + ms; while (Date.now() < t) { if (await f()) return true; await sleep(100); } ok(false, "timed out: " + what); return false; };
  const card = () => $("inbox").querySelector(".cap");
  await until(() => card(), 6000, "capture listed");
  await until(() => w.eval("Object.keys(catalog).length > 0"), 8000, "map list");
  w.eval('useMap("de_dust2")');
  ok($("jumpw").hidden, "no Skill jumps section without jumps");
  ok(card().textContent.includes("Skill jump: 1 jump, take-off speed 247"), "the card says what it is: " + card().textContent);
  card().dispatchEvent(new w.Event("mouseenter"));
  ok($("map").innerHTML.includes('class="jump"') && $("map").innerHTML.includes("Xbox"), "hovering draws it");
  [...card().querySelectorAll("button")].find(b => b.textContent === "Import").click();
  ok(!$("jumpw").hidden && $("jumps").textContent.includes("Xbox") && !$("jdetail").hidden && $("jinfo").textContent.includes("/train jumps 1"), "imported, listed and selected: " + $("jinfo").textContent);
  ok($("map").innerHTML.includes('class="jump"') && w.eval("M().lineups.length") === 0, "drawn on the map; it is not a lineup");
  $("jname").value = "Xbox from mid"; $("jname").dispatchEvent(new w.Event("input"));
  ok($("jumps").textContent.includes("Xbox from mid"), "renamed");
  await until(async () => { const j = (await api("GET", "/api/trainer")).jumps[0]; return j && j.jumps[0].name === "Xbox from mid"; }, 4000, "saved for the plugin");
  const t = await api("GET", "/api/trainer");
  ok(t.maps.length === 0 && t.jumps[0].map === "de_dust2" && t.jumps[0].jumps[0].hops[0].speed === 247.4, "the plugin gets it apart from the lineups");
  $("delJ").click(); $("delJ").click();
  ok($("jumpw").hidden && !$("map").innerHTML.includes('class="jump"'), "taken out (with a confirm)");
  $("undo").click();
  ok(!$("jumpw").hidden && $("jumps").textContent.includes("Xbox from mid"), "Undo brings it back");

  // Boosts: the same thing with a teammate to stand on, also without a jump
  await api("POST", "/api/throw", { type: "jump", map: "de_dust2", name: "Mid boost", game: { pos: [-500, 1000, 72], ang: [0, 45, 0], land: [-400, 1100, 110], path: [], hops: [{ from: [-490, 1010, 72], speed: 250, to: [-400, 1100, 110] }], bases: [{ pos: [-500, 1000, 0], yaw: 45, crouch: false }], steamid: "1" } });
  await api("POST", "/api/throw", { type: "jump", map: "de_dust2", name: "Peek", game: { pos: [0, 1000, 54], ang: [0, 45, 0], land: [0, 1000, 54], path: [], hops: [], bases: [{ pos: [0, 1000, 0], yaw: 45, crouch: true }], steamid: "1" } });
  w.eval(`inbox = ${JSON.stringify(await api("GET", "/api/inbox"))}; renderInbox()`);
  const cards = () => [...$("inbox").querySelectorAll(".cap")], find = n => cards().find(c => c.textContent.includes(n));
  ok(find("Mid boost").textContent.includes("Boost: on a standing teammate, 1 jump, take-off speed 250") && find("Mid boost").innerHTML.includes("#i-boost"), "a boost's card: " + find("Mid boost").textContent);
  ok(find("Peek").textContent.includes("Boost: on a crouched teammate, no jump, just up there"), "one without a jump: " + find("Peek").textContent);
  find("Mid boost").dispatchEvent(new w.Event("mouseenter"));
  ok($("map").innerHTML.includes('class="mate"'), "the map shows where the teammate stands");
  [...find("Mid boost").querySelectorAll("button")].find(b => b.textContent === "Import").click();
  [...find("Peek").querySelectorAll("button")].find(b => b.textContent === "Import").click();
  ok($("jumps").children.length === 3 && $("jumps").children[0].innerHTML.includes("#i-jump") && $("jumps").children[1].innerHTML.includes("#i-boost") && $("jinfo").textContent.includes("/train boosts 2; a bot stands in"), "listed with the jumps, with their own icon: " + $("jinfo").textContent);
  // Without a play all of them are on the map; a click picks one, a click beside it lets go
  w.eval("ui.jump = null; ui_()");
  const dots = () => $("map").querySelectorAll(".jumpdot").length;
  ok(w.eval("cur()") == null && dots() === 3, "every jump and boost is on the map: " + dots());
  w.eval("{ const q = mapJumps(M())[1]; act([q[1], q[2]]); }");
  ok(w.eval("ui.jump === M().jumps[1].id") && dots() === 2 && !$("jdetail").hidden, "a click on one selects it");
  w.eval("act([5, 5])"); ok(w.eval("ui.jump") === null && dots() === 3, "a click beside it lets go");
  w.eval("ui.jump = M().jumps[2].id; ui_()");
  $("jcrouch").click(); ok(w.eval("jump().game.crouch") === true && $("jinfo").textContent.includes("ends crouched"), "ends crouched can be ticked: " + $("jinfo").textContent);
  $("jcrouch").click(); ok(w.eval("jump().game.crouch") === false && !$("jcrouch").checked && !$("jinfo").textContent.includes("ends crouched"), "and unticked");
  // /s in the trainer in game: the recording is replaced, the old one comes back with a click
  const old = w.eval("JSON.stringify(jump().game)"), jid = w.eval("jump().id"), better = { ...JSON.parse(old), land: [7, 8, 9] };
  await until(async () => (await api("GET", "/api/trainer")).jumps.some(m => m.jumps.some(q => q.id === jid)), 4000, "the jump in the manager");
  const hop = { from: [0, 0, 0], speed: 250, to: [7, 8, 9] };
  await api("POST", "/api/trainer/jump", { id: jid, game: { ...better, hops: [hop] } });
  w.eval(`replacedJump(${JSON.stringify({ id: jid, game: { ...better, hops: [hop] }, prev: JSON.parse(old) })})`);
  const inManager = async () => (await api("GET", "/api/trainer")).jumps.flatMap(m => m.jumps).find(q => q.id === jid).land;
  ok(w.eval("jump().game.land[0]") === 7 && !$("jprev").hidden && (await inManager())[0] === 7, "a better try from the game replaces the recording");
  const mouse = (type, x, y) => $("jprev").dispatchEvent(new w.MouseEvent(type, { bubbles: true, clientX: x, clientY: y })), pause = ms => new Promise(f => setTimeout(f, ms));
  mouse("pointerdown", 2, 2); $("jprev").click(); ok(w.eval("JSON.stringify(jump().game)") === old && w.eval("jump().prev.land[0]") === 7, "Earlier recording brings the old one back");
  ok($("jprev").textContent === "Back to newer recording", "then the button offers the newer one");
  mouse("pointermove", 4, 4); await pause(1200); ok(!$("toast").hidden, "the bubble stays while the mouse is on the button");
  mouse("pointermove", 300, 300); await pause(500); ok($("toast").hidden, "and goes when it moves away");
  w.eval('say("Saved a while after the click, with the mouse elsewhere.")'); mouse("pointermove", 400, 300); await pause(900); ok(!$("toast").hidden, "a message that comes when the mouse is already elsewhere can be read");
  $("jprev").click(); ok(w.eval("jump().game.land[0]") === 7 && $("jprev").textContent === "Earlier recording", "and back again");
  w.eval(`replacedJump(${JSON.stringify({ id: jid, game: JSON.parse(old), prev: { ...better, hops: [hop] }, earlier: true, swapped: true })})`);
  ok(w.eval("JSON.stringify(jump().game)") === old && w.eval("jump().earlier") === true && $("jprev").textContent === "Back to newer recording" && $("hint").textContent.includes("earlier recording again"), "/undo in the game shows here too: " + $("hint").textContent);
  w.eval(`replacedJump(${JSON.stringify({ id: jid, game: { ...better, hops: [hop] }, prev: JSON.parse(old), earlier: false, swapped: true })})`);
  ok(w.eval("jump().game.land[0]") === 7 && !w.eval("jump().earlier") && $("jprev").textContent === "Earlier recording", "and back to the newer one");
  $("jprev").click(); w.eval(`replacedJump(${JSON.stringify({ id: jid, game: { ...better, hops: [hop] }, prev: JSON.parse(old) })})`);
  ok($("jprev").textContent === "Earlier recording", "a new try from the game is the newer one again");
  $("jprev").click();
  // A /rec that could be a route or a jump: a button shows the other one
  await api("POST", "/api/throw", { type: "route", map: "de_dust2", name: "Hop", t: { length: 5 }, game: { path: [[0, 0, 0, 0], [100, 0, 0, 1]], steamid: "1" }, alt: { type: "jump", map: "de_dust2", name: "Hop", game: { pos: [0, 0, 0], ang: [0, 0, 0], land: [100, 0, 60], path: [], hops: [{ from: [50, 0, 0], speed: 240, to: [100, 0, 60] }], bases: [], steamid: "1" } } });
  w.eval(`inbox = ${JSON.stringify(await api("GET", "/api/inbox"))}; renderInbox()`);
  const swapBtn = t => [...find("Hop").querySelectorAll("button")].find(b => b.textContent === t);
  ok(find("Hop").textContent.includes("Route, 5 s") && swapBtn("It's a skill jump"), "saved as a route, offers the skill jump");
  swapBtn("It's a skill jump").click(); await until(() => swapBtn("It's a route"), 3000, "the swap");
  ok(find("Hop").textContent.includes("Skill jump: 1 jump") && (await api("GET", "/api/inbox")).find(c => c.name === "Hop").type === "jump", "now a skill jump, in the manager too: " + find("Hop").textContent);
  // A boost recorded from the head up: its start on the ground is added on the map
  ok(!$("jstart").hidden && $("jfromx").hidden, "a boost without a start on the ground offers to add one");
  $("jfrom").click(); ok($("jfrom").textContent === "Click the map…", "waits for a click on the map");
  const cross = () => $("map").style.cursor.includes("crosshair") && !$("map").classList.contains("look");
  ok(w.eval("ui.tool") === "look" && cross(), "with the crosshair, as when placing a lineup");
  $("jfrom").click(); ok(!cross(), "cancelled: the hand again");
  $("jfrom").click(); $("jumps").children[0].click(); ok(!cross() && !w.eval("ui.startFor"), "another one picked: the hand again");
  w.eval("ui.jump = M().jumps[2].id; ui_()"); $("jfrom").click();
  w.eval("act([500, 400])");
  ok(!cross(), "after the click the hand again");
  const want = [Math.round(-2476 + 0.5 * 1024 * 4.4), Math.round(3239 - 0.4 * 1024 * 4.4)];
  ok(JSON.stringify(w.eval("jump().game.from")) === JSON.stringify(want) && $("map").innerHTML.includes('class="from"') && $("jfrom").textContent === "Move start" && !$("jfromx").hidden, "a click sets it, in game units: " + w.eval("JSON.stringify(jump().game.from)"));
  $("jumps").children[0].click(); ok(!$("jstart").hidden && $("jfrom").textContent === "Move start" && $("jfromx").hidden, "an ordinary jump's start can be moved");
  $("jfrom").click(); w.eval("act([400, 400])");
  ok(Array.isArray(w.eval("jump().game.from")) && $("map").innerHTML.includes('class="from"') && $("jfromx").textContent === "Recorded start" && !$("jfromx").hidden, "a click moves it: " + w.eval("JSON.stringify(jump().game.from)"));
  $("jfromx").click(); ok(w.eval("jump().game.from") === undefined && !$("map").innerHTML.includes('class="from"'), "and back to the recorded one");
  await until(async () => ((await api("GET", "/api/trainer")).jumps[0] || { jumps: [] }).jumps.length === 3 && (await api("GET", "/api/trainer")).jumps[0].jumps[2].from, 4000, "boosts saved for the plugin");
  const bt = (await api("GET", "/api/trainer")).jumps[0].jumps;
  ok(bt[0].bases.length === 0 && bt[1].bases[0].yaw === 45 && bt[2].bases[0].crouch === true && bt[2].hops.length === 0 && JSON.stringify(bt[2].from) === JSON.stringify(want) && bt[1].from === null, "the plugin gets where the teammates stand and the added start");
  ok(errs.length === 0, "no page errors " + errs.join("; "));
  console.log(fails ? `\n${fails} failed` : "\nall passed");
  process.exit(fails ? 1 : 0);
})();
