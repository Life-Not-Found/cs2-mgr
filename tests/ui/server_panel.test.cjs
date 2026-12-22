// Drives the Server tab (presets, settings form, console) and the Gamemodes tab in jsdom against a real daemon with a fake SteamCMD.
// usage: node server_panel.test.cjs <daemon url> <fake steamcmd> <install dir>   (daemon started with CS2M_NEED_GB=0)
const { JSDOM } = require(process.env.JSDOM_PATH || "jsdom");
const [BASE, FAKE, INST] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0; const ok = (c, m) => { console.log((c ? "ok   " : "FAIL ") + m); if (!c) fails++; };
class ES { constructor() {} addEventListener() {} close() {} }
(async () => {
  const errs = [];
  const dom = await require(process.env.JSDOM_PATH || "jsdom").JSDOM.fromURL(BASE, {
    runScripts: "dangerously", pretendToBeVisual: true,
    beforeParse(w) {
      w.fetch = (u, o) => fetch(new URL(u, BASE).href, o); w.EventSource = ES; w.ResizeObserver = class { observe() {} }; w.matchMedia = () => ({ matches: false });
      w.addEventListener("error", (e) => errs.push(e.message));
    },
  });
  const w = dom.window, $ = (id) => w.document.getElementById(id);
  const until = async (f, ms, what) => { const t = Date.now() + ms; while (Date.now() < t) { if (f()) return true; await sleep(100); } ok(false, "timed out: " + what); return false; };
  const pick = (id, v) => { const e = $(id); e.value = v; e.dispatchEvent(new w.Event("change", { bubbles: true })); };
  const type = (id, v) => { const e = $(id); e.value = v; e.dispatchEvent(new w.Event("input", { bubbles: true })); };
  await until(() => !$("srvbtn").hidden, 6000, "Server button to appear once the manager is detected");
  ok(!$("srvbtn").hidden, "Server button appears when the page is served by the manager");
  // Startup messages (map list loaded, connected) arrive asynchronously and would overwrite the save message: let them settle.
  { let last = null, same = 0; for (let i = 0; i < 40 && same < 6; i++) { const t = $("hint").textContent; same = t === last ? same + 1 : 0; last = t; await sleep(100); } }
  $("srvbtn").click(); await until(() => $("sstat").textContent.includes("Not installed"), 4000, "status");
  ok(!$("srvp").hidden && $("sstat").textContent === "Not installed", "Server tab opens and shows: " + $("sstat").textContent);
  ok($("map").getBoundingClientRect && w.getComputedStyle($("left")).display === "none", "the playbook panels are hidden on the Server tab");
  ok(!$("ssetup").hidden && $("srvp").dataset.setup === "form", "before install the tab is the setup card (status, console and other cards hidden)");
  ok($("setcs2").classList.contains("off") && $("setcs2d").textContent.includes("not installed") && $("setdl").querySelector("input").checked, "no CS2 on this PC: that option says so, Download a separate copy is picked");
  ok($("setdld").textContent.includes("70 GB") && !$("setplugw").hidden && $("setplug").checked && $("setcancel").hidden, "the download says its size; the plugin is offered, ticked; no Cancel on a first setup");
  await until(() => $("presets").childElementCount === 5, 3000, "presets");
  ok([...$("presets").children].map(b => b.querySelector("strong").textContent).join(",") === "Practice,Competitive,Surf,KZ,Prophunt", "starter preset cards");
  ok($("presets").children[0].classList.contains("sel") && $("ptitle").textContent === "Practice" && $("spick").value === "practice", "Practice is selected, in the Server tab's picker and the Gamemodes tab's form");
  ok($("pf-bots") && $("pf-bots").type === "number" && $("pf-pip_preview").type === "checkbox" && !$("pform").textContent.includes("live") && $("pform").textContent.includes("next map") && $("pform").querySelector(".q[data-tip]"), "form generated from the rules: only map/restart badges, help behind ?");
  ok($("sconnect").getAttribute("aria-disabled") === "true", "Connect is disabled while the server is not running");
  ok($("sstart").disabled && $("sstop").disabled, "Start and Stop are disabled before install");
  type("sdir", INST); type("ssteam", FAKE); type("sport", "27020"); type("shost", "127.0.0.1");
  $("ssave").click(); await until(() => $("hint").textContent.includes("saved"), 3000, "save");
  ok($("hint").textContent.includes("saved"), "settings saved from the form");
  ok($("setsteam").value === FAKE, "the setup card shows the saved SteamCMD path");
  $("setplug").checked = false; $("setgo").click();
  await until(() => $("srvp").dataset.setup === "run", 4000, "setup to start");
  ok(!$("setrun").hidden && $("setform").hidden && [...$("setsteps").children].map(l => l.textContent).join(",") === "Get SteamCMD,Download the server", "the job shows its steps: " + $("setsteps").textContent);
  await until(() => $("setsteps").querySelector("li.now") && $("setnow").textContent.startsWith("Downloading"), 8000, "download step");
  ok($("setnow").textContent.startsWith("Downloading") && w.getComputedStyle($("scolL")).display !== "none", "the step's progress, with the console below: " + $("setnow").textContent);
  await until(() => $("sstat").textContent === "Installed, stopped", 30000, "install to finish");
  ok($("ssetup").hidden && !$("srvp").dataset.setup && $("hint").textContent.includes("set up"), "when it is done the card goes and the normal tab is back: " + $("hint").textContent);
  ok($("sinstall").textContent === "Update server" && !$("svalidate").hidden && $("sgf").textContent.startsWith("Game files: a separate copy"), "Server files: Update server, Check files, and where the files come from");
  $("schange").click();
  ok(!$("ssetup").hidden && $("sethd").textContent === "Server game files" && !$("setcancel").hidden && $("setgo").textContent === "Check and update" && $("setplugw").hidden === false, "Change... opens the card with the current choice and a Cancel");
  $("setcancel").click(); ok($("ssetup").hidden, "Cancel closes it");
  ok(!$("sstart").disabled, "Start is enabled after install");
  ok($("pldlg").hidden, "the map pictures are not on the page itself"); $("plopen").click(); ok(!$("pldlg").hidden, "Add maps opens them in a window");
  const chip = k => $("plpick").querySelector(`[data-map="${k}"]`), ticked = k => chip(k).getAttribute("aria-pressed") === "true", key1 = k => $("pladd").dispatchEvent(new w.KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
  ok($("plwhen").value === "vote" && $("plwhen").options[0].textContent === "players vote for the next map", "by default the players vote for the next map when a match ends");
  ok($("plvs").value === "25" && !$("plsecl").hidden && !$("plminl").hidden, "with the vote's length and a time per map beside it");
  $("plwhen").value = ""; $("plwhen").dispatchEvent(new w.Event("change")); ok($("plsecl").hidden && $("plminl").hidden, "staying on the map hides both");
  $("plwhen").value = "vote"; $("plwhen").dispatchEvent(new w.Event("change"));
  ok(!$("pf-map") && $("pllist").children.length === 1 && ticked("de_dust2") && !ticked("de_nuke"), "no separate map setting: Practice's map is the first in its list, and ticked");
  ok(chip("3758986810") && chip("3758986810").textContent.includes("Prophunt"), "Workshop maps from the other gamemodes are offered, saying whose they are");
  chip("3758986810").click(); ok(ticked("3758986810") && $("pllist").children.length === 2, "a click ticks a map and adds it; it stays in the window");
  chip("3758986810").click(); ok(!ticked("3758986810") && $("pllist").children.length === 1, "another click takes it out again");
  type("pladd", "infer"); ok($("plpick").querySelectorAll("button").length === 2 && $("pladdb").hidden, "typing narrows the maps (Inferno and Prophunt Inferno)");
  key1("Enter"); ok(ticked("de_inferno") && $("pladd").value === "", "Enter ticks the first match");
  type("pladd", "de_inferno"); key1("Enter"); ok(ticked("de_inferno") && $("plnotes").textContent.includes("Already"), "Enter on a ticked map does not take it out");
  chip("de_dust2").click();
  ok($("pllist").children.length === 1 && $("pllist").querySelector(".t").title === "Map de_inferno", "only Inferno is left");
  key1("Escape"); ok($("pldlg").hidden, "Esc closes the window");
  ok(!$("psave").disabled && $("pnote").textContent.startsWith("Unsaved changes"), "editing the form marks it unsaved");
  $("sstart").click(); await until(() => /^(Running|Starting)/.test($("sstat").textContent), 5000, "start");
  ok(/^(Running|Starting)/.test($("sstat").textContent), "server process running (the fake never opens the game port, so it stays in Starting): " + $("sstat").textContent);
  ok($("sconnect").getAttribute("aria-disabled") === "false" && $("sconnect").href === "steam://connect/127.0.0.1:27020", "Connect enabled with link " + $("sconnect").href);
  await until(() => $("slog").textContent.includes("Server started"), 4000, "server output in the log");
  ok($("slog").textContent.includes("+map de_inferno") && $("slog").textContent.includes("-port 27020"), "Start saved the form and launched the selected preset with it");
  await until(() => $("presets").children[0].classList.contains("run"), 3000, "running badge");
  ok($("presets").children[0].classList.contains("run") && $("plaunch").hidden && $("sstart").textContent === "Running" && $("sstart").disabled, "the running gamemode is marked; Start says Running; no Restart in the bar with nothing waiting");
  ok($("ptxt").textContent.includes("de_inferno") && $("ptxt").textContent.includes("Practice") && !$("pstop").hidden, "status pill: " + $("ptxt").textContent);
  type("pf-bots", "2"); ok(!$("psave").disabled && !$("pf-bots").closest(".field").querySelector("button.x").hidden, "a changed setting gets a reset button");
  type("pf-bots", "0"); ok($("psave").disabled && $("pnote").textContent === "No unsaved changes", "changed back by hand: nothing to save");
  type("pf-bots", "3"); $("pf-bots").closest(".field").querySelector("button.x").click(); ok($("pf-bots").value === "0" && $("psave").disabled, "reset puts the default back: nothing to save");
  $("plshuf").value = "1"; $("plshuf").dispatchEvent(new w.Event("change")); ok(!$("psave").disabled, "map order changed"); $("plshuf").value = ""; $("plshuf").dispatchEvent(new w.Event("change")); ok($("psave").disabled, "and back");
  type("pf-bots", "2"); ok($("pnote").textContent === "Unsaved changes. Saving: applies at once", "before saving, the form says the change applies at once");
  $("psave").click(); await until(() => $("pmsg").textContent.includes("Applied now"), 3000, "live save");
  ok($("pmsg").textContent.includes("Applied now: Bots"), "after saving: " + $("pmsg").textContent);
  ok($("plaunch").hidden, "a live change needs no Restart button");
  await until(() => $("slog").textContent.includes('got: bot_quota "2"'), 4000, "live cvar");
  ok($("slog").textContent.includes('got: bot_quota "2"'), "the live cvar reached the server");
  $("plopen").click(); chip("de_nuke").click(); $("pldone").click(); $("psave").click(); await until(() => $("pmsg").textContent.includes("Applied now: the map list"), 3000, "map save");
  ok($("plaunch").hidden && [...$("pllist").querySelectorAll("button")].filter(b => b.textContent === "Play now").length === 1 && $("pllist").querySelector(".now .pn"), "a new map in the list waits its turn; Play now changes to it, the current one says Playing now");
  // Suggestions from the server's cvarlist (asked once, kept out of the log)
  $("scmd").dispatchEvent(new w.Event("focus")); type("scmd", "mp_round");
  await until(() => !$("ssug").hidden, 4000, "suggestions");
  const sugs = [...$("ssug").querySelectorAll("li b")].map(b => b.textContent);
  ok(sugs.join() === "mp_roundtime,mp_roundtime_defuse" && $("ssug").textContent.includes("How many minutes each round takes."), "typing shows matching commands with their help: " + sugs.join());
  ok(!$("slog").textContent.includes("How many minutes") && (await (await fetch(BASE + "/api/server/commands")).json()).list.length === 5, "the cvarlist output stays out of the log; the list is kept");
  const key = (k) => $("scmd").dispatchEvent(new w.KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
  key("ArrowDown"); key("ArrowDown");
  ok($("ssug").querySelectorAll("li")[1].getAttribute("aria-selected") === "true", "arrow keys move through them");
  key("Enter");
  ok($("scmd").value === "mp_roundtime_defuse " && $("ssug").hidden, "Enter takes the picked one: " + JSON.stringify($("scmd").value));
  type("scmd", "stat"); await until(() => !$("ssug").hidden, 2000, "status suggested"); key("Tab");
  ok($("scmd").value === "status ", "Tab takes the first one");
  type("scmd", "status"); $("ssend").click(); await until(() => $("slog").textContent.includes("got: status"), 4000, "command");
  ok($("slog").textContent.includes("got: status"), "console command sent from the panel reaches the server");
  $("sstop").click(); await until(() => $("sstat").textContent === "Installed, stopped", 12000, "stop");
  ok($("sstat").textContent === "Installed, stopped" && $("sconnect").getAttribute("aria-disabled") === "true", "stopped; Connect disabled again");
  pick("spick", "surf"); $("sedit").click(); await until(() => !$("gmp").hidden && $("ptitle").textContent === "Surf", 3000, "edit from the Server tab");
  ok($("srvp").hidden && !$("gmp").hidden && $("presets").querySelector(".sel strong").textContent === "Surf" && $("prules").value === "surf" && $("prules").options.length === 6, "Edit gamemode opens it in the Gamemodes tab, with its rules");
  $("predit").click(); await until(() => !$("gmed").hidden, 2000, "rules editor");
  ok($("psec").hidden && $("gmname").value === "Surf rules" && $("gmmsg").textContent.includes("built in") && $("gx-sv_airaccelerate") && $("gx-sv_airaccelerate").value === "150", "Edit rules on built-in rules opens a copy: " + $("gmmsg").textContent);
  $("gmcancel").click(); ok($("gmed").hidden && !$("psec").hidden, "Back returns to the gamemode");
  const q = $("pform").querySelector(".q"); q.dispatchEvent(new w.MouseEvent("mouseover", { bubbles: true }));
  ok(!$("tip").hidden && $("tip").textContent === q.dataset.tip, "hovering ? shows its help");
  ok(!$("pill").hidden && $("ptxt").textContent === "Server stopped", "the pill stays on other tabs: " + $("ptxt").textContent);
  $("tab-playbook").click(); ok($("srvp").hidden && $("gmp").hidden && w.getComputedStyle($("left")).display !== "none", "back to the playbook");
  ok(errs.length === 0, "no script errors" + (errs.length ? ": " + errs.join("; ") : ""));
  process.exit(fails ? 1 : 0);
})().catch((e) => { console.log("TEST ERROR", e); process.exit(1); });
