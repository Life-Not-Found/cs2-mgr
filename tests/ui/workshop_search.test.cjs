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
  const results = q === "nothing" ? [] : [1, 2, 3].map(i => ({ publishedfileid: String(3121168339 + i + (p - 1) * 10), consumer_appid: 730, title: q === "1v1" ? ["1 VS 1 AIM MAP", "Aim Botz - Aim Training (CS2)", "Crosshair Generator v4"][i - 1] : (q === "surf" ? "surf_" : "") + `kz_test_${p}_${i}`, preview_url: "", short_description: "a climb", subscriptions: 1000 * i, creator: String(100 + i) }));
  const inner = { queries: [{ state: { data: { total_count: q === "nothing" ? 0 : 6, current_page: p, total_pages: 2, results,
    creator_player_link_details: [{ public_data: { steamid: "101", persona_name: "Map <b>Maker" } }, { public_data: { steamid: "102", persona_name: "Other" } }] } } }] };
  return `<html><script type="application/json" id="valve-ssr-data" nonce="n">${JSON.stringify({ route: "/workshop/browse", loaderData: [JSON.stringify(inner)] })}</script></html>`;
};
// Two people are called Mapper; only the first made CS2 maps (32, so two pages), and Steam's page about them has no titles.
const ME = "76561190000000001", made = [...Array(32)].map((_, i) => String(9000 + i));
const community = (u, req, res) => {
  const html = (t, h) => { res.writeHead(200, { "content-type": "text/html", ...h }); res.end(t); return true; };
  if (u.pathname === "/search/users/") return html("", { "set-cookie": ["sessionid=abc; Path=/", "steamCountry=x; Path=/"] });
  if (u.pathname === "/search/SearchCommunityAjax") {
    if (!/sessionid=abc/.test(req.headers.cookie || "") || u.searchParams.get("sessionid") !== "abc") return html("{}");
    const row = (l, n) => `<a class="searchPersonaName" href="http://steamcommunity.com/${l}">${n}</a>`;
    return html(JSON.stringify({ success: 1, html: u.searchParams.get("text") === "mapper" ? row("id/map-per", "Mapper &amp; Co") + row("profiles/76561190000000002", "mapper") : "" }));
  }
  const m = u.pathname.match(/^\/(id\/map-per|profiles\/\d+)\/myworkshopfiles\/$/);
  if (m) {
    if (m[1] !== "id/map-per" && m[1] !== "profiles/" + ME) return html("<html>nothing here</html>");
    const p = +u.searchParams.get("p") || 1, l = made.slice((p - 1) * 30, p * 30);
    return html(`<div>Showing ${(p - 1) * 30 + 1}-${(p - 1) * 30 + l.length} of ${made.length} entries</div>` + l.map(i => `<a data-publishedfileid="${i}"></a>`).join(""));
  }
  if (/GetPublishedFileDetails/.test(u.pathname)) {
    let b = ""; req.on("data", c => b += c).on("end", () => {
      const ids = [...new URLSearchParams(b)].filter(([k]) => k.startsWith("publishedfileids")).map(([, v]) => v);
      html(JSON.stringify({ response: { publishedfiledetails: ids.map(i => ({ publishedfileid: i, result: 1, consumer_app_id: 730, creator: ME, title: made.includes(i) ? "their_map_" + i : "", description: "[b]Hi[/b]", subscriptions: +i, time_created: 20000 - i, time_updated: 5, tags: [{ tag: "Map" }, { tag: i === "9003" ? "Wingman" : "Custom" }] })) } }));
    });
    return true;
  }
};
const fake = http.createServer((req, res) => {
  const u = new URL(req.url, "http://x");
  if (community(u, req, res)) return;
  asked.push(u);
  res.writeHead(200, { "content-type": "text/html" });
  res.end(page(u.searchParams.get("searchtext") || "", +u.searchParams.get("p") || 1));
});

