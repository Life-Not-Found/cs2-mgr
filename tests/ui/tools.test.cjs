// Tools tab: CS2 crosshair share codes (test vectors from akiver/csgo-sharecode, MIT), console lines, saving crosshairs
// and viewmodels with the playbook, and the key binds card now living here.
// usage: node tools.test.cjs <daemon url>   (any running daemon without a token; needs jsdom)
const [BASE] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0; const ok = (c, m) => { console.log((c ? "ok   " : "FAIL ") + m); if (!c) fails++; };
class ES { constructor() {} addEventListener() {} close() {} }
const api = async (method, path, body) => { const r = await fetch(BASE + path, { method, headers: { "content-type": "application/json" }, body: body && JSON.stringify(body) }); return r.status === 204 ? null : r.json(); };
const A = { style: 2, followRecoil: false, centerDotEnabled: true, tStyleEnabled: false, outlineMode: 0, red: 255, green: 0, blue: 0, alpha: 255, outlineRed: 0, outlineGreen: 0, outlineBlue: 0, outlineAlpha: 255,
  gap: 0, length: 5, thickness: 1, dynamicSpreadLimit: 181, splitDistance: 3, innerSplitAlpha: 1, outerSplitAlpha: 0.35, splitSizeRatio: 0, screenHeight: 768, scopeDotScale: 1, scopeDotUseCrosshairColor: false };
