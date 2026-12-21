// Lineup pictures and videos are stored by the manager (/api/media): uploads go there, files an older version kept in
// the browser's IndexedDB move there on connect, and the viewer loads them from the manager.
// usage: node media.test.cjs <daemon url>   (any running daemon without a token; needs jsdom)
const [BASE] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0; const ok = (c, m) => { console.log((c ? "ok   " : "FAIL ") + m); if (!c) fails++; };
class ES { constructor() {} addEventListener() {} close() {} }
const raw = (method, path, body, type) => fetch(BASE + path, { method, headers: type ? { "content-type": type } : {}, body });
const api = async (method, path, body) => { const r = await raw(method, path, body && JSON.stringify(body), "application/json"); return r.status === 204 ? null : r.json(); };
const PNG = Buffer.from("89504e470d0a1a0a0000000d49484452", "hex");

// A small IndexedDB stand-in (jsdom has none): one database, one store, async requests like the real one.
function fakeIdb(w, store) {
  const req = (fn) => { const r = {}; setTimeout(() => { r.result = fn(); r.onsuccess && r.onsuccess(); }, 0); return r; };
  const db = { close() {}, transaction() {
    const tx = { objectStore: () => ({
      get: (k) => req(() => store.get(k)), put: (v, k) => req(() => store.set(k, v)),
      delete: (k) => req(() => store.delete(k)), getAllKeys: () => req(() => [...store.keys()]),
    }) };
    setTimeout(() => tx.oncomplete && tx.oncomplete(), 5);
    return tx;
  }, createObjectStore() {} };
  w.indexedDB = { open: () => { const r = { result: db }; setTimeout(() => r.onsuccess && r.onsuccess(), 0); return r; } };
}

(async () => {
  const errs = [];
  // ---- the API
  ok((await raw("PUT", "/api/media/pic1", PNG, "image/png")).status === 204, "PUT stores a file");
  let r = await raw("GET", "/api/media/pic1");
  ok(r.status === 200 && r.headers.get("content-type") === "image/png" && Buffer.from(await r.arrayBuffer()).equals(PNG), "GET serves it back with its type");
  ok((await raw("PUT", "/api/media/pic1", Buffer.from("vid"), "video/mp4")).status === 204 && (await raw("GET", "/api/media/pic1")).headers.get("content-type") === "video/mp4", "PUT again replaces it (another type)");
  ok((await raw("PUT", "/api/media/..%2Fx", PNG, "image/png")).status === 400 && (await raw("GET", "/api/media/a.b")).status === 400, "ids with dots or slashes are refused");
  let list = await api("GET", "/api/media");
  ok(list.length === 1 && list[0].id === "pic1" && list[0].bytes === 3 && list[0].age < 60, "the list has id, size and age");
  ok((await raw("DELETE", "/api/media/pic1")).status === 204 && (await raw("GET", "/api/media/pic1")).status === 404 && (await api("GET", "/api/media")).length === 0, "DELETE removes it");

  // ---- the UI: files an older version kept in the browser move to the manager
  await api("PUT", "/api/db", { maps: { de_dust2: { plays: [], lineups: [{ id: "l1", name: "Window", type: "smoke", throw: [0.1, 0.1], land: [0.2, 0.2], media: [{ id: "old1", kind: "img", name: "old.png" }] }] } } });
  const idb = new Map(), hints = new Set();
  const dom = await require(process.env.JSDOM_PATH || "jsdom").JSDOM.fromURL(BASE, {
    runScripts: "dangerously", pretendToBeVisual: true,
    beforeParse(w) {
      w.fetch = async (u, o = {}) => fetch(new URL(u, BASE).href, o.body instanceof w.Blob ? { ...o, body: Buffer.from(await o.body.arrayBuffer()) } : o);
      w.EventSource = ES; w.ResizeObserver = class { observe() {} }; w.matchMedia = () => ({ matches: false });
      w.URL.createObjectURL = () => "blob:x"; w.URL.revokeObjectURL = () => {};
      idb.set("old1", new w.Blob([PNG], { type: "image/png" })); idb.set("orphan", new w.Blob(["x"], { type: "image/png" }));
      fakeIdb(w, idb);
      new w.MutationObserver(() => { const h = w.document.getElementById("hint"); if (h && h.textContent) hints.add(h.textContent); }).observe(w.document, { childList: true, subtree: true, characterData: true });
      w.addEventListener("error", (e) => errs.push(e.message));
    },
  });
  const w = dom.window, $ = (id) => w.document.getElementById(id);
  const until = async (f, ms, what) => { const t = Date.now() + ms; while (Date.now() < t) { if (await f()) return true; await sleep(100); } ok(false, "timed out: " + what); return false; };
  await until(async () => (await api("GET", "/api/media")).some(m => m.id === "old1"), 6000, "old file moved");
  r = await raw("GET", "/api/media/old1");
  ok(r.status === 200 && Buffer.from(await r.arrayBuffer()).equals(PNG), "a picture kept in the browser is now in the manager");
  await until(() => idb.size === 0, 3000, "browser storage emptied");
  ok(idb.size === 0, "the browser copy and a file no lineup used are gone from IndexedDB");
  ok([...hints].some(t => /Moved 1 lineup picture/.test(t)), "says so");
  ok(w.eval("urlOf('old1')") instanceof w.Promise && (await w.eval("urlOf('old1')")) === "/api/media/old1", "the viewer loads it from the manager");

  // ---- a new picture goes straight to the manager
  w.eval("ui.lineup = 'l1'; ui_()");
  await w.eval(`addMedia([new File([new Uint8Array([${[...PNG].join(",")}])], "new.png", { type: "image/png" })], "img")`);
  const nid = w.eval("nade().media[1] && nade().media[1].id");
  ok(nid && (await raw("GET", "/api/media/" + nid)).headers.get("content-type") === "image/png" && !idb.has(nid), "a new picture is uploaded, not kept in the browser");
  await until(async () => (await api("GET", "/api/db")).maps.de_dust2.lineups[0].media.length === 2, 3000, "lineup saved");
  ok((await api("GET", "/api/db")).maps.de_dust2.lineups[0].media[1].name === "new.png", "the lineup keeps only its record");

  ok(errs.length === 0, "no script errors" + (errs.length ? ": " + errs.join("; ") : ""));
  console.log(fails ? `\n${fails} FAILED` : "\nall passed");
  process.exit(fails ? 1 : 0);
})();
