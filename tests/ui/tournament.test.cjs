// The tournament option of Versus in jsdom, against a real daemon with a fake SteamCMD and server: the options in the
// gamemode, sign-ups as the plugin sends them, seeding, teams, the bracket, results from the game and set by hand.
// usage: node tournament.test.cjs <daemon url> <fake steamcmd> <install dir>   (daemon started with CS2M_NEED_GB=0)
const [BASE, FAKE, INST] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0; const ok = (c, m) => { console.log((c ? "ok   " : "FAIL ") + m); if (!c) fails++; };
const events = {};
class ES { addEventListener(n, f) { events[n] = f; } close() {} }
const call = async (method, path, body) => { const r = await fetch(BASE + path, { method, headers: { "content-type": "application/json" }, body: body && JSON.stringify(body) }); return [r.status, await r.json().catch(() => null)]; };
const api = async (...a) => (await call(...a))[1];
(async () => {
  const errs = [];
  await api("PUT", "/api/server/config", { installDir: INST, steamcmd: FAKE, port: 27031, host: "127.0.0.1" });
  await api("POST", "/api/server/install");
  for (let i = 0; i < 100 && !(await api("GET", "/api/server")).installed; i++) await sleep(200);
  const dom = await require(process.env.JSDOM_PATH || "jsdom").JSDOM.fromURL(BASE, {
    runScripts: "dangerously", pretendToBeVisual: true,
    beforeParse(w) {
      w.fetch = (u, o) => fetch(new URL(u, BASE).href, o); w.EventSource = ES; w.ResizeObserver = class { observe() {} }; w.matchMedia = () => ({ matches: false });
      w.HTMLElement.prototype.scrollIntoView = () => {};
      w.addEventListener("error", (e) => errs.push(e.message));
    },
  });
  const w = dom.window, $ = (id) => w.document.getElementById(id);
  const until = async (f, ms, what) => { const t = Date.now() + ms; while (Date.now() < t) { if (await f()) return true; await sleep(60); } ok(false, "timed out: " + what); return false; };
  const change = (id, v) => { const e = $(id); if (e.type === "checkbox") e.checked = v; else e.value = v; e.dispatchEvent(new w.Event("change", { bubbles: true })); };
  const log = async () => (await api("GET", "/api/server/log?since=0")).lines.map(l => l.text).join("\n");
  // What the plugin does: act, and the page hears of it through the event.
  const game = async (body) => { const [code, j] = await call("POST", "/api/tournament", { game: true, ...body }); if (code === 200) events.tournament({ data: JSON.stringify(j.tournament) }); return [code, j]; };

  // ---- the options
  ok((await call("POST", "/api/tournament", { do: "enter", steamid: "1001", name: "Ann" }))[0] === 409, "no tournament without its gamemode running");
  await until(() => !$("srvbtn").hidden, 6000, "manager detected");
  $("tab-modes").click();
  await until(() => $("presets").childElementCount === 6, 4000, "gamemodes listed");
  [...$("presets").children].find(c => c.querySelector("strong").textContent === "Versus").querySelector("strong").click();
  await until(() => $("ptitle").textContent === "Versus", 3000, "Versus open");
  ok($("vs-teamSize") && !$("vs-finalBestOf") && !$("vs-tournament").checked && !$("vs-randomMaps").checked && $("vs-waitMinutes").value === "3", "a series: picked maps, 3 minutes of waiting, no tournament");
  change("vs-randomMaps", true);
  ok($("plwhen").disabled && $("plwhen").selectedOptions[0].textContent === "Versus: random maps" && /drawn at random/.test($("plvsw").textContent), "random maps: Next map says so: " + $("plvsw").textContent);
  change("vs-randomMaps", false); ok($("plwhen").selectedOptions[0].textContent === "Versus: the teams pick" && /teams pick/.test($("plvsw").textContent), "and off: the teams pick");
  change("vs-tournament", true);
  ok($("vs-bestOf").value === "0" && $("vs-finalBestOf").value === "1" && !$("vs-secondFinal").checked && !$("vs-randomTeams"), "a tournament: best of 1, the final best of 3, one final; no random teams in 1v1");
  ok(!$("vs-fillTeams"), "nothing to fill in 1v1");
  change("vs-teamSize", "1"); ok($("vs-randomTeams") && $("vs-fillTeams") && !$("vs-fillTeams").checked, "random teams and filling with bots from 2v2 on, off");
  change("vs-fillTeams", true);
  change("vs-finalBestOf", "2"); ok(/at least 6 maps|^$/.test($("plneed").textContent), "a final best of 5 needs six maps");
  change("vs-finalBestOf", "1"); change("vs-secondFinal", true); change("vs-randomMaps", true); $("vs-waitMinutes").value = "99"; $("vs-waitMinutes").dispatchEvent(new w.Event("input")); change("vs-waitMinutes", "99");
  ok($("vs-waitMinutes").value === "15" && !$("vs-voteSeconds"), "waiting is 1 to 15 minutes; random maps need no time per pick");
  $("vs-waitMinutes").value = "2"; $("vs-waitMinutes").dispatchEvent(new w.Event("input")); change("vs-waitMinutes", "2"); ok(!$("psave").disabled, "unsaved");
  $("psave").click(); await until(() => $("psave").disabled, 4000, "saved");
  let pl = (await api("GET", "/api/presets")).presets.find(p => p.id === "versus").playlist;
  ok(pl.tournament && pl.teamSize === 2 && pl.bestOf === 1 && pl.finalBestOf === 3 && pl.secondFinal && pl.randomMaps && pl.waitMinutes === 2 && !pl.randomTeams && pl.fillTeams, "saved with the map list");

  // ---- signing up
  ok($("tourcard").hidden, "no card while the server is stopped");
  await api("POST", "/api/presets/versus/launch"); $("srvbtn").click();
  await until(() => !$("tourcard").hidden, 9000, "the card shows while it runs");
  const cfg = require("fs").readFileSync(INST + "/game/csgo/cfg/cs2m/active.cfg", "utf8");
  ok(/cs2m_tournament "?1/.test(cfg) && /cs2m_random_maps "?1/.test(cfg) && /cs2m_wait_minutes "?2/.test(cfg) && /cs2m_best_of "?1/.test(cfg), "the plugin gets the options");
  ok($("tournow").textContent.includes("/join") && $("tourend").disabled, "sign-ups are open: " + $("tournow").textContent);
  await game({ do: "team", steamid: "1001", name: "Ann", team: "Red" });
  await game({ do: "enter", steamid: "1002", name: "Bob", team: "red" });
  let r = await game({ do: "enter", steamid: "1003", name: "Cy", team: "red" });
  ok(r[0] === 409 && /full/.test(r[1].error), "a full team: " + r[1].error);
  await game({ do: "team", steamid: "1003", name: "Cy", team: "Blue" });
  for (const [i, n] of ["Dee", "Eve", "Fay", "Gus", "Hal"].entries()) await game({ do: "enter", steamid: String(1004 + i), name: n });
  ok($("tourteams").children.length === 2 && $("toursolo").textContent.includes("Hal") && $("toursum").textContent === "(2v2, 8 signed up)", "two teams, five without one: " + $("toursum").textContent);
  const names = () => [...$("tourteams").querySelectorAll("input")].map(x => x.value);
  $("tourteams").children[1].querySelector("button[title='Seed higher']").click();
  await until(() => names()[0] === "Blue", 3000, "seeded higher"); ok(names().join() === "Blue,Red", "the arrows change the seeding");
  const nm = $("tourteams").querySelector("input"); nm.value = "Navy"; nm.dispatchEvent(new w.Event("change"));
  await until(() => names()[0] === "Navy", 3000, "renamed");
  $("tourdraw").click(); await until(() => $("tourteams").children.length === 4 && !$("toursolo").textContent, 3000, "teams drawn");
  ok(names().slice(0, 2).join() === "Navy,Red", "drawn teams keep the ones there are: " + names());
  [...$("tourteams").querySelectorAll(".pl .x")].pop().click(); await until(() => $("toursum").textContent.includes("7 signed up"), 3000, "one taken out");
  ok((await api("GET", "/api/tournament")).complete === true, "seven players and a bot are four full teams (Fill teams with bots)");
  await game({ do: "enter", steamid: "1020", name: "Ivy" });
  ok((await api("GET", "/api/tournament")).complete, "eight are");
  ok((await log()).includes("got: css_cs2m_tournament"), "the plugin is told of changes on the page");

  // ---- the bracket
  $("tourstart").click(); await until(async () => (await log()).includes("got: css_cs2m_tournament start"), 3000, "Start goes through the plugin");
  r = await game({ do: "start", force: true, players: [] });
  ok(r[0] === 200 && !$("tourbrk").hidden && $("tourteams").hidden && $("tourstart").hidden, "started");
  const boxes = () => [...$("tourbrk").querySelectorAll(".mw:not(.skip) .m")], box = id => $("tourbrk").querySelector(`[data-id="${id}"]`), txt = id => [...box(id).querySelectorAll("span")].map(s => s.textContent).join(" / ");
  ok(boxes().length === 7 && [...$("tourbrk").querySelectorAll("h4")].map(h => h.textContent).join() === "Winners round 1,Winners final,Losers round 1,Losers final,Grand final,Second final", "four teams: 3 + 2 matches and two finals: " + [...$("tourbrk").querySelectorAll("h4")].map(h => h.textContent));
  let t = r[1].tournament, c = t.current;
  ok(box(c.id).classList.contains("now") && $("tournow").textContent.startsWith("Next: "), "the next match stands out: " + $("tournow").textContent);
  await game({ do: "live", match: c.id, maps: [0, 0], map: "Mirage" });
  ok($("tournow").textContent.startsWith("Now: ") && $("tournow").textContent.includes("on Mirage"), "live: " + $("tournow").textContent);
  await game({ do: "result", match: c.id, winner: 1, maps: [0, 1] });
  ok(box(c.id).querySelectorAll(".s")[1].classList.contains("win") && box(c.id).textContent.includes("1"), "the result shows with its maps");
  box(c.id).click(); ok(!$("choose").hidden && $("choose").querySelectorAll("button").length === 2, "a played match can be corrected");
  $("choose").querySelector("button").click(); await until(() => box(c.id).querySelector(".s").classList.contains("win"), 3000, "corrected");
  ok(box("F1").classList.contains("can") === false && txt("F1").includes("Winner of match"), "the final waits for its teams: " + txt("F1"));
  for (let i = 0; i < 9; i++) { t = await api("GET", "/api/tournament"); if (!t.current) break; if (t.current.id === "F1") ok(t.current.bestOf === 3, "the final is a best of 3"); await game({ do: "result", match: t.current.id, winner: t.current.id === "F1" ? 1 : 0, maps: [1, 0] }); }
  ok(t.state === "done" && t.matches.length === 7 && !t.matches[6].skipped && $("tournow").textContent.includes("won the tournament"), "lost the first final, so a second one decided: " + $("tournow").textContent);
  events.tournament({ data: JSON.stringify({ error: "A tournament needs at least 3 teams, there is 1." }) });
  ok($("toast").textContent.includes("at least 3 teams"), "a start the game refused is said on the page");
  $("tourend").click(); await until(() => $("tourbrk").hidden && $("toursum").textContent.includes("0 signed up"), 3000, "sign-ups open again");

  // ---- live changes and another gamemode
  await api("PUT", "/api/presets/versus", { playlist: { ...pl, tournament: false, waitMinutes: 5 } });
  await until(async () => { const l = await log(); return l.includes('got: cs2m_tournament "0"') && l.includes('got: cs2m_wait_minutes "5"'); }, 3000, "a change reaches the running server");
  ok((await call("PUT", "/api/presets/versus", { playlist: { ...pl, waitMinutes: 0 } }))[0] === 400 && (await call("PUT", "/api/presets/versus", { playlist: { ...pl, finalBestOf: 4 } }))[0] === 400, "bad values are refused");
  await api("POST", "/api/server/stop"); await until(() => $("tourcard").hidden, 9000, "stopped: the card goes");
  ok(errs.length === 0, "no page errors " + errs.join("; "));
  console.log(fails ? `\n${fails} failed` : "\nall passed");
  process.exit(fails ? 1 : 0);
})();
