// The theme menu: System follows the desktop's colours (GET /api/desktop, faked here), Dark and Light are the style
// sheet's, your own colours come from the picker and stay. Text and accent are always readable.
// usage: node theme.test.cjs <daemon url>   (any running daemon without a token; needs jsdom)
const [BASE] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0; const ok = (c, m) => { console.log((c ? "ok   " : "FAIL ") + m); if (!c) fails++; };
class ES { constructor() {} addEventListener() {} close() {} }
let desk = { bg: "#24273a", ink: "#cad3f5", accent: "#8aadf4" }, away = false;
const errs = [], said = [];
const open = async (stored, win) => {
  const dom = await require(process.env.JSDOM_PATH || "jsdom").JSDOM.fromURL(BASE, {
    runScripts: "dangerously", pretendToBeVisual: true,
    beforeParse(w) {
      if (stored) w.localStorage.setItem("cs2m-theme", stored);
      if (win) { w.cs2mWin = { mine: true }; w.ipc = { postMessage: (m) => said.push(m) }; }
      w.fetch = (u, o) => String(u).includes("/api/desktop") ? (away ? Promise.reject(new Error("away")) : Promise.resolve(new Response(JSON.stringify(desk), { headers: { "content-type": "application/json" } })))
        : String(u).includes("available.json") ? Promise.reject(new Error("offline")) : fetch(new URL(u, BASE).href, o);
      w.EventSource = ES; w.ResizeObserver = class { observe() {} }; w.matchMedia = () => ({ matches: false, addEventListener() {} });
      w.addEventListener("error", (e) => errs.push(e.message));
    },
  });
  await sleep(500);
  const w = dom.window, root = w.document.documentElement;
  return { w, $: (id) => w.document.getElementById(id), q: (s) => w.document.querySelector("#themes " + s), v: (n) => root.style.getPropertyValue(n), kind: () => root.dataset.theme, kept: () => w.localStorage.getItem("cs2m-theme") };
};
(async () => {
  let p = await open();
  ok(p.kind() === "dark" && !p.v("--bg"), "dark, from the style sheet, until something is picked");
  p.$("theme").click(); await sleep(100);
  ok(!p.$("themes").hidden && p.q("[aria-checked=true]").dataset.use === "dark", "the button opens the menu with the current theme marked");
  p.q("[data-use=light]").click(); ok(p.kind() === "light" && !p.v("--bg"), "Light");
  const css = p.w.document.querySelector("style").textContent;
  for (const [use, sel] of [["dark", ":root{"], ["light", ":root[data-theme=light]{"]]) {
    const at = css.indexOf(sel), rule = css.slice(at, css.indexOf("}", at)), c = p.w.eval(`THEME.colors("${use}")`), m = p.w.eval(`THEME.vars(THEME.colors("${use}"))`);
    ok(["bg", "ink", "acc"].every((k) => rule.includes(`--${k}:${c[k]};`)) && m["--acc"] === c.acc && m["--ink"] === c.ink, `${use}: the menu shows the style sheet's colours, and they can be read`);
  }
  p.q("[data-use=system]").click(); await sleep(50);
  ok(p.v("--bg") === "#24273a" && p.v("--ink") === "#cad3f5" && p.v("--acc") === "#8aadf4" && p.kind() === "dark", "System takes the desktop's background, text and accent");
  desk = { bg: "#eff1f5", ink: "#4c4f69", accent: "#1e66f5" }; p.w.dispatchEvent(new p.w.Event("focus")); await sleep(100);
  ok(p.v("--bg") === "#eff1f5" && p.kind() === "light", "and follows when the desktop changes");
  desk = { dark: true, accent: "#0078d4" }; p.w.dispatchEvent(new p.w.Event("focus")); await sleep(100);
  ok(p.kind() === "dark" && p.v("--bg") === "#0b0d0f", "a desktop that only says dark and an accent gets our dark one with it");
  away = true; p.w.dispatchEvent(new p.w.Event("focus")); await sleep(100); ok(p.kind() === "dark" && p.v("--bg") === "#0b0d0f", "no answer changes nothing"); away = false;

  p.q("[data-part=bg]").click(); ok(p.$("tsv") && p.$("thex").value === "#0b0d0f" && !p.q(".thacc"), "a colour opens the picker on what is shown");
  ok(p.w.THEME === undefined && JSON.parse(p.kept()).use === "system", "only looking changes nothing");
  const type = (t) => { p.$("thex").value = t; p.$("thex").dispatchEvent(new p.w.Event("input", { bubbles: true })); };
  type("#1b"); ok(p.v("--bg") === "#0b0d0f", "half a colour is not taken");
  type("1B0F2E"); ok(p.v("--bg") === "#1b0f2e" && p.q("[data-use=own]").getAttribute("aria-checked") === "true", "typed: it is a theme of your own now, from what was on the screen");
  p.q("[data-part=acc]").click(); p.q("[data-acc='#46a758']").click(); ok(p.v("--acc") === "#46a758" && p.v("--bg") === "#1b0f2e", "an accent from the row; the background stays");
  p.$("tsv").getBoundingClientRect = () => ({ left: 0, top: 0, width: 100, height: 100 });
  p.$("tsv").dispatchEvent(new p.w.MouseEvent("pointerdown", { clientX: 100, clientY: 0, bubbles: true })); ok(/^#0?0?/.test(p.v("--acc")) && p.$("thex").value === "#00ff2f", "a click in the field: full strength of that hue: " + p.$("thex").value);
  p.$("thue").value = 0; p.$("thue").dispatchEvent(new p.w.Event("input")); ok(p.$("thex").value === "#ff0000", "the hue bar");
  p.$("tsv").dispatchEvent(new p.w.KeyboardEvent("keydown", { key: "ArrowDown", shiftKey: true, bubbles: true, cancelable: true })); ok(p.$("thex").value === "#e60000", "and the arrow keys");
  const back = p.w.eval(`["#24273a","#ffffff","#000000","#8aadf4","#f5a524","#e5484d","#46a758","#0078d4","#7f7f7f"].filter(c => { const h = toHsv(c); return fromHsv(h.h || 0, h.s, h.v) !== c; }).join()`); ok(back === "", "colours survive the way through the picker " + back);

  const bad = p.w.eval(`(() => { const L = h => { const [r, g, b] = [1, 3, 5].map(i => parseInt(h.slice(i, i + 2), 16) / 255).map(v => v <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4); return .2126 * r + .7152 * g + .0722 * b; };
    const C = (a, b) => { const x = L(a), y = L(b); return (Math.max(x, y) + .05) / (Math.min(x, y) + .05); }, out = [], all = ["#000000", "#ffffff", "#808080", "#24273a", "#f3f3f3", "#202020", "#0078d4", "#ffff00", "#ff0000", "#0000ff"];
    for (const bg of all) for (const ink of all) for (const acc of all) { const v = THEME.vars({ bg, ink, acc }); if (C(v["--ink"], bg) < 4.4 || C(v["--mute"], bg) < 4.4 || C(v["--acc"], bg) < 3 || C(v["--acc"], v["--floor"]) < 3 || (L(v["--ink"]) > L(bg)) !== (L(v["--mute"]) > L(bg)) || C(v["--on"], v["--acc"]) < 4) out.push([bg, ink, acc].join("/")); } return out; })()`);
  ok(bad.length === 0, "any three colours stay readable " + bad.slice(0, 4).join(" "));
  p.w.document.dispatchEvent(new p.w.KeyboardEvent("keydown", { key: "Escape" })); ok(p.$("themes").hidden && p.w.document.activeElement === p.$("theme"), "Esc closes it");

  const kept = p.kept(); p.w.close(); p = await open(null, true);
  ok(said[0] === "theme\ndark\n#0b0d0f", "the window hears about the theme: " + JSON.stringify(said[0])); p.w.close();
  said.length = 0; p = await open(kept, true); // jsdom keeps nothing between pages
  p.w.close(); ok(kept.includes("#1b0f2e"), "your colours are kept");
  for (const junk of ["{", '{"use":"own"}', '{"use":"own","own":{"bg":"red","ink":"x","acc":1}}', '{"use":"system","desk":{"bg":5}}', "null"]) { p = await open(junk); ok(p.kind() === "dark" && !errs.length, "broken settings start dark: " + junk); p.w.close(); }
  ok(errs.length === 0, "no page errors " + errs.join(" | "));
  console.log(fails ? `${fails} failed` : "all passed"); process.exit(fails ? 1 : 0);
})();
