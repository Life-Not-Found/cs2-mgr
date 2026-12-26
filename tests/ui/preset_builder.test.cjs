// Drives the preset builder in jsdom against a real daemon with a fake SteamCMD: New preset card, server settings
// catalog, commands, map playlist (stock maps only, so no Steam lookups), rotation buttons, console "Send + add".
// usage: node preset_builder.test.cjs <daemon url> <fake steamcmd> <install dir>   (daemon started with CS2M_NEED_GB=0)
const [BASE, FAKE, INST] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0; const ok = (c, m) => { console.log((c ? "ok   " : "FAIL ") + m); if (!c) fails++; };
class ES { constructor() {} addEventListener() {} close() {} }
const api = async (method, path, body) => { const r = await fetch(BASE + path, { method, headers: { "content-type": "application/json" }, body: body && JSON.stringify(body) }); return r.json(); };
(async () => {
  const errs = [];
  // Install first through the API, so the test is about the builder.
  await api("PUT", "/api/server/config", { installDir: INST, steamcmd: FAKE, port: 27021, host: "127.0.0.1" });
  await api("POST", "/api/server/install");
  for (let i = 0; i < 100 && !(await api("GET", "/api/server")).installed; i++) await sleep(200);
  const dom = await require(process.env.JSDOM_PATH || "jsdom").JSDOM.fromURL(BASE, {
    runScripts: "dangerously", pretendToBeVisual: true,
    beforeParse(w) {
      w.fetch = (u, o) => fetch(new URL(u, BASE).href, o); w.EventSource = ES; w.ResizeObserver = class { observe() {} }; w.matchMedia = () => ({ matches: false });
      w.addEventListener("error", (e) => errs.push(e.message));
    },
  });
  const w = dom.window, $ = (id) => w.document.getElementById(id);
  const until = async (f, ms, what) => { const t = Date.now() + ms; while (Date.now() < t) { if (f()) return true; await sleep(100); } ok(false, "timed out: " + what); return false; };
  const type = (id, v) => { const e = $(id); e.value = v; e.dispatchEvent(new w.Event("input", { bubbles: true })); };
  const pick = (id, v) => { const e = $(id); e.value = v; e.dispatchEvent(new w.Event("change", { bubbles: true })); };
  await until(() => !$("srvbtn").hidden, 6000, "manager detected");
  $("tab-modes").click();
  await until(() => $("presets").childElementCount === 6, 4000, "presets");

  // Prophunt carries its rules' maps as its own list (filled when the manager loads the gamemodes)
  [...$("presets").children].find(b => b.textContent.includes("Prophunt")).click();
  await until(() => $("ptitle").textContent === "Prophunt", 3000, "Prophunt selected");
  ok($("pllist").children.length === 5 && $("pllist").textContent.includes("Prophunt Office"),
     "Prophunt's editor lists the rules' 5 maps: " + $("pllist").children.length);
  ok(!$("pnote").textContent.includes("Unsaved"), "showing them is no unsaved change: " + $("pnote").textContent);

  // New preset card
  $("pnew").click();
  ok(!$("pnewcard").hidden && $("pnfrom").options.length === 14, "New opens a card: name, start from");
  pick("pnfrom", "mode:surf"); type("pnname", "My surf");
  ok($("pnmdesc").textContent.toLowerCase().includes("surf"), "the card describes the gamemode");
  $("pncreate").click();
  await until(() => $("ptitle").textContent === "My surf", 3000, "new gamemode selected");
  ok($("pnewcard").hidden && [...$("presets").children].some(b => b.textContent.includes("My surf")), "created and selected; the card closes");

  // Playlist with stock maps (Workshop lookups are covered by the flow test)
  ok($("plsum").textContent === "(empty)", "a new surf preset has an empty playlist");
  type("pladd", "Mirage, de_nuke de_mirage");
  $("pladdb").click(); await until(() => $("pllist").children.length === 2, 3000, "maps added");
  ok($("plnotes").textContent.startsWith("Added 2 maps"), "names added once each: " + $("plnotes").textContent);
  ok($("pllist").children[0].querySelector(".t").title === "Map de_mirage" && !$("pf-map"), "Mirage alone means de_mirage; there is no separate map setting");
  $("pllist").children[1].querySelector('[aria-label^="Move up"]').click();   // nuke up
  ok($("pllist").children[0].querySelector(".t").title === "Map de_nuke", "maps can be reordered");
  type("plmin", "15"); $("plshuf").value = "1"; $("plshuf").dispatchEvent(new w.Event("change"));
  ok($("plsum").textContent === "(2 maps, shuffled)" && $("plmin").value === "15", "summary: " + $("plsum").textContent);

  // Server settings catalog
  $("sxsec").open = true;
  ok($("sxform").querySelectorAll("section").length >= 7 && $("sxform").querySelectorAll("section:not([hidden])").length === 1 && $("sxform").querySelectorAll("nav button").length >= 7 && $("sx-mp_friendlyfire") && $("sx-mp_teamname_1") && !w.document.querySelector("[id='sx-hostname']"), "settings are grouped and include the catalog");
  ok($("sx-sv_airaccelerate").value === "150" && !$("sx-sv_airaccelerate").closest(".field").classList.contains("set"), "what Surf sets shows with its value, as not changed");
  [...$("sxform").querySelectorAll("nav button")].find(b => b.textContent === "Movement").click();
  ok(!$("sx-sv_gravity").closest("section").hidden && $("sx-mp_teamname_1").closest("section").hidden, "the group list shows one group at a time");
  $("sx-sv_gravity").focus(); type("sx-sv_gravity", "400");
  ok($("sx-sv_gravity").closest(".field").classList.contains("set") && $("sxsum").textContent === "(1 changed)", "changing a value adds it to the preset");
  ok(w.document.activeElement === $("sx-sv_gravity"), "focus stays in the field after it is added");
  type("sx-sv_gravity", "800"); ok(!$("sx-sv_gravity").closest(".field").classList.contains("set") && $("sxsum").textContent === "", "typing the old value again takes the change back");
  type("sx-sv_gravity", "400"); type("sx-mp_teamname_1", "My surf");
  const mr = $("sx-mp_friendlyfire"); mr.checked = true; mr.dispatchEvent(new w.Event("change"));
  ok($("sxsum").textContent === "(3 changed)", "three set: " + $("sxsum").textContent);
  $("sx-mp_friendlyfire").closest(".field").querySelector("button.x").click();
  ok($("sxsum").textContent === "(2 changed)" && !$("sx-mp_friendlyfire").closest(".field").classList.contains("set"), "the reset button puts one back");

  // Commands
  type("pcmds", "// my lines\nsv_showimpacts 1\n");
  ok($("pnote").textContent.startsWith("Unsaved changes") && $("pbar").classList.contains("dirty") && !$("pbar").hidden, "unsaved: the bottom bar warns");
  $("psave").click(); await until(() => $("pmsg").textContent.startsWith("Saved"), 3000, "save");
  const saved = (await api("GET", "/api/presets")).presets.find(p => p.name === "My surf");
  ok(saved && saved.overrides.sv_gravity === 400 && saved.overrides.mp_teamname_1 === "My surf" && !("mp_friendlyfire" in saved.overrides), "overrides saved: " + JSON.stringify(saved && saved.overrides));
  ok(saved && saved.commands.join("|") === "// my lines|sv_showimpacts 1", "commands saved line by line");
  ok(saved && saved.playlist.maps.map(m => m.map).join(",") === "de_nuke,de_mirage" && saved.playlist.minutes === 15 && saved.playlist.shuffle, "playlist saved");
  type("pcmds", "say \"oops"); $("psave").click(); await until(() => $("pmsg").textContent.startsWith("Not saved"), 3000, "bad command");
  ok($("pmsg").textContent.includes("quote is not closed"), "a broken command line is refused: " + $("pmsg").textContent);
  type("pcmds", "// my lines\nsv_showimpacts 1"); ok($("psave").disabled && $("pmsg").textContent === "", "the saved text again: nothing to save, the error is gone");

  // Launch: the playlist picks the first map; Next map and Play now go through the manager
  ok($("plaunch").textContent === "Start", "the form's button says Start");
  $("plaunch").click(); await sleep(300); $("srvbtn").click();
  await until(() => $("slog").textContent.includes("Server started"), 6000, "server start");
  ok($("spick").value === saved.id && $("sstart").textContent === "Running", "the Server tab's picker shows the running gamemode");
  const log = $("slog").textContent;
  ok(/\+map de_(nuke|mirage)/.test(log) && log.includes("Playlist: 2 maps shuffled, players vote for the next one when a match ends, a vote every 15 min"), "started on a playlist map; log says how it rotates");
  ok(log.includes('got: sv_gravity "400"') || (await api("GET", "/api/server")).running, "server running with the preset");
  await until(() => !$("snext").hidden, 4000, "Next map button");
  ok(!$("snext").hidden, "Next map shows on the server card");
  const before = (await api("GET", "/api/server/playlist")).map;
  $("snext").click(); await until(() => $("slog").textContent.includes("got: changelevel"), 4000, "changelevel");
  const after = (await api("GET", "/api/server/playlist")).map;
  ok(after !== before && $("slog").textContent.includes("got: changelevel " + after), `Next map changed ${before} -> ${after}`);
  const rowOf = k => [...$("pllist").children].find(li => li.querySelector(".t").title === "Map " + k);
  await until(() => rowOf(before).querySelector("button.play") && rowOf(after).querySelector(".pn"), 4000, "Playing now follows the map change");
  rowOf(before).querySelector("button.play").click();
  await until(() => $("slog").textContent.includes("got: changelevel " + before), 4000, "play now");
  ok($("slog").textContent.includes("got: changelevel " + before), "Play now changes to that map");
  const rows = () => [...$("squeuenow").children, ...$("squeuelist").children];
  await until(() => !$("squeue").hidden && rows().length === 2 && rows()[0].textContent.includes(before), 4000, "map queue");
  const q = rows();
  ok($("squeuenow").children.length === 1 && !$("squeueh").hidden && $("squeueht").textContent === "Up next" && !q[0].querySelector(".handle") && q[1].querySelector(".handle"), "the playing map sits on its own above Up next");
  ok(q[0].textContent.includes("Playing now") && q[1].textContent.includes("Next") && q[1].textContent.includes(after), "Map queue: playing map first, next one second");
  ok(q.every(li => li.querySelector(".mthumb")) && !q[0].querySelector("button") && q[1].querySelector("button").textContent === "Play now", "Map queue rows have a thumbnail; Play now on the others");
  {
    const r = await api("PUT", "/api/server/playlist", { order: [0, 1] });
    ok(r && r.maps.length === 2, "PUT /api/server/playlist takes a full order");
    const bad = await fetch(BASE + "/api/server/playlist", { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify({ order: [0, 0] }) });
    ok(bad.status === 409, "an order that repeats a map is refused");
    ok(!q[0].draggable && q[1].draggable, "only maps not playing can be dragged");
  }

  {
    // A map added to the running gamemode shows up in the queue without a reload; a removed setting can wait for the map
    const p = (await api("GET", "/api/presets")).presets.find(x => x.name === "My surf");
    await api("PUT", "/api/presets/" + p.id, { playlist: { ...p.playlist, maps: [...p.playlist.maps, { map: "de_inferno" }] } });
    await until(() => rows().length === 3, 4000, "queue follows the edit");
    ok(rows()[2].textContent.includes("de_inferno"), "a map added to the running gamemode shows up last in the queue");
    const o = { ...p.overrides }; delete o.sv_gravity;
    await api("PUT", "/api/presets/" + p.id, { overrides: o });
    await until(() => !$("swait").hidden, 4000, "waiting line");
    ok(/^Waiting for the next map: .+\.$/.test($("swaitt").textContent) && !$("swaitm").hidden && $("swaitr").hidden, "the Server tab lists what waits for the next map: " + $("swaitt").textContent);
    $("swaitm").click(); await until(() => $("swait").hidden, 4000, "waiting cleared");
    ok($("swait").hidden, "Reload map applies it");
    await api("PUT", "/api/presets/" + p.id, { overrides: p.overrides, playlist: p.playlist });
  }

  // Console: Send + add to preset
  type("scmd", "mp_autokick 0"); $("saddp").click();
  await until(() => $("slog").textContent.includes("got: mp_autokick 0"), 4000, "console send");
  const p2 = (await api("GET", "/api/presets")).presets.find(p => p.name === "My surf");
  ok(p2.commands.includes("mp_autokick 0"), "Send + add to preset: sent and kept in the running preset's commands");
  await until(() => $("pcmds").value.includes("mp_autokick 0"), 3000, "editor shows the new line");
  ok($("pcmds").value.includes("mp_autokick 0"), "the commands box shows it");

  await api("POST", "/api/server/stop");
  ok(errs.length === 0, "no script errors" + (errs.length ? ": " + errs.join("; ") : ""));
  console.log(fails ? `\n${fails} FAILED` : "\nall passed");
  process.exit(fails ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(1); });
