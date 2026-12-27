// Workshop browser for a gamemode's map playlist: the daemon reads the Workshop browse page (here a fake one), the panel
// shows the maps and Add puts one on the playlist.
// usage: node workshop_search.test.cjs <daemon binary>   (starts its own daemon and fake Workshop; needs jsdom)
const [BIN] = process.argv.slice(2);
const http = require("http"), os = require("os"), fs = require("fs"), path = require("path"), { spawn } = require("child_process");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let fails = 0; const ok = (c, m) => { console.log((c ? "ok   " : "FAIL ") + m); if (!c) fails++; };
class ES { constructor() {} addEventListener() {} close() {} }

const asked = [];
const page = (q, p) => {
  const results = q === "nothing" ? [] : [1, 2, 3].map(i => ({ publishedfileid: String(3121168339 + i + (p - 1) * 10), consumer_appid: 730, title: `kz_test_${p}_${i}`, preview_url: "", short_description: "a climb", subscriptions: 1000 * i, creator: String(100 + i) }));
  const inner = { queries: [{ state: { data: { total_count: q === "nothing" ? 0 : 6, current_page: p, total_pages: 2, results,
    creator_player_link_details: [{ public_data: { steamid: "101", persona_name: "Map <b>Maker" } }, { public_data: { steamid: "102", persona_name: "Other" } }] } } }] };
  return `<html><script type="application/json" id="valve-ssr-data" nonce="n">${JSON.stringify({ route: "/workshop/browse", loaderData: [JSON.stringify(inner)] })}</script></html>`;
};
const fake = http.createServer((req, res) => {
  const u = new URL(req.url, "http://x");
  asked.push(u);
  res.writeHead(200, { "content-type": "text/html" });
  res.end(page(u.searchParams.get("searchtext") || "", +u.searchParams.get("p") || 1));
});

const freePort = () => new Promise(r => { const s = http.createServer().listen(0, "127.0.0.1", () => { const p = s.address().port; s.close(() => r(p)); }); });

