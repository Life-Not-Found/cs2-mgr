// Drives the Gamemodes tab in jsdom against a real daemon with a fake SteamCMD: a new gamemode with its own rules (settings
// from the catalog, god mode, commands, stock maps), save, edit rules, a copy of built-in rules, changing rules, Save and
// start, Start from the list, deleting rules.
// usage: node gamemode_maker.test.cjs <daemon url> <fake steamcmd> <install dir>   (daemon started with CS2M_NEED_GB=0)
const [BASE, FAKE, INST] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0; const ok = (c, m) => { console.log((c ? "ok   " : "FAIL ") + m); if (!c) fails++; };
class ES { constructor() {} addEventListener() {} close() {} }
const api = async (method, path, body) => { const r = await fetch(BASE + path, { method, headers: { "content-type": "application/json" }, body: body && JSON.stringify(body) }); return r.json(); };
(async () => {
  const errs = [];
  await api("PUT", "/api/server/config", { installDir: INST, steamcmd: FAKE, port: 27023, host: "127.0.0.1" });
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
  const until = async (f, ms, what) => { const t = Date.now() + ms; while (Date.now() < t) { if (f()) return true; await sleep(100); } ok(false, "timed out: " + what); return false; };
  const type = (id, v) => { const e = $(id); e.value = v; e.dispatchEvent(new w.Event("input", { bubbles: true })); };
  const pick = (id, v) => { const e = $(id); e.value = v; e.dispatchEvent(new w.Event("change", { bubbles: true })); };
  const tick = (id, v) => { const e = $(id); e.checked = v; e.dispatchEvent(new w.Event("change", { bubbles: true })); };
  await until(() => !$("srvbtn").hidden, 6000, "manager detected");
  $("tab-modes").click();
  await until(() => $("presets").childElementCount === 6, 4000, "gamemodes listed");
  const row = name => [...$("presets").children].find(c => c.querySelector("strong").textContent === name);
  ok(!$("gmp").hidden && row("Surf") && row("Surf").querySelector("button.go").textContent === "Start", "Gamemodes tab lists the gamemodes, each with Start");

  // New gamemode with its own rules
  $("pnew").click();
  ok(!$("pnewcard").hidden && $("pnewmode").options.length === 8 && $("pnewmode").options[7].value === "", "New: the 7 built-in rules plus My own rules");
  type("pnname", "Headshot DM"); pick("pnewmode", ""); ok($("pnfrom").disabled && $("pnmdesc").textContent.includes("rules editor"), "own rules: no copying, explains the editor");
  $("pncreate").click();
  ok(!$("gmed").hidden && $("psec").hidden && $("gmtitle").textContent === "New rules" && $("gmdel").hidden && $("gmname").value === "Headshot DM", "My own rules opens the rules editor in place of the form");
  const cat = (await api("GET", "/api/modes")).catalog.length;
  ok(cat > 150 && $("gmsetsum").textContent === `(0 set of ${cat})`, "the whole catalog is offered: " + $("gmsetsum").textContent);
  pick("gmalias", "deathmatch"); type("gmmax", "16"); type("gmdesc", "Headshots only, nobody dies of falls");
  tick("gmonly", false);
  type("gmsearch", "god");
  ok($("gx-cs2m_godmode") && !$("gx-sv_gravity"), "search narrows the settings");
  ok($("gx-cs2m_godmode").closest(".field").textContent.includes("plugin"), "plugin settings are marked");
  tick("gx-cs2m_godmode", true);
  type("gmsearch", "");
  tick("gx-mp_damage_headshot_only", true);
  type("gx-sv_falldamage_scale", "0");
  pick("gx-mp_death_drop_gun", "0");
  type("gx-mp_t_default_primary", "weapon_ak47");
  ok($("gmsetsum").textContent.startsWith("(5 set"), "five settings set: " + $("gmsetsum").textContent);
  tick("gmonly", true);
  ok($("gmset").querySelectorAll(".field").length === 5, "Only the ones set shows the five");
  $("gx-mp_death_drop_gun").closest(".field").querySelector("button.x").click();
  ok($("gmsetsum").textContent.startsWith("(4 set") && !$("gx-mp_death_drop_gun"), "✕ takes a setting out");
  tick("gmonly", false);
  $("gmcmsec").open = true; type("gmcmds", "// warm up longer\nmp_warmuptime 60");
  ok($("gmpl").children.length === 1 && !$("gmmap"), "new rules start with Dust II in their list, no separate map field");
  $("gmpl").querySelector('[aria-label^="Remove"]').click(); ok($("gmpl").children.length === 0, "✕ takes it out");
  type("gmpladd", "de_inferno de_mirage"); $("gmpladdb").click();
  await until(() => $("gmpl").children.length === 2, 3000, "maps added");
  ok(/^\(2 maps, starts on (de_i|I)nferno\)$/.test($("gmplsum").textContent), "maps: " + $("gmplsum").textContent);
  $("gmsave").click();
  await until(() => $("gmmsg").textContent.startsWith("Saved"), 3000, "saved");
  const m = (await api("GET", "/api/modes")).modes.find(x => x.name === "Headshot DM");
  ok(m && m.made && m.source === "user" && m.id === "headshot-dm", "saved as user rules: " + (m && m.id));
  ok(m && m.launch.game_alias === "deathmatch" && m.playlist.maps.map(e => e.map).join() === "de_inferno,de_mirage", "game type and maps saved");
  ok(m && m.cvars.some(([k, v]) => k === "cs2m_godmode" && v === "{cs2m_godmode}") && m.settings.find(s => s.id === "cs2m_godmode").default === true, "god mode is a setting of the rules, default on");
  ok(m && m.commands.includes("mp_warmuptime 60") && !m.commands.some(c => c.includes("warm up longer")), "commands kept, notes left out");
  let prs = (await api("GET", "/api/presets")).presets.filter(p => p.mode === "headshot-dm");
  ok(prs.length === 1 && prs[0].name === "Headshot DM" && $("gmmsg").textContent.includes("made with them"), "saving made the gamemode: " + $("gmmsg").textContent);
  ok($("gmtitle").textContent === "Rules: Headshot DM" && !$("gmdel").hidden && row("Headshot DM") && row("Headshot DM").classList.contains("sel"), "the editor now edits them; the gamemode is listed and selected");

  // Back, then Edit rules: the same values come back
  $("gmcancel").click(); ok($("gmed").hidden && $("ptitle").textContent === "Headshot DM" && $("prules").value === "headshot-dm", "Back shows the gamemode, on its rules");
  $("predit").click();
  ok($("gmname").value === "Headshot DM" && $("gmalias").value === "deathmatch" && $("gmmax").value === "16", "Edit rules brings back name, type, players");
  ok($("gx-cs2m_godmode").checked && $("gx-sv_falldamage_scale").value === "0" && $("gx-mp_t_default_primary").value === "weapon_ak47" && $("gmonly").checked, "and the settings (only the ones set shown)");
  ok($("gmpl").children.length === 2 && $("gmcmds").value === "mp_warmuptime 60", "and the maps and commands");
  tick("gmonly", false); type("gx-sv_gravity", "300"); $("gmsave").click();
  await until(() => $("gmmsg").textContent.startsWith("Saved"), 3000, "saved again");
  await sleep(300);
  const m2 = (await api("GET", "/api/modes")).modes.find(x => x.id === "headshot-dm");
  ok(m2.settings.find(s => s.id === "sv_gravity").default === 300, "an edit saves over the same rules");
  ok((await api("GET", "/api/presets")).presets.filter(p => p.mode === "headshot-dm").length === 1, "and makes no second gamemode");

  // Bad input is refused with the reason
  type("gmmax", "99"); $("gmsave").click();
  await until(() => $("gmmsg").textContent.startsWith("Not saved"), 3000, "refused");
  ok($("gmmsg").textContent.includes("max players"), "refused: " + $("gmmsg").textContent);
  type("gmmax", "16");

  // Edit rules on a built-in: a copy
  $("gmcancel").click(); row("Surf").click(); $("predit").click();
  ok($("gmname").value === "Surf rules" && $("gmst").checked && $("gx-sv_airaccelerate").value === "150" && $("gmdel").hidden, "Surf's rules: a new copy with SharpTimer and its air acceleration");
  $("gmcancel").click();

  // Changing a gamemode's rules
  row("KZ").click(); pick("prules", "competitive");
  await until(() => $("pmsg").textContent.includes("now uses"), 3000, "rules changed");
  ok((await api("GET", "/api/presets")).presets.find(p => p.id === "kz").mode === "competitive", "the Rules picker moves the gamemode onto other rules: " + $("pmsg").textContent);

  // Save and start
  row("Headshot DM").click(); $("predit").click();
  $("gmrun").click();
  for (let i = 0; i < 40 && !(await api("GET", "/api/server")).running; i++) await sleep(200);
  ok((await api("GET", "/api/server")).running && $("gmed").hidden && !$("gmp").hidden, "Save and start starts the server and stays on the Gamemodes tab");
  const pr = (await api("GET", "/api/presets")).presets.find(p => p.mode === "headshot-dm");
  const cfg = require("fs").readFileSync(INST + "/game/csgo/cfg/cs2m/active.cfg", "utf8");
  ok(cfg.includes('cs2m_godmode "1"') && cfg.includes('mp_damage_headshot_only "1"') && cfg.includes('sv_gravity "300"') && cfg.includes("mp_warmuptime 60"), "active.cfg has the settings and commands");
  await until(() => row("Headshot DM").classList.contains("run"), 4000, "running mark");
  ok(row("Headshot DM").querySelector(".go").textContent === "Running" && $("plaunch").hidden && !$("prules").disabled, "the running gamemode is marked; its rules can change while it runs");
  {
    // Rules edited while the server runs them
    $("predit").click(); type("gx-sv_gravity", "350"); $("gmsave").click();
    await until(() => $("gmmsg").textContent.includes("On the running server"), 5000, "rules saved live");
    ok($("gmmsg").textContent.includes("Applied now: ") && !$("gmmsg").textContent.includes("start the gamemode again"), "the rules editor says what the running server does with it: " + $("gmmsg").textContent);
    type("gmmax", "20"); $("gmsave").click();
    await until(() => $("gmmsg").textContent.includes("After a restart: Max players"), 5000, "slots");
    ok($("gmmsg").textContent.includes("After a restart: Max players"), "more slots say restart");
    $("srvbtn").click(); await until(() => !$("swait").hidden, 4000, "waiting line");
    ok($("swaitt").textContent === "Waiting for a restart: Max players." && $("swaitm").hidden && !$("swaitr").hidden, "the Server tab lists what waits: " + $("swaitt").textContent);
    $("tab-modes").click();
  }
  await api("POST", "/api/server/stop");

  // Start from the list
  for (let i = 0; i < 50 && (await api("GET", "/api/server")).running; i++) await sleep(200);
  await sleep(1200);
  row("Competitive").querySelector(".go").click();
  for (let i = 0; i < 40 && !(await api("GET", "/api/server")).running; i++) await sleep(200);
  ok((await api("GET", "/api/server")).session.presetId === "competitive", "Start on a row starts that gamemode");
  await api("POST", "/api/server/stop");

  // Export / Import: the file carries the gamemode and its own rules; the same rules again are reused
  for (let i = 0; i < 50 && (await api("GET", "/api/server")).running; i++) await sleep(200);
  const exp = await api("GET", "/api/presets/" + pr.id + "/export");
  ok(exp.kind === "cs2m-gamemode" && exp.name === "Headshot DM" && exp.rules.id === "headshot-dm" && exp.rules.toml.includes('made_with = "cs2-manager"') && exp.values, "Export: the gamemode with its rules' mode.toml");
  await api("PUT", "/api/presets/" + pr.id, { overrides: { sv_password: "hunter2", sv_gravity: 700 }, commands: ["rcon_password hunter3", "mp_free_armor 1"] });
  const exp2 = JSON.stringify(await api("GET", "/api/presets/" + pr.id + "/export"));
  ok(!exp2.includes("hunter") && exp2.includes("mp_free_armor 1") && exp2.includes('"sv_gravity":700'), "an exported gamemode has no passwords in it");
  await api("PUT", "/api/presets/" + pr.id, { overrides: pr.overrides || {}, commands: pr.commands || [] });
  let clicked = null; w.HTMLAnchorElement.prototype.click = function () { clicked = this.download; };
  w.URL.createObjectURL = () => "blob:x"; w.URL.revokeObjectURL = () => {};
  row("Headshot DM").click(); $("pexp").click();
  await until(() => clicked, 3000, "download");
  ok(clicked === "Headshot DM.cs2m-gamemode.json" && $("pmsg").textContent.includes("with its rules"), "the Export button downloads it: " + clicked);
  await w.eval(`importGamemode(${JSON.stringify(exp)})`);
  let modesNow = (await api("GET", "/api/modes")).modes, ps = (await api("GET", "/api/presets")).presets;
  const imp = ps.find(p => p.name === "Headshot DM (imported)");
  ok(imp && imp.mode === "headshot-dm" && modesNow.filter(m => m.name.startsWith("Headshot DM")).length === 1 && $("ptitle").textContent === "Headshot DM (imported)", "Import: the same rules are reused, the gamemode gets a new name and is selected");
  const changed = { ...exp, name: "Other DM", rules: { ...exp.rules, toml: exp.rules.toml.replace(/sv_gravity = "[^"]*"/, 'sv_gravity = "200"') } };
  await w.eval(`importGamemode(${JSON.stringify(changed)})`);
  modesNow = (await api("GET", "/api/modes")).modes; ps = (await api("GET", "/api/presets")).presets;
  const other = ps.find(p => p.name === "Other DM"), om = other && modesNow.find(m => m.id === other.mode);
  ok(om && om.id !== "headshot-dm" && om.name === "Headshot DM (imported)" && $("pmsg").textContent.includes("were already here"), "different rules under a taken id get a new id: " + $("pmsg").textContent);
  const builtin = await api("POST", "/api/presets/import", { kind: "cs2m-gamemode", name: "My surf", rules: { id: "surf", builtin: true }, values: {} });
  ok(builtin.preset && builtin.preset.mode === "surf", "a gamemode on built-in rules imports by the rules' id");
  ok((await api("POST", "/api/presets/import", { kind: "x" })).error.includes("not a CS2 Manager gamemode file") && (await api("POST", "/api/presets/import", { kind: "cs2m-gamemode", rules: { toml: "id = 1" } })).error.includes("rules in this file"), "bad files are refused");
  await api("DELETE", "/api/presets/" + imp.id); await api("DELETE", "/api/presets/" + other.id); await api("DELETE", "/api/presets/" + builtin.preset.id); await api("DELETE", "/api/modes/" + om.id);

  // The rules as text: loaded when opened, checked on save, the form follows
  row("Headshot DM").click(); $("predit").click();
  ok(!$("gmtxsec").hidden, "own rules have an As text section");
  $("gmtxsec").open = true; $("gmtxsec").dispatchEvent(new w.Event("toggle"));
  await until(() => $("gmtext").value.includes('id = "headshot-dm"'), 3000, "text loaded");
  $("gmtext").value = $("gmtext").value.replace('id = "headshot-dm"', 'id = "renamed"'); $("gmtxsave").click();
  await until(() => $("gmtxmsg").textContent.includes("Not saved"), 3000, "id change refused");
  ok($("gmtxmsg").textContent.includes("id must stay"), "the id cannot change: " + $("gmtxmsg").textContent);
  $("gmtext").value = $("gmtext").value.replace('id = "renamed"', 'id = "headshot-dm"').replace(/^name = .*$/m, 'name = "Headshot DM 2"'); $("gmtxsave").click();
  await until(() => $("gmtxmsg").textContent.startsWith("Saved"), 3000, "text saved");
  ok($("gmname").value === "Headshot DM 2" && $("gmtxsec").open && (await api("GET", "/api/modes")).modes.find(m => m.id === "headshot-dm").name === "Headshot DM 2", "Save text saves the file and the form shows it");
  ok($("gmtxsec").hidden === false && (await api("GET", "/api/modes/competitive/toml")).error.includes("built-in"), "built-in rules have no text to edit");
  $("gmcancel").click();

  // Delete rules: refused while a gamemode uses them, then works
  row("Headshot DM").click(); $("predit").click();
  $("gmdel").click();
  ok($("gmdel").textContent === "Confirm" && $("gmdel").classList.contains("confirm") && !$("toast").hidden && $("toast").textContent.includes("Click Confirm to"), "Delete asks first: the button turns into Confirm and a bubble says why");
  $("gmdel").click();
  ok($("gmdel").textContent === "Delete" && !$("gmdel").classList.contains("confirm"), "the second click does it and the button is back to normal");
  await until(() => $("gmmsg").textContent.includes("gamemodes that use these rules"), 3000, "delete refused");
  ok($("gmmsg").textContent.includes("Headshot DM"), "delete names the gamemode that uses them");
  for (let i = 0; i < 50 && (await api("GET", "/api/server")).running; i++) await sleep(200);
  await api("DELETE", "/api/presets/" + pr.id);
  await sleep(3100);
  $("gmdel").click(); $("gmdel").click();
  await until(() => $("gmed").hidden, 3000, "deleted");
  ok(!(await api("GET", "/api/modes")).modes.some(x => x.id === "headshot-dm"), "deleted");

  ok(errs.length === 0, "no script errors" + (errs.length ? ": " + errs.join("; ") : ""));
  console.log(fails ? `\n${fails} FAILED` : "\nall passed");
  process.exit(fails ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(1); });