const freePort = () => new Promise(r => { const s = http.createServer().listen(0, "127.0.0.1", () => { const p = s.address().port; s.close(() => r(p)); }); });

(async () => {
  await new Promise(r => fake.listen(0, "127.0.0.1", r));
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "cs2m-ws-")), port = await freePort(), BASE = `http://127.0.0.1:${port}`;
  const d = spawn(BIN, ["--data-dir", path.join(dir, "data"), "--bind", "127.0.0.1:" + port], { env: { ...process.env, CS2M_DISTRO: "arch", CS2M_NEED_GB: "0", CS2M_STEAM_COMMUNITY: `http://127.0.0.1:${fake.address().port}`, CS2M_STEAM_API: `http://127.0.0.1:${fake.address().port}` }, stdio: "ignore" });
  const done = (code) => { d.kill(); fake.close(); process.exit(code); };
  try {
    for (let i = 0; i < 50; i++) { try { await fetch(BASE + "/api/server"); break; } catch { await sleep(100); } }
    const j = await (await fetch(BASE + "/api/workshop/search?q=kz&page=1")).json();
    ok(j.items && j.items.length === 3 && j.items[0].title === "kz_test_1_1" && j.total === 6, "the API reads the browse page's results");
    const a = asked[asked.length - 1];
    ok(a.pathname === "/workshop/browse/" && a.searchParams.get("appid") === "730" && a.searchParams.getAll("requiredtags[]").join() === "Cs2,Map" && a.searchParams.get("browsesort") === "textsearch" && a.searchParams.get("search_text_target") === "1", "asks for CS2 maps with the text in their title");
    const loose = await (await fetch(BASE + "/api/workshop/search?q=1v1&sort=popular")).json(), best = await (await fetch(BASE + "/api/workshop/search?q=1v1")).json();
    ok(loose.items.map(i => i.title).join() === "1 VS 1 AIM MAP" && loose.filtered === true, "sorted by subscribers, titles without the text are left out: " + loose.items.map(i => i.title));
    ok(best.items.length === 3 && !best.filtered, "best match is Steam's own order, as it comes");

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
    ok(!$("psave").disabled && res()[0].querySelector("button").textContent === "Remove", "the gamemode has unsaved changes and the button is Remove now");
    res()[0].querySelector("button").click();
    ok($("pllist").children.length === n0 && !/kz_test_1_1/.test($("pllist").textContent) && res()[0].querySelector("button").textContent === "Add", "Remove takes it off the list again, and only that one");
    res()[0].querySelector("button").click(); ok($("pllist").children.length === n0 + 1, "and it can be added again");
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
    $("wsq").value = "1v1"; $("wsgo").click();
    await until(() => res().length === 1, 4000, "sorted 1v1");
    ok(/^CS2 maps with “1v1” in the name.*Showing 1\.$/.test($("wsnote").textContent) && $("wsmore").textContent.includes("1 shown"), "it does not give Steam's count then: " + $("wsnote").textContent);

    // by author
    pick("wssort", "relevance"); await until(() => res().length === 3, 4000, "best match again");
    pick("wsby", "author");
    ok($("wssort").value === "popular" && $("wssort").options[0].hidden && $("wsdaysl").hidden && /profile/.test($("wsq").placeholder), "searching by author offers no best match or trending");
    pick("wstag", ""); await until(() => /Type a name/.test($("wsnote").textContent) || !res().length, 4000, "nothing typed");
    $("wsq").value = "mapper"; $("wsq").dispatchEvent(new w.Event("input")); $("wsgo").click();
    await until(() => res().length === 30, 6000, "the author's maps");
    const chips = [...$("wsauth").querySelectorAll("button")];
    ok(chips.length === 1 && chips[0].textContent === "Mapper & Co (32)" && chips[0].getAttribute("aria-pressed") === "true", "only who made CS2 maps is offered: " + chips.map(c => c.textContent));
    ok(res()[0].dataset.map === "9031" && /^32 CS2 maps by Mapper & Co\. Showing 30\.$/.test($("wsnote").textContent), "their maps, most subscribed first: " + $("wsnote").textContent);
    $("wsmore").querySelector("button").click(); await until(() => res().length === 32, 4000, "the rest");
    ok(!$("wsmore").querySelector("button"), "Show more has the rest");
    pick("wssort", "new"); await until(() => res().length === 30 && res()[0].dataset.map === "9000", 4000, "newest"); ok(true, "newest first");
    pick("wstag", "Wingman"); await until(() => res().length === 1, 4000, "tag"); ok(res()[0].dataset.map === "9003", "the game mode filter works on them");
    pick("wstag", ""); await until(() => res().length === 30, 4000, "no tag");
    $("wsq").value = "https://steamcommunity.com/profiles/" + ME; $("wsq").dispatchEvent(new w.Event("input")); ok($("wsauth").hidden, "another name lets go of the author");
    $("wsgo").click(); await until(() => !$("wsauth").hidden && res().length === 30, 4000, "by link"); ok(true, "a profile link works");
    $("wsq").value = "whoever"; $("wsq").dispatchEvent(new w.Event("input")); $("wsgo").click();
    await until(() => /Found nobody called “whoever”/.test($("wsnote").textContent), 4000, "nobody"); ok(res().length === 0 && $("wsauth").hidden, "nobody by that name");
    pick("wsby", "map"); $("wsq").value = "kz"; $("wsgo").click(); await until(() => last().get("searchtext") === "kz" && res().length, 4000, "maps again");
    ok($("wssort").value === "relevance" && !$("wssort").options[0].hidden, "back to maps, sorted as before the author search");
    const card = res()[0]; card.querySelector(".by a").dispatchEvent(new w.MouseEvent("click", { bubbles: true, cancelable: true }));
    ok($("wsby").value === "author" && $("wsq").value === "Map <b>Maker" && $("wsauth").querySelector("button").textContent === "Map <b>Maker", "a click on a map's author looks at their maps");
    await until(() => /failed|No CS2/.test($("wsnote").textContent), 4000, "author looked up");
    [...$("wschips").querySelectorAll("button")].find(b => b.textContent === "kz").click(); await until(() => res().length === 3, 4000, "chip from author");
    ok($("wsby").value === "map" && $("wsauth").hidden && $("wssort").value === "relevance", "a quick pick goes back to maps");

    pick("wsrow", "8"); ok($("wsres").style.gridTemplateColumns .startsWith("repeat(8,") && w.localStorage.getItem("cs2m-wsrow") === "8", "eight maps a row, and it is remembered");
    // whole rows: the last one is filled from the next page, what is left of that waits for Show more
    const seen = () => [...res()].filter(d => !d.hidden).length, more = () => $("wsmore").querySelector("button");
    pick("wsrow", "4"); await until(() => seen() === 4, 4000, "a full row of 4");
    ok(last().get("p") === "2" && res().length === 6 && /4 of 6 shown/.test($("wsmore").textContent) && /Showing 4\.$/.test($("wsnote").textContent), "3 maps and 4 a row: one more comes from the next page: " + $("wsmore").textContent);
    const n1 = asked.length; pick("wsrow", "2"); await sleep(200); ok(seen() === 4 && asked.length === n1, "2 a row: two whole rows, nothing asked for again");
    pick("wsrow", "3"); await sleep(200); ok(seen() === 3, "3 a row: the 3 there were");
    more().click(); await until(() => seen() === 6, 4000, "the rest of the loaded page"); ok(!more() && asked.length === n1, "Show more shows what was held back, and is gone after the last map");
    $("wsgo").click(); await until(() => asked.length === n1 + 1 && seen() === 3, 4000, "searched again"); ok(!!more(), "a new search begins with whole rows again, without a second page when the first fits");
    pick("wsrow", ""); ok(!$("wsres").style.gridTemplateColumns, "Auto fits as many as there is room for");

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