(async () => {
  await new Promise(r => fake.listen(0, "127.0.0.1", r));
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "cs2m-ws-")), port = await freePort(), BASE = `http://127.0.0.1:${port}`;
  const d = spawn(BIN, ["--data-dir", path.join(dir, "data"), "--bind", "127.0.0.1:" + port], { env: { ...process.env, CS2M_DISTRO: "arch", CS2M_NEED_GB: "0", CS2M_STEAM_COMMUNITY: `http://127.0.0.1:${fake.address().port}` }, stdio: "ignore" });
  const done = (code) => { d.kill(); fake.close(); process.exit(code); };
  try {
    for (let i = 0; i < 50; i++) { try { await fetch(BASE + "/api/server"); break; } catch { await sleep(100); } }
    const j = await (await fetch(BASE + "/api/workshop/search?q=kz&page=1")).json();
    ok(j.items && j.items.length === 3 && j.items[0].title === "kz_test_1_1" && j.total === 6, "the API reads the browse page's results");
    const a = asked[asked.length - 1];
    ok(a.pathname === "/workshop/browse/" && a.searchParams.get("appid") === "730" && a.searchParams.getAll("requiredtags[]").join() === "Cs2,Map" && a.searchParams.get("browsesort") === "textsearch", "asks for CS2 maps by text");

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
    await until(() => !$("srvbtn").hidden, 6000, "manager detected");
    $("srvbtn").click();
    await until(() => [...$("presets").children].some(b => b.textContent.includes("KZ")), 4000, "presets");
    [...$("presets").children].find(b => b.textContent.includes("KZ")).click();
    await until(() => $("ptitle").textContent.includes("KZ"), 3000, "KZ preset selected");
    ok(/kz_grotto/.test($("pllist").textContent), "the KZ preset starts with kz_grotto");

    const res = () => $("wsres").querySelectorAll(".it"), last = () => asked[asked.length - 1].searchParams;
    ok($("plws").textContent.includes("Browse the Workshop"), "the playlist has a Browse the Workshop button");
    $("plws").click();
    await until(() => res().length === 3, 4000, "trending results");
    const by = [...res()].map(d => d.querySelector(".by")), link = by[0] && by[0].querySelector("a");
    ok(by[0] && by[0].textContent === "by Map <b>Maker" && by[1].textContent === "by Other" && !by[2], "each map says who made it, when Steam names them");
    ok(link.href === "https://steamcommunity.com/profiles/101/myworkshopfiles/?appid=730" && link.target === "_blank", "the name leads to their other CS2 items");
    ok(!$("wsdlg").hidden && $("wsfor").textContent.includes("KZ"), "it opens the Workshop panel for this gamemode's maps");
    ok(last().get("browsesort") === "trend" && last().get("days") === "90" && !$("wsdaysl").hidden, "with an empty search it shows maps trending over 3 months");
    $("wsq").value = "kz"; $("wsq").dispatchEvent(new w.KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await until(() => last().get("searchtext") === "kz" && last().get("browsesort") === "textsearch", 4000, "search results");
    ok($("wsdaysl").hidden && res().length === 3, "a text search sorts by best match");
    const n0 = $("pllist").children.length;
    res()[0].querySelector("button").click();
    ok($("pllist").children.length === n0 + 1 && /kz_test_1_1/.test($("pllist").textContent), "Add puts the map on the playlist");
    ok(!$("psave").disabled && res()[0].querySelector("button").textContent === "Added", "the gamemode has unsaved changes and the card says Added");
    res()[0].querySelector("button").click();
    ok($("pllist").children.length === n0 + 1, "adding it again does nothing");
    ok($("wsres").lastElementChild === $("wsmore") && /3 of \d/.test($("wsmore").textContent), "Show more is the last item of the list, with how many are shown: " + $("wsmore").textContent);
    [...$("wsmore").querySelectorAll("button")].find(b => b.textContent === "Show more").click();
    await until(() => res().length === 6, 4000, "page 2");
    ok(last().get("p") === "2" && !$("wsmore").querySelector("button"), "Show more loads the next page, and goes away on the last");
    ok($("wsres").lastElementChild === $("wsmore") && [...$("wsres").children].indexOf(res()[5]) < [...$("wsres").children].indexOf($("wsmore")), "the new maps come before it, at the end of the list");
    const pick = (id, v) => { $(id).value = v; $(id).dispatchEvent(new w.Event("change", { bubbles: true })); };
    pick("wssort", "popular"); await until(() => last().get("browsesort") === "totaluniquesubscribers", 4000, "sort");
    ok(last().get("searchtext") === "kz" && res().length === 3, "Most subscribed re-sorts the same search from page 1");
    pick("wstag", "Wingman"); await until(() => last().getAll("requiredtags[]").includes("Wingman"), 4000, "tag");
    ok(last().getAll("requiredtags[]").join() === "Cs2,Map,Wingman", "the game mode filter adds its tag");
    [...$("wschips").querySelectorAll("button")].find(b => b.textContent === "surf").click();
    await until(() => last().get("searchtext") === "surf", 4000, "chip");
    ok($("wsq").value === "surf", "quick picks search for that kind of map");
    $("wsq").value = "nothing"; $("wsgo").click();
    await until(() => /No CS2 maps/.test($("wsnote").textContent), 4000, "empty search");
    ok(res().length === 0, "no results clears the list");
    w.document.dispatchEvent(new w.KeyboardEvent("keydown", { key: "Escape" }));
    ok($("wsdlg").hidden, "Escape closes the panel");
    ok(errs.length === 0, "no page errors " + errs.join("; "));
    console.log(fails ? `\n${fails} failed` : "\nall passed");
    done(fails ? 1 : 0);
  } catch (e) { console.log("FAIL " + e.stack); done(1); }
})();
