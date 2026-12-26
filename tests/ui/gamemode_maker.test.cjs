// Makes gamemodes in jsdom against a real daemon with a fake SteamCMD: from Blank, from a copy, on another starting
// point; game type and max players, every setting in one list (timer parts, named values, the switch for all practice
// commands, locked ones, Prophunt's own), a versus series, the server's own name and password, edits while it runs,
// export and import (also of an older version's file).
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

  const setBox = (id, v) => tick(id, v), field = id => $(id).closest(".field"), preset = async n => (await api("GET", "/api/presets")).presets.find(p => p.name === n);
  const save = async () => { $("pmsg").textContent = ""; $("psave").click(); await until(() => $("pmsg").textContent, 4000, "save"); return $("pmsg").textContent; };
  const cfg = () => require("fs").readFileSync(INST + "/game/csgo/cfg/cs2m/active.cfg", "utf8");
  const stopped = async () => { await api("POST", "/api/server/stop"); for (let i = 0; i < 50 && (await api("GET", "/api/server")).running; i++) await sleep(200); };

  // From Blank
  $("pnew").click();
  const opts = [...$("pnfrom").options].map(o => o.textContent);
  ok(!$("pnewcard").hidden && opts[0] === "Blank" && opts.length === 14 && $("pnfrom").value === "mode:blank", "New: Blank and the 7 other starting points, or a copy of the 6 gamemodes: " + opts.length);
  type("pnname", "Headshot DM"); $("pncreate").click();
  await until(() => $("ptitle").textContent === "Headshot DM", 3000, "made");
  ok($("ptype").value === "casual" && $("pmax").value === "10" && $("pllist").children.length === 1 && $("sxsum").textContent === "", "it starts with Blank's game type, slots and map, nothing changed");
  pick("ptype", "deathmatch"); type("pmax", "16");
  ok($("pnote").textContent.startsWith("Unsaved") && !$("psave").disabled, "game type and max players are fields of the gamemode");
  type("sxsearch", "god");
  ok($("sx-cs2m_godmode") && !$("sx-sv_gravity"), "search narrows the settings");
  setBox("sx-cs2m_godmode", true); type("sxsearch", "");
  setBox("sx-mp_damage_headshot_only", true); type("sx-sv_falldamage_scale", "0"); type("sx-mp_t_default_primary", "weapon_ak47"); pick("sx-mp_death_drop_gun", "0");
  ok($("sxsum").textContent === "(5 changed)", "five settings: " + $("sxsum").textContent);
  tick("sxonly", true); ok($("sxform").querySelectorAll(".field.set").length === 5 && $("sxform").querySelectorAll(".field:not(.lead)").length === 5, "Only the ones changed shows the five");
  field("sx-mp_death_drop_gun").querySelector("button.x").click();
  ok($("sxsum").textContent === "(4 changed)" && !$("sx-mp_death_drop_gun"), "the reset button takes one back"); tick("sxonly", false);

  // Named values beside a number
  const steps = field("sx-sv_airaccelerate").querySelector("select.steps");
  ok(steps && steps.options[steps.selectedIndex].text === "CS2", "air acceleration shows 12 as CS2's");
  steps.value = [...steps.options].find(o => o.text === "Surf: fun").value; steps.dispatchEvent(new w.Event("change", { bubbles: true }));
  ok($("sx-sv_airaccelerate").value === "800" && field("sx-sv_airaccelerate").classList.contains("set"), "picking a name fills in the number");
  type("sx-sv_airaccelerate", "333"); ok(field("sx-sv_airaccelerate").querySelector("select.steps").value === "", "any other number is fine too");
  field("sx-sv_airaccelerate").querySelector("button.x").click();

  // The timer's parts show once it is on
  ok($("sx-cs2m_sharptimer") && !$("sx-sharptimer_enable_keys_hud"), "the timer is one switch while it is off");
  setBox("sx-cs2m_sharptimer", true); ok($("sx-sharptimer_enable_keys_hud") && $("sx-sharptimer_checkpoints_enabled"), "on, its parts can be set");
  setBox("sx-cs2m_sharptimer", false); ok(!$("sx-sharptimer_enable_keys_hud") && $("sxsum").textContent === "(4 changed)", "off again");

  // One switch for the practice commands
  ok($("sx-allcmds").options[$("sx-allcmds").selectedIndex].text === "Admins only", "Blank keeps practice commands for admins");
  $("sx-allcmds").value = "1"; $("sx-allcmds").dispatchEvent(new w.Event("change", { bubbles: true }));
  ok($("sx-cs2m_cmd_noclip").value === "1" && $("sx-cs2m_cmd_record").value === "1" && $("sxsum").textContent === "(12 changed)", "one switch sets all eight");
  pick("sx-cs2m_cmd_god", "0"); ok($("sx-allcmds").options[$("sx-allcmds").selectedIndex].text.startsWith("Mixed"), "one set apart: Mixed");
  pick("sx-allcmds", String([...$("sx-allcmds").options].findIndex(o => o.text === "Admins only"))); ok($("sxsum").textContent === "(4 changed)", "back to admins: nothing left to remember");

  type("pcmds", "// warm up longer\nmp_warmuptime 60");
  $("pllist").querySelector('[aria-label^="Remove"]').click();
  type("pladd", "de_inferno de_mirage"); $("pladdb").click(); await until(() => $("pllist").children.length === 2, 3000, "maps");
  ok((await save()).startsWith("Saved"), "saved");
  let p = await preset("Headshot DM");
  ok(p.mode === "blank" && p.gameAlias === "deathmatch" && p.maxPlayers === 16 && Object.keys(p.values).length === 0 && JSON.stringify(Object.keys(p.overrides).sort()) === '["cs2m_godmode","mp_damage_headshot_only","mp_t_default_primary","sv_falldamage_scale"]', "only what differs from Blank is kept: " + JSON.stringify(p.overrides));
  type("pmax", "99"); ok((await save()).includes("max players: 1 to 64"), "refused: " + $("pmsg").textContent); type("pmax", "16");
  ok($("psave").disabled, "back to the saved number: nothing to save");

  // Start it, change it while it runs
  $("plaunch").click();
  for (let i = 0; i < 40 && !(await api("GET", "/api/server")).running; i++) await sleep(200);
  await until(() => row("Headshot DM").classList.contains("run"), 4000, "running mark");
  ok(['cs2m_godmode "1"', 'mp_damage_headshot_only "1"', 'mp_t_default_primary "weapon_ak47"', "mp_warmuptime 60", 'cs2m_cmd_noclip "2"'].every(l => cfg().includes(l)) && !cfg().includes("cs2m_sharptimer"), "active.cfg has the starting point, the changes and the extra lines");
  type("sx-sv_gravity", "350"); type("sx-mp_roundtime", "4");
  ok((await save()).startsWith("Applied now: ") && cfg().includes('mp_roundtime_hostage "4"') && cfg().includes('mp_roundtime_defuse "4"'), "one round time for every kind of map, live: " + $("pmsg").textContent);
  type("pmax", "20"); ok((await save()).includes("After a restart: Max players"), "more slots say restart");
  $("srvbtn").click(); await until(() => !$("swait").hidden, 4000, "waiting line");
  ok($("swaitt").textContent === "Waiting for a restart: Max players." && $("swaitm").hidden && !$("swaitr").hidden, "the Server tab lists what waits: " + $("swaitt").textContent);

  // The server's own name and password, whatever gamemode runs
  type("svname", "My box"); type("spass", "hunter2"); $("sfrsave").click();
  await until(() => $("sfrnote").textContent === "Saved.", 4000, "name saved");
  await until(() => cfg().includes('sv_password "hunter2"'), 3000, "in the cfg");
  const lines = () => $("slog").textContent;
  await until(() => lines().includes('got: hostname "My box"'), 4000, "live name");
  ok(cfg().includes('hostname "My box"') && lines().includes('got: hostname "My box"') && !(await api("GET", "/api/modes")).catalog.some(s => s.id === "hostname"), "name and password are the server's, live, and no gamemode setting");
  type("spass", "soup;quit"); $("sfrsave").click(); await until(() => $("sfrnote").textContent.includes("password"), 3000, "bad password refused"); type("spass", "hunter2");
  $("tab-modes").click(); await stopped();

  // Another starting point: maps and changes stay
  row("Headshot DM").click(); pick("prules", "competitive");
  await until(() => $("pmsg").textContent.includes("based on"), 3000, "based on");
  p = await preset("Headshot DM");
  ok(p.mode === "competitive" && p.overrides.sv_gravity === 350 && p.playlist.maps.length === 2 && $("ptype").value === "deathmatch", "Based on: another starting point keeps the maps and what was changed: " + $("pmsg").textContent);

  // Prophunt: its own settings in the same list, what the map decides locked
  row("Prophunt").click();
  ok($("pf-hide_time") && $("pf-hide_time").closest("section").dataset.g === "Prophunt" && $("sxform").querySelector("section").dataset.g === "Prophunt", "Prophunt's own settings come first in the list");
  ok($("sx-mp_roundtime").disabled && field("sx-mp_roundtime").title.includes("Round time under Prophunt") && $("ptype").disabled, "what the map decides is locked, with the reason: " + field("sx-mp_roundtime").title);

  // A series in any gamemode
  row("Competitive").click(); ok(!$("sx-cs2m_endless_round").disabled && !$("vs-teamSize") && !$("vs-draft").checked && !$("plwhen").disabled && $("plvsw").hidden, "Competitive: nothing locked, Versus is off");
  tick("vs-draft", true); ok($("vs-teamSize") && $("plwhen").disabled && $("plwhen").selectedOptions[0].textContent === "Versus: the teams pick" && !$("plvsw").hidden && $("sx-cs2m_endless_round").disabled && $("sx-mp_respawn_on_death_t").disabled, "with a series, its settings show, Next map is greyed out and says why, and what would stop it is locked");
  pick("vs-teamSize", "1"); pick("vs-bestOf", "2"); ok($("plneed").textContent.includes("at least 6 maps for a best of 5"), $("plneed").textContent);
  ok((await save()).startsWith("Not saved") && $("pmsg").textContent.includes("at least 6"), "too few maps are refused: " + $("pmsg").textContent);
  pick("vs-bestOf", "0"); type("pladd", "de_inferno de_mirage de_nuke de_ancient"); $("pladdb").click(); await until(() => $("pllist").children.length === 5, 3000, "maps");
  await save(); p = await preset("Competitive"); ok(p.playlist.draft && p.playlist.teamSize === 2 && p.playlist.bestOf === 1, "saved with the map list");
  await api("POST", "/api/presets/competitive/launch"); await sleep(700);
  ok(cfg().includes('cs2m_team_size "2"') && cfg().includes('cs2m_best_of "1"') && cfg().includes('cs2m_no_warmup "0"') && cfg().includes('mp_respawn_on_death_t "0"'), "the plugin gets the series and what it needs");
  await stopped();

  // A copy
  $("pnew").click(); pick("pnfrom", "copy:headshot-dm"); $("pncreate").click();
  await until(() => $("ptitle").textContent === "Headshot DM copy", 3000, "copied");
  p = await preset("Headshot DM copy"); ok(p.mode === "competitive" && p.maxPlayers === 20 && p.gameAlias === "deathmatch" && p.overrides.sv_gravity === 350 && p.commands.length === 2, "a copy has everything");

  // Export / Import
  const pr = await preset("Headshot DM");
  await api("PUT", "/api/presets/" + pr.id, { commands: ["rcon_password hunter3", "mp_free_armor 1"] });
  const exp = await api("GET", "/api/presets/" + pr.id + "/export");
  ok(exp.kind === "cs2m-gamemode" && exp.maxPlayers === 20 && exp.gameAlias === "deathmatch" && exp.rules.builtin && !JSON.stringify(exp).includes("hunter"), "Export: everything but passwords");
  let clicked = null; w.HTMLAnchorElement.prototype.click = function () { clicked = this.download; }; w.URL.createObjectURL = () => "blob:x"; w.URL.revokeObjectURL = () => {};
  row("Headshot DM").click(); $("pexp").click(); await until(() => clicked, 3000, "download");
  ok(clicked === "Headshot DM.cs2m-gamemode.json", "the Export button downloads it: " + clicked);
  await w.eval(`importGamemode(${JSON.stringify(exp)})`);
  const imp = await preset("Headshot DM (imported)");
  ok(imp && imp.maxPlayers === 20 && imp.overrides.sv_gravity === 350 && $("ptitle").textContent === imp.name, "Import makes it again under a new name");
  // A file from the version with rules of one's own
  const toml = 'id = "old"\nname = "Old rules"\nmade_with = "cs2-manager"\n[settings.max_players]\ntype = "int"\ndefault = 12\n[settings.sv_gravity]\ntype = "float"\ndefault = 400.0\napply = "live"\n[cvars]\nsv_gravity = "{sv_gravity}"\n[launch]\ngame_alias = "casual"\nmap = "de_dust2"\nmax_players = "{max_players}"\n';
  await w.eval(`importGamemode(${JSON.stringify({ kind: "cs2m-gamemode", name: "Old", rules: { id: "old", name: "Old rules", toml }, values: { sv_gravity: 300, max_players: 12 }, overrides: { hostname: "X", mp_roundtime_defuse: 3 } })})`);
  p = await preset("Old");
  ok(p && p.mode === "old" && p.overrides.sv_gravity === 300 && p.overrides.mp_roundtime === 3 && !p.maxPlayers && !p.overrides.hostname && [...$("prules").options].some(o => o.value === "old"), "an older file with its own rules still imports, in today's form: " + JSON.stringify(p && p.overrides));
  await w.eval(`importGamemode(${JSON.stringify({ kind: "cs2m-gamemode", name: "Old 2", rules: { toml: toml.replace("400.0", "200.0") }, values: {} })})`);
  ok($("pmsg").textContent.includes("were already here") && (await preset("Old 2")).mode !== "old", "different rules under a taken id get a new id: " + $("pmsg").textContent);
  ok((await api("POST", "/api/presets/import", { kind: "x" })).error.includes("not a CS2 Manager gamemode file") && (await api("POST", "/api/presets/import", { kind: "cs2m-gamemode", rules: { toml: "id = 1" } })).error.includes("rules in this file"), "bad files are refused");

  // Delete asks first
  row("Old 2").click(); $("pdel").click();
  ok($("pdel").textContent === "Confirm" && $("pdel").classList.contains("confirm") && !$("toast").hidden, "Delete asks first"); $("pdel").click();
  await until(() => !row("Old 2"), 3000, "deleted"); ok(!row("Old 2"), "the second click deletes it");
  await stopped();

  const ids = [...w.document.querySelectorAll("[id]")].map(e => e.id), twice = ids.filter((x, i) => ids.indexOf(x) !== i);
  ok(!twice.length, "no two things on the page share an id" + (twice.length ? ": " + twice.join(", ") : ""));
  ok(errs.length === 0, "no script errors" + (errs.length ? ": " + errs.join("; ") : ""));
  console.log(fails ? `\n${fails} FAILED` : "\nall passed");
  process.exit(fails ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(1); });