const VECTORS = [
  ["CSvbPubOq37zTGqtsPTP5QTrp5CB4xFXiKRLfzJsm49ZRe", A],
  ["CSoYQNXCQtL5b44fPZKwPPZZCUpsywopyvJW3koh75uFih", { ...A, scopeDotUseCrosshairColor: true }],
  ["CSHt3ObzKS3ikGJLRBVrKjPUrhOCikyke53na8cJFtNZKa", { ...A, scopeDotUseCrosshairColor: true, scopeDotScale: 0.55 }],
  ["CSAB6Oby2JUDOrBRy4jRcsR6JOQdhbszKF9GuKQGhKVwAc", { style: 9, followRecoil: true, centerDotEnabled: false, tStyleEnabled: true, outlineMode: 2, red: 10, green: 20, blue: 30, alpha: 200,
    outlineRed: 40, outlineGreen: 50, outlineBlue: 60, outlineAlpha: 128, gap: -7, length: 255, thickness: 12, dynamicSpreadLimit: 64, splitDistance: 127, innerSplitAlpha: 0.29,
    outerSplitAlpha: 0.97, splitSizeRatio: 0.63, screenHeight: 1440, scopeDotScale: 2, scopeDotUseCrosshairColor: true }],
];
const SNAP_D = `cl_crosshair_drawoutline "2"|cl_crosshair_dynamic_maxdist_splitratio "0.63"|cl_crosshair_dynamic_splitalpha_innermod "0.29"|cl_crosshair_dynamic_splitalpha_outermod "0.97"|cl_crosshair_dynamic_splitdist "127"|cl_crosshair_dynamic_spread_limit "64"|cl_crosshair_gap "-7"|cl_crosshair_length "255"|cl_crosshair_recoil "1"|cl_crosshair_screen_height "1440"|cl_crosshair_t "1"|cl_crosshair_thickness "12"|cl_crosshaircolor_a "200"|cl_crosshaircolor_b "30"|cl_crosshaircolor_g "20"|cl_crosshaircolor_r "10"|cl_crosshairdot "0"|cl_crosshairoutline_a "128"|cl_crosshairoutline_b "60"|cl_crosshairoutline_g "50"|cl_crosshairoutline_r "40"|cl_crosshairstyle "9"|cl_ironsight_dot_scale "2"|cl_ironsight_usecrosshaircolor "1"`;
(async () => {
  const errs = [];
  await api("PUT", "/api/db", { maps: { de_dust2: { lineups: [], plays: [] } } });
  const dom = await require(process.env.JSDOM_PATH || "jsdom").JSDOM.fromURL(BASE, {
    runScripts: "dangerously", pretendToBeVisual: true,
    beforeParse(w) {
      // CS2's saved settings come from a fake answer (the real endpoint reads this PC's Steam folder; cargo test covers it)
      w.fetch = (u, o) => String(u).includes("/api/tools/cs2-settings") ? Promise.resolve(new Response(JSON.stringify(w.__cs2 || { accounts: [] }), { status: 200, headers: { "content-type": "application/json" } })) : fetch(new URL(u, BASE).href, o); w.EventSource = ES; w.ResizeObserver = class { observe() {} }; w.matchMedia = () => ({ matches: false });
      w.navigator.clipboard = { writeText: async t => { w.__clip = t; } };
      w.addEventListener("error", (e) => errs.push(e.message));
    },
  });
  const w = dom.window, $ = (id) => w.document.getElementById(id);
  const until = async (f, ms, what) => { const t = Date.now() + ms; while (Date.now() < t) { if (f()) return true; await sleep(100); } ok(false, "timed out: " + what); return false; };
  const type = (id, v) => { const e = $(id); e.value = v; e.dispatchEvent(new w.Event("input", { bubbles: true })); };
  await until(() => !$("tabs").hidden, 6000, "manager detected");

  // share codes
  for (const [code, want] of VECTORS) {
    const got = JSON.parse(w.eval(`JSON.stringify(xhDecode(${JSON.stringify(code)}))`));
    const bad = Object.keys(want).filter(k => got[k] !== want[k]);
    ok(!bad.length, `decodes ${code.slice(0, 10)}…` + (bad.length ? " wrong: " + bad.map(k => `${k}=${got[k]} (want ${want[k]})`).join(", ") : ""));
    ok(w.eval(`xhEncode(${JSON.stringify(want)})`) === code, `encodes back to ${code.slice(0, 10)}…`);
  }
  ok(w.eval(`xhCvars(xhDecode("CSAB6Oby2JUDOrBRy4jRcsR6JOQdhbszKF9GuKQGhKVwAc")).join("|")`) === SNAP_D, "console lines match the library's snapshot");
  for (const [code, why] of [["CSuZhVyU8icUwjTjopBSVi6ctEbq5GiOXJBRdC6LNLKaFL", "newer"], ["CSkSCHQKunGr2yPsJr2U3RTd8ycMA2pEs9jWnxK5KjMmWL", "typo"], ["CSoQhciXBHZUKAbfexZBeMWFKxkrXL5MLumDLj3JYW4snP", "screen height"], ["CSGO-abcde-fghij-kmnop-qrstu-vwxyz", "CS:GO"]]) {
    let msg = ""; try { w.eval(`xhDecode(${JSON.stringify(code)})`); } catch (e) { msg = e.message; }
    ok(msg.includes(why), `refuses ${code.slice(0, 8)}…: ${msg}`);
  }

  // the tab
  $("tab-tools").click();
  ok(!$("toolp").hidden && $("srvp").hidden && $("xh-style").options.length === 10, "Tools tab opens with the crosshair maker (10 styles)");
  ok(w.eval("xhDecode($('xhcode').value).length") === w.eval("xh.length") && $("xhline").value.includes('cl_crosshairstyle "4"'), "the default crosshair shows its code and console line");
  type("xh-gap", "-2"); type("xh-length", "6");
  ok($("xh-gap-r").value === "-2" && w.eval("xh.gap") === -2 && $("xhline").value.includes('cl_crosshair_gap "-2"') && w.eval("xhDecode($('xhcode').value).gap") === -2, "a number box moves the slider, the code and the console line");
  $("xhswatch").querySelector('[aria-label="Cyan"]').click();
  ok($("xh-color").value === "#00ffff" && $("xhline").value.includes('cl_crosshaircolor_g "255"') && $("xhline").value.includes('cl_crosshaircolor_b "255"'), "a swatch sets the color");
  type("xhname", "Cyan tight"); $("xhsave").click();
  await sleep(1300);
  let saved = (await api("GET", "/api/db")).tools;
  ok(saved && saved.crosshairs.length === 1 && saved.crosshairs[0].name === "Cyan tight" && saved.crosshairs[0].code === $("xhcode").value, "Save keeps it with the playbook on the manager");
  $("xhimp").value = VECTORS[3][0]; $("xhimpb").click();
  ok(w.eval("xh.style") === 9 && w.eval("xh.gap") === -7 && $("xh-style").value === "9", "Load reads a share code into the form");
  $("xhimp").value = 'cl_crosshairstyle 4; cl_crosshair_gap "1"\ncl_crosshairdot 1'; $("xhimpb").click();
  ok(w.eval("xh.style") === 4 && w.eval("xh.gap") === 1 && w.eval("xh.centerDotEnabled") && $("xhmsg").textContent.includes("3 settings"), "Load reads console lines on top: " + $("xhmsg").textContent);
  type("xhname", "Second"); $("xhsave").click();
  ok($("xhsaved").querySelectorAll(".sv").length === 2 && $("xhsaved").querySelector(".sv b").textContent === "Second", "old ones stay; the newest is first");
  [...$("xhsaved").querySelectorAll(".sv")][1].querySelectorAll("button")[0].click();
  ok(w.eval("xh.gap") === -2 && w.eval("xh.green") === 255 && w.eval("xh.blue") === 255, "Use loads a saved crosshair back");
  [...$("xhsaved").querySelectorAll(".sv")][1].querySelectorAll("button")[1].click(); await sleep(50);
  ok(w.__clip === saved.crosshairs[0].code, "Copy gives its share code");
  const del = () => [...$("xhsaved").querySelectorAll(".sv")][0].querySelector('[aria-label="Delete Second"]').click();
  del(); ok($("xhsaved").querySelectorAll(".sv").length === 2, "delete asks first"); del();
  ok($("xhsaved").querySelectorAll(".sv").length === 1, "and then deletes");

  // dynamic spread in the preview (a fake canvas records the bars)
  const bars = (c, spread) => w.eval(`(() => { const r = []; const g = { fillRect: (x, y, w2, h) => r.push({ x, y, w: w2, h, f: g.fillStyle }), createLinearGradient: () => ({ addColorStop() {} }), beginPath() {}, arc() {}, rect() {}, stroke() {} };
    drawXh({ width: 420, height: 300, getContext: () => g }, Object.assign({}, XH_DEFAULT, ${JSON.stringify(c)}), { zoom: 1, screen: 1080, bg: "dark", spread: ${spread} }); return r.slice(1); })()`);
  const right = r => r.filter(b => b.h === 2 && b.x > 210 && b.f.startsWith("rgba(0,255,0"));
  ok(right(bars({ style: 4, outlineMode: 0 }, 1))[0].x === right(bars({ style: 4, outlineMode: 0 }, 0))[0].x, "static styles do not move with spread");
  ok(right(bars({ style: 0, outlineMode: 0 }, 1))[0].x > right(bars({ style: 0, outlineMode: 0 }, 0))[0].x, "dynamic styles spread out when moving");
  ok(right(bars({ style: 0, outlineMode: 0, dynamicSpreadLimit: 0 }, 1))[0].x === right(bars({ style: 0, outlineMode: 0 }, 0))[0].x, "spread limit 0 keeps it still");
  const sp = right(bars({ style: 2, outlineMode: 0, splitDistance: 5, splitSizeRatio: 0.5, innerSplitAlpha: 1, outerSplitAlpha: 0.5, length: 10 }, 1));
  ok(sp.length === 2 && sp[0].w === 5 && sp[1].w === 5 && sp[1].x > sp[0].x && sp[1].f.endsWith(",0.5)"), "legacy dynamic splits into inner and outer bars with their own opacity: " + JSON.stringify(sp));
  ok(right(bars({ style: 2, outlineMode: 0, splitDistance: 100 }, 1)).length === 1, "no split before the split distance");
  ok($("xhmove").disabled === ![0, 1, 2, 5, 7].includes(w.eval("xh.style")), "the Moving picker is only on for styles that move");
  ok($("xhmove").value === "anim", "the preview animates an in-game loop by default");
  const fb = st => right(bars({ style: 5, outlineMode: 0 }, 0).length ? bars({ style: 5, outlineMode: 0 }, 0) : [])[0].x;
  ok(w.eval(`(() => { const r = []; const g = { fillRect: (x, y, w2, h) => r.push(x), createLinearGradient: () => ({ addColorStop() {} }), fillText() {} };
    drawXh({ width: 420, height: 300, getContext: () => g }, Object.assign({}, XH_DEFAULT, { style: 5, outlineMode: 0 }), { zoom: 1, screen: 1080, spread: 0, shot: 1 }); return Math.max(...r.slice(1)); })()`) > fb(), "shot feedback (5) opens up on shots");
  ok(w.eval("XH_LOOP").some(p => p[1] === "spraying") && w.eval("XH_LOOP").some(p => p[1] === "counter-strafe"), "the loop runs, stops and sprays");

  // console-only extras
  $("xhreset").click(); await sleep(50);
  ok(!$("xhline").value.includes("sniper_width") && !$("xhline").value.includes("useweaponvalue"), "extras stay out of the console line while unchanged");
  $("xh-weaponGap").checked = true; $("xh-weaponGap").dispatchEvent(new w.Event("change")); type("xh-sniperWidth", "3");
  ok($("xhline").value.endsWith('cl_crosshairgap_useweaponvalue "1"; cl_crosshair_sniper_width "3"'), "changed extras are added to the console line: " + $("xhline").value.slice(-80));
  const code0 = $("xhcode").value; type("xhname", "Extras"); $("xhsave").click(); await sleep(1300);
  ok((await api("GET", "/api/db")).tools.crosshairs.find(e => e.name === "Extras").extra.sniperWidth === 3, "a saved crosshair keeps its extras");
  $("xhreset").click(); await sleep(50);
  [...$("xhsaved").querySelectorAll(".sv")].find(d => d.textContent.includes("Extras")).querySelector("button").click();
  ok(w.eval("xh.sniperWidth") === 3 && w.eval("xh.weaponGap") === true && $("xhcode").value === code0, "Use brings the extras back with the share code");
  $("xhimp").value = "cl_crosshair_friendly_warning 0"; $("xhimpb").click();
  ok(w.eval("xh.friendlyWarn") === false, "console lines with extras load");

  // viewmodel
  [...$("vmpresets").querySelectorAll("button")].find(b => b.textContent === "Classic").click();
  ok($("vmline").value === "viewmodel_presetpos 3; viewmodel_fov 68; viewmodel_offset_x 2.5; viewmodel_offset_y 0; viewmodel_offset_z -1.5; cl_prefer_lefthanded 0", "Classic preset: " + $("vmline").value);
  type("vm-z", "-2"); $("vm-left").checked = true; $("vm-left").dispatchEvent(new w.Event("change"));
  ok($("vmline").value === "viewmodel_fov 68; viewmodel_offset_x 2.5; viewmodel_offset_y 0; viewmodel_offset_z -2; cl_prefer_lefthanded 1", "own values drop the preset: " + $("vmline").value);
  type("vm-fov", "90"); ok(w.eval("vm.fov") === 68, "values are kept in CS2's range");
  $("vmimp").value = "viewmodel_fov 60\nviewmodel_offset_x 1; viewmodel_offset_y 2; viewmodel_offset_z -1"; $("vmimpb").click();
  ok($("vmline").value.startsWith("viewmodel_fov 60; viewmodel_offset_x 1; viewmodel_offset_y 2; viewmodel_offset_z -1"), "Load reads viewmodel console lines: " + $("vmline").value);
  type("vmname", "Mine"); $("vmsave").click(); await sleep(1300);
  saved = (await api("GET", "/api/db")).tools;
  ok(saved.viewmodels.length === 1 && saved.viewmodels[0].v.y === 2 && $("vmsaved").textContent.includes("Mine"), "viewmodels are saved too");
  ok($("vmsvg").innerHTML.split("<polygon").length > 10 && $("vmnote").textContent === "Stand-in · dashed: CS2 default" && $("vmgl").hidden, "without WebGL a plain rifle is drawn, with the default dashed behind it: " + $("vmnote").textContent);
  const vl = await api("GET", "/api/viewmodel");
  ok(vl.ready === false && vl.weapons.some(x => x.id === "ak47"), "the manager lists the preview's weapons and says CS2's files are not here");
  const ex = (v, k, i) => w.eval(`vmFaces(Object.assign({}, VM_DEFAULT, ${JSON.stringify(v)})).flatMap(f => f.pts.map(p => p[${i}]))`).reduce((a, b) => a + b, 0) / w.eval(`vmFaces(Object.assign({}, VM_DEFAULT, ${JSON.stringify(v)})).length * 4`);
  ok(ex({ x: 2.5 }, "x", 0) > ex({ x: -2 }, "x", 0), "offset_x moves the gun right");
  ok(ex({ z: 2 }, "z", 1) < ex({ z: -2 }, "z", 1), "offset_z moves the gun up");
  const span = v => { const xs = w.eval(`vmFaces(Object.assign({}, VM_DEFAULT, ${JSON.stringify(v)})).flatMap(f => f.pts.map(p => p[0]))`); return Math.max(...xs) - Math.min(...xs); };
  ok(Math.abs(w.eval("vmProject(Object.assign({}, VM_DEFAULT, {fov: 68}))([6, 30, -4])[0]") - 160) < Math.abs(w.eval("vmProject(Object.assign({}, VM_DEFAULT, {fov: 54}))([6, 30, -4])[0]") - 160), "a wider viewmodel_fov draws the gun smaller, nearer the middle");

  // Get my CS2 crosshair / viewmodel: the saved file's values, true/false, and the preset number not winning over values
  w.__cs2 = { accounts: [{ account: "39734272", steamid: "76561198000000000", name: "Player One", modified: 1797600000, convars: {
    cl_crosshair_gap: "6", cl_crosshair_length: "7", cl_crosshair_recoil: "true", cl_crosshair_screen_height: "2160", cl_crosshair_t: "false", cl_crosshair_thickness: "3",
    cl_crosshaircolor_a: "251", cl_crosshaircolor_b: "159", cl_crosshaircolor_g: "255", cl_crosshaircolor_r: "0", cl_crosshairstyle: "4", cl_crosshairsize: "1.2",
    cl_prefer_lefthanded: "true", viewmodel_fov: "68", viewmodel_offset_x: "2.5", viewmodel_offset_y: "0", viewmodel_offset_z: "-1.5", viewmodel_presetpos: "2" } }] };
  $("xhget").click(); await until(() => w.eval("xh.gap") === 6, 3000, "crosshair from CS2");
  ok(w.eval("xh.length") === 7 && w.eval("xh.followRecoil") === true && w.eval("xh.screenHeight") === 2160 && w.eval("xh.blue") === 159 && w.eval("xh.alpha") === 251, "Get my CS2 crosshair reads CS2's saved values (true/false too)");
  ok($("xhgetnote").textContent.includes("Player One"), "it says whose settings: " + $("xhgetnote").textContent);
  $("vmget").click(); await until(() => w.eval("vm.fov") === 68, 3000, "viewmodel from CS2");
  ok(w.eval("vm.x") === 2.5 && w.eval("vm.y") === 0 && w.eval("vm.z") === -1.5 && w.eval("vm.left") === true, "Get my CS2 viewmodel: the values win over the preset number (2 = Couch)");
  ok(w.eval(`(() => { const c = {}; vmParse("viewmodel_fov = 64\\nviewmodel_offset_x = -1", c); return c.fov === 64 && c.x === -1; })()`), "console output (name = value) loads");
  ok(w.eval(`(() => { const c = {}; vmParse("viewmodel_presetpos 2", c); return c.fov === 54; })()`), "a preset number alone still loads that preset");
  w.__cs2 = { accounts: [] }; $("xhget").click(); await until(() => $("xhgetnote").textContent.includes("Share or import"), 3000, "fallback");
  ok($("xhgetnote").textContent.includes("Share or import"), "without CS2 on this PC it says how to copy the code from CS2");
  $("vmget").click(); await until(() => $("vmgetnote").textContent.includes("console"), 3000, "vm fallback");
  ok($("vmgetnote").textContent.includes("viewmodel_offset_x;"), "and for the viewmodel which console line to type");

  // key binds moved here
  ok($("toolp").contains($("sbinds")) && $("bdlist").querySelectorAll("input").length >= 8, "key binds live on the Tools tab");
  ok(errs.length === 0, "no page errors " + errs.join("; "));
  console.log(fails ? `\n${fails} failed` : "\nall passed");
  process.exit(fails ? 1 : 0);
})().catch(e => { console.log("FAIL " + e.stack); process.exit(1); });
