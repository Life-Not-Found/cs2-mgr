//! Turns what someone pastes into the playlist editor into maps: stock map names, Workshop IDs, Workshop links and
//! Workshop collections (expanded to their maps). Titles come from Steam's public Web API (no key needed):
//! ISteamRemoteStorage/GetCollectionDetails and GetPublishedFileDetails. CS2M_STEAM_API replaces the base URL (tests).

use serde_json::{json, Value};
use std::io::Read as _;
use std::time::Duration;

const API: &str = "https://api.steampowered.com/ISteamRemoteStorage";
const CS2_APP: u64 = 730;
const MAX_ITEMS: usize = 300;

/// A word of the pasted text, read as a map.
#[derive(Debug, PartialEq)]
enum Token {
    Stock(String),
    Id(String),
}

/// CS2's own maps in this server install (game/csgo/maps/*.vpk: de_, cs_, ar_, rush_), or the usual ones before it is installed.
pub fn stock_maps(install_dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(install_dir.join("game/csgo/maps")).into_iter().flatten().flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".vpk").map(str::to_string))
        .filter(|n| ["de_", "cs_", "ar_", "rush_"].iter().any(|p| n.starts_with(p)) && !n.ends_with("_vanity") && crate::presets::valid_map(n))
        .collect();
    if v.is_empty() {
        v = ["de_ancient", "de_ancient_night", "de_anubis", "de_cache", "de_cbble", "de_debris", "de_dust2", "de_eldorado", "de_inferno", "de_mirage", "de_nuke", "de_overpass", "de_poseidon", "de_train", "de_vertigo", "cs_italy", "cs_office", "ar_baggage", "ar_pool_day", "ar_shoots", "ar_shoots_night", "rush_001"].map(String::from).to_vec();
    }
    v.sort_by_key(|m| (!m.starts_with("de_"), !m.starts_with("cs_"), m.starts_with("rush_"), m.clone()));
    v
}

/// Words separated by whitespace or commas. Links give their `id=` value; bare digits are IDs; anything that looks like
/// a map name is a stock map. Everything else is reported back as not understood.
fn tokens(text: &str, stock: &[String]) -> (Vec<Token>, Vec<String>) {
    let mut out = Vec::new();
    let mut bad = Vec::new();
    for w in text.split(|c: char| c.is_whitespace() || c == ',').filter(|w| !w.is_empty()) {
        if let Some(i) = w.find("id=") {
            let id: String = w[i + 3..].chars().take_while(char::is_ascii_digit).collect();
            if (1..=20).contains(&id.len()) { out.push(Token::Id(id)); } else { bad.push(w.to_string()); }
        } else if w.chars().all(|c| c.is_ascii_digit()) && w.len() <= 20 {
            out.push(Token::Id(w.to_string()));
        } else if let Some(m) = stock.iter().find(|m| m.split_once('_').is_some_and(|(_, n)| n == w.to_lowercase())) {
            out.push(Token::Stock(m.clone()));   // "inferno" = de_inferno
        } else if w.contains('_') && crate::presets::valid_map(&w.to_lowercase()) {
            out.push(Token::Stock(w.to_lowercase()));
        } else {
            bad.push(w.chars().take(60).collect());
        }
    }
    (out, bad)
}

fn base() -> String {
    std::env::var("CS2M_STEAM_API").unwrap_or_else(|_| API.to_string())
}

fn post(method: &str, count_key: &str, ids: &[String]) -> Result<Value, String> {
    let url = format!("{}/{method}/v1/", base());
    let count = ids.len().to_string();
    let keys: Vec<String> = (0..ids.len()).map(|i| format!("publishedfileids[{i}]")).collect();
    let mut form: Vec<(&str, &str)> = vec![(count_key, count.as_str())];
    for (k, v) in keys.iter().zip(ids) {
        form.push((k.as_str(), v.as_str()));
    }
    let resp = crate::http::post(&url).timeout(Duration::from_secs(20)).send_form(&form).map_err(|e| format!("Steam did not answer: {e}"))?;
    let mut buf = Vec::new();
    resp.into_reader().take(8 * 1024 * 1024).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    serde_json::from_slice(&buf).map_err(|e| format!("unexpected answer from Steam: {e}"))
}

/// `{ maps: [{map, title}], notes: [..] }`. Order is kept; collections are replaced by their maps; duplicates dropped.
/// Steam being unreachable is not fatal: IDs are kept without titles and a note says so.
pub fn resolve(text: &str, stock: &[String]) -> Value {
    let (toks, bad) = tokens(text, stock);
    let mut notes: Vec<String> = bad.iter().map(|w| format!("not a map, Workshop ID or link: {w}")).collect();
    let ids: Vec<String> = toks.iter().filter_map(|t| if let Token::Id(i) = t { Some(i.clone()) } else { None }).collect();

    // Collections first: their children take the collection's place.
    let mut children: std::collections::HashMap<String, Vec<String>> = Default::default();
    let mut online = true;
    if !ids.is_empty() {
        match post("GetCollectionDetails", "collectioncount", &ids) {
            Ok(v) => {
                for c in v["response"]["collectiondetails"].as_array().into_iter().flatten() {
                    let (Some(id), Some(kids)) = (c["publishedfileid"].as_str(), c["children"].as_array()) else { continue };
                    // filetype 0 = an item; nested collections (2) are not followed.
                    let k: Vec<String> = kids.iter().filter(|k| k["filetype"].as_u64().unwrap_or(0) == 0).filter_map(|k| k["publishedfileid"].as_str().map(str::to_string)).collect();
                    notes.push(format!("collection {id}: {} maps", k.len()));
                    children.insert(id.to_string(), k);
                }
            }
            Err(e) => { online = false; notes.push(format!("{e}; Workshop IDs are added without titles")); }
        }
    }
    let mut order: Vec<Token> = Vec::new();
    for t in toks {
        match &t {
            Token::Id(i) if children.contains_key(i) => order.extend(children[i].iter().map(|c| Token::Id(c.clone()))),
            _ => order.push(t),
        }
    }
    let mut seen = std::collections::HashSet::new();
    order.retain(|t| seen.insert(match t { Token::Stock(s) | Token::Id(s) => s.clone() }));
    if order.len() > MAX_ITEMS {
        notes.push(format!("only the first {MAX_ITEMS} maps were added"));
        order.truncate(MAX_ITEMS);
    }

    let item_ids: Vec<String> = order.iter().filter_map(|t| if let Token::Id(i) = t { Some(i.clone()) } else { None }).collect();
    let mut titles: std::collections::HashMap<String, String> = Default::default();
    let mut dropped = std::collections::HashSet::new();
    if online && !item_ids.is_empty() {
        match post("GetPublishedFileDetails", "itemcount", &item_ids) {
            Ok(v) => {
                for d in v["response"]["publishedfiledetails"].as_array().into_iter().flatten() {
                    let Some(id) = d["publishedfileid"].as_str() else { continue };
                    if d["result"].as_u64() != Some(1) {
                        notes.push(format!("{id}: not found on the Workshop (removed or private)"));
                        dropped.insert(id.to_string());
                    } else if d["consumer_app_id"].as_u64().is_some_and(|a| a != CS2_APP) {
                        notes.push(format!("{id}: not a CS2 Workshop item"));
                        dropped.insert(id.to_string());
                    } else {
                        let t: String = d["title"].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(100).collect();
                        titles.insert(id.to_string(), t);
                    }
                }
            }
            Err(e) => notes.push(format!("{e}; Workshop IDs are added without titles")),
        }
    }
    let maps: Vec<Value> = order
        .into_iter()
        .filter_map(|t| match t {
            Token::Stock(s) => Some(json!({ "map": s, "title": "" })),
            Token::Id(i) if dropped.contains(&i) => None,
            Token::Id(i) => Some(json!({ "map": i, "title": titles.get(&i).cloned().unwrap_or_default() })),
        })
        .collect();
    json!({ "maps": maps, "notes": notes })
}

// ------------------------------------------------------------------ details

/// Title and thumbnail of Workshop items, for map lists: `{ "<id>": {title, preview} }`. Kept in memory for the
/// manager's lifetime (titles and pictures rarely change); Steam being unreachable leaves those IDs out.
pub fn details(ids: &[String]) -> Value {
    let (ids, names): (Vec<String>, Vec<String>) = ids.iter().cloned().partition(|i| i.chars().all(|c| c.is_ascii_digit()));
    static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, Value>>> = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let missing: Vec<String> = {
        let c = cache.lock().unwrap();
        let mut m: Vec<String> = ids.iter().filter(|i| !c.contains_key(*i)).cloned().collect();
        m.dedup();
        m
    };
    if !missing.is_empty() {
        if let Ok(v) = post("GetPublishedFileDetails", "itemcount", &missing) {
            let mut c = cache.lock().unwrap();
            for d in v["response"]["publishedfiledetails"].as_array().into_iter().flatten() {
                let Some(id) = d["publishedfileid"].as_str() else { continue };
                let s = |k: &str| d[k].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(300).collect::<String>();
                c.insert(id.to_string(), json!({ "title": s("title"), "preview": picture(s("preview_url")) }));
            }
        }
    }
    let c = cache.lock().unwrap();
    let mut out: serde_json::Map<String, Value> = ids.iter().filter_map(|i| c.get(i).map(|v| (i.clone(), v.clone()))).collect();
    out.extend(names.into_iter().filter_map(|n| stock_picture(&n).map(|p| (n, json!({ "title": "", "preview": p })))));
    Value::Object(out)
}

/// CS2's own maps with a picture in docs/maps (192 x 108, cut from ui/maps.jpg). Players' games load a map's picture
/// from the web while maps are picked, and cannot reach the manager: these come from the project's public repository.
const STOCK_PICTURES: [&str; 21] = [
    "de_dust2", "de_inferno", "de_mirage", "de_nuke", "de_ancient", "de_anubis", "de_overpass", "de_train", "de_vertigo", "de_cache", "de_cbble",
    "de_debris", "de_eldorado", "de_poseidon", "de_ancient_night", "cs_italy", "cs_office", "ar_baggage", "ar_pool_day", "ar_shoots", "ar_shoots_night",
];

fn stock_picture(map: &str) -> Option<String> {
    let repo = env!("CARGO_PKG_REPOSITORY").strip_prefix("https://github.com/")?;
    STOCK_PICTURES.contains(&map).then(|| format!("https://raw.githubusercontent.com/{repo}/main/docs/maps/{map}.jpg"))
}

/// Only Steam's own image hosts, so a crafted answer cannot point the UI elsewhere.
fn picture(url: String) -> String {
    if url.starts_with("https://") && (url.contains(".steamusercontent.com/") || url.contains(".steamstatic.com/") || url.contains("steamuserimages")) { url } else { String::new() }
}

// ------------------------------------------------------------------ search

const COMMUNITY: &str = "https://steamcommunity.com";

/// Searches CS2 Workshop maps by text (empty: trending). Steam's Web API search (QueryFiles) needs an API key, so this
/// reads the Workshop's own browse page, which carries its results as JSON in `<script id="valve-ssr-data">`.
/// Only items tagged both Cs2 and Map (CS:GO-era maps do not load in CS2). CS2M_STEAM_COMMUNITY replaces the site (tests).
/// `sort`: relevance (text only), trend (with `days`: 1 to 365, or -1 all time), popular, new, updated. `tag`: one of
/// the Workshop's game mode tags for CS2 maps (checked 2026-12-18: Classic, Deathmatch, Wingman, Armsrace, Custom).
/// `{ items: [{map, title, author, authorId, preview, subs, desc, updated}], total, page, pages }`.
pub const TAGS: [&str; 5] = ["Classic", "Deathmatch", "Wingman", "Armsrace", "Custom"];

/// A text is looked for in titles. Sorted, Steam does not say how well a title fits and reads "1v1" as any 1 and v ("v4",
/// "1Taps"), so there titles without one of the words are left out (`filtered`: `total` still counts them).
pub fn search(text: &str, page: u32, sort: &str, days: i32, tag: &str) -> Result<Value, String> {
    let mut v = browse(text, page, sort, days, tag, true)?;
    let whole = plain_word(text);
    let versus = whole.split_once('v').is_some_and(|(a, b)| [a, b].iter().all(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())));
    let words: Vec<String> = if versus { vec![whole] } else { text.split_whitespace().map(plain_word).filter(|w| !w.is_empty()).collect() };   // "1 vs 1" is one word
    if sort != "relevance" && !words.is_empty() {
        let items = v["items"].as_array_mut().ok_or("no results")?;
        let all = items.len();
        items.retain(|i| { let t = plain_word(i["title"].as_str().unwrap_or("")); words.iter().any(|w| t.contains(w.as_str())) });
        v["filtered"] = json!(all > v["items"].as_array().map_or(0, Vec::len));
    }
    Ok(v)
}

/// Letters and digits in lower case, without a plural s; 1vs1, 1x1 and 1on1 are 1v1.
fn plain_word(s: &str) -> String {
    let t: String = s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
    let mut out = String::new();
    let mut rest = t.as_str();
    while let Some(c) = rest.chars().next() {
        let after_digit = out.ends_with(|c: char| c.is_ascii_digit());
        let versus = ["vs", "on", "x"].iter().find(|v| after_digit && rest.strip_prefix(**v).is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit())));
        match versus {
            Some(v) => { out.push('v'); rest = &rest[v.len()..]; }
            None => { out.push(c); rest = &rest[c.len_utf8()..]; }
        }
    }
    if out.len() > 3 && out.ends_with('s') { out.pop(); }
    out
}

fn browse(text: &str, page: u32, sort: &str, days: i32, tag: &str, titles: bool) -> Result<Value, String> {
    let page = page.clamp(1, 100).to_string();
    let text: String = text.trim().chars().take(100).collect();
    let mut req = community("workshop/browse/")
        .query("appid", "730")
        .query("requiredtags[]", "Cs2")
        .query("requiredtags[]", "Map")
        .query("section", "readytouseitems")
        .query("p", &page);
    if let Some(t) = TAGS.iter().find(|t| **t == tag) {
        req = req.query("requiredtags[]", t);
    }
    if !text.is_empty() {
        req = req.query("searchtext", &text);
        if titles {
            req = req.query("search_text_target", "1");
        }
    }
    let days = if days == -1 { -1 } else { days.clamp(1, 365) }.to_string();
    req = match (sort, text.is_empty()) {
        ("popular", _) => req.query("browsesort", "totaluniquesubscribers"),
        ("new", _) => req.query("browsesort", "mostrecent"),
        ("updated", _) => req.query("browsesort", "lastupdated"),
        ("trend", _) | (_, true) => req.query("browsesort", "trend").query("days", &days),
        _ => req.query("browsesort", "textsearch"),
    };
    parse_browse(&body(req)?).ok_or_else(|| "the Steam Workshop page changed: no search results found in it".to_string())
}

fn community(path: &str) -> ureq::Request {
    let base = std::env::var("CS2M_STEAM_COMMUNITY").unwrap_or_else(|_| COMMUNITY.to_string());
    crate::http::get(&format!("{base}/{path}")).timeout(Duration::from_secs(20)).set("User-Agent", "Mozilla/5.0 (cs2-mgr)")
}

fn body(req: ureq::Request) -> Result<String, String> {
    let resp = req.call().map_err(|e| match e {
        ureq::Error::Status(429, _) => "Steam wants fewer requests from here for now. Try again in a few minutes.".to_string(),
        e => format!("the Steam Workshop did not answer: {e}"),
    })?;
    let mut bytes = Vec::new();
    resp.into_reader().take(16 * 1024 * 1024).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

// ------------------------------------------------------------------ authors

const PER_PAGE: usize = 30;

/// People on Steam with that name who made CS2 maps: `{ authors: [{id, name, maps}] }`, the exact name first, then most
/// maps. Steam has no such search (the Workshop's looks at titles and descriptions only), so names come from its people
/// search and from the makers of maps that mention the text; who has no CS2 map is left out. A profile link, SteamID or
/// custom profile address works too, for names many people have.
pub fn authors(text: &str) -> Result<Value, String> {
    let text: String = text.trim().chars().take(100).collect();
    let low = text.to_lowercase();
    if text.is_empty() {
        return Ok(json!({ "authors": [] }));
    }
    // Each name costs Steam a dozen requests or two, and it stops answering who asks too much: answers are kept a while.
    type Kept = std::collections::HashMap<String, (std::time::Instant, Value)>;
    static KEPT: std::sync::OnceLock<std::sync::Mutex<Kept>> = std::sync::OnceLock::new();
    let kept = KEPT.get_or_init(Default::default);
    if let Some(k) = kept.lock().unwrap().get(&low).filter(|k| k.0.elapsed() < Duration::from_secs(900)) {
        return Ok(k.1.clone());
    }
    let (link, own) = match profile_path(&text) {
        Some(p) => (true, Some(p)),
        None => (false, vanity(&text).map(|v| format!("id/{v}"))),
    };
    let mut found: Vec<(String, Option<String>)> = own.into_iter().map(|p| (p, None)).collect();
    if !link {
        let (people, makers) = std::thread::scope(|s| {
            let people = s.spawn(|| people(&text));
            let makers = browse(&text, 1, "relevance", 90, "", false);
            (people.join().unwrap_or_else(|_| Err("the search for people failed".into())), makers)
        });
        if let (Err(e), Err(_)) = (&people, &makers) {
            return Err(e.clone());
        }
        let makers = makers.unwrap_or_default();
        let mut more: Vec<(String, String)> = makers["items"].as_array().into_iter().flatten()
            .filter_map(|i| Some((format!("profiles/{}", i["authorId"].as_str().filter(|i| steam_id(i))?), i["author"].as_str()?.to_string())))
            .chain(people.unwrap_or_default())
            .filter(|(_, n)| n.to_lowercase().contains(&low))
            .collect();
        more.sort_by_key(|(_, n)| n.to_lowercase() != low);
        for (p, n) in more {
            if found.len() < 10 && !found.iter().any(|f| f.0 == p) {
                found.push((p, Some(n)));
            }
        }
    }
    // How many maps each has, and their SteamID out of one of them.
    let mut out: Vec<(String, String, usize)> = Vec::new();
    let mut failed = None;
    for part in found.chunks(8) {
        let got: Vec<Result<Option<(String, String, usize)>, String>> = std::thread::scope(|s| {
            let runs: Vec<_> = part.iter().map(|(path, name)| s.spawn(move || {
                let (maps, ids) = made(path, 1)?;
                let Some(first) = ids.first() else { return Ok(None) };
                let v = post("GetPublishedFileDetails", "itemcount", std::slice::from_ref(first))?;
                let Some(id) = v["response"]["publishedfiledetails"][0]["creator"].as_str().filter(|i| steam_id(i)) else { return Ok(None) };
                let name = match name {
                    Some(n) => n.clone(),
                    None => body(community(path).query("xml", "1")).ok().and_then(|x| between(&x, "<steamID><![CDATA[", "]]>").map(clean)).unwrap_or_else(|| id.to_string()),
                };
                Ok(Some((id.to_string(), name, maps)))
            })).collect();
            runs.into_iter().map(|r| r.join().unwrap_or_else(|_| Err("a lookup failed".into()))).collect()
        });
        for r in got {
            match r {
                Ok(Some(a)) if !out.iter().any(|o| o.0 == a.0) => out.push(a),
                Ok(_) => {}
                Err(e) => failed = Some(e),
            }
        }
    }
    if let (true, Some(e)) = (out.is_empty(), &failed) {
        return Err(e.clone());
    }
    out.sort_by_key(|(_, n, maps)| (n.to_lowercase() != low, std::cmp::Reverse(*maps)));
    let v = json!({ "authors": out.iter().map(|(id, name, maps)| json!({ "id": id, "name": name, "maps": maps })).collect::<Vec<_>>() });
    if failed.is_none() {
        let mut k = kept.lock().unwrap();
        k.retain(|_, v| v.0.elapsed() < Duration::from_secs(900));
        k.insert(low, (std::time::Instant::now(), v.clone()));
    }
    Ok(v)
}

/// One author's CS2 maps, in the shape of `search`. Their Workshop page has no order to choose, so all are read (at most
/// 300, kept for five minutes) and sorted here: new, updated, else most subscribed.
pub fn by_author(id: &str, page: u32, sort: &str, tag: &str) -> Result<Value, String> {
    type Kept = std::collections::HashMap<String, (std::time::Instant, Vec<Value>)>;
    static KEPT: std::sync::OnceLock<std::sync::Mutex<Kept>> = std::sync::OnceLock::new();
    if !steam_id(id) {
        return Err("not a SteamID".into());
    }
    let kept = KEPT.get_or_init(Default::default);
    let have = kept.lock().unwrap().get(id).filter(|k| k.0.elapsed() < Duration::from_secs(300)).map(|k| k.1.clone());
    let mut items = match have {
        Some(i) => i,
        None => {
            let i = all_by(id)?;
            let mut k = kept.lock().unwrap();
            k.retain(|_, v| v.0.elapsed() < Duration::from_secs(300));
            k.insert(id.to_string(), (std::time::Instant::now(), i.clone()));
            i
        }
    };
    if TAGS.contains(&tag) {
        items.retain(|i| i["tags"].as_array().is_some_and(|t| t.iter().any(|t| t == tag)));
    }
    let by = match sort { "new" => "created", "updated" => "updated", _ => "subs" };
    items.sort_by_key(|i| std::cmp::Reverse(i[by].as_u64().unwrap_or(0)));
    let (total, page) = (items.len(), page.clamp(1, 100) as usize);
    let shown: Vec<Value> = items.into_iter().skip((page - 1) * PER_PAGE).take(PER_PAGE).collect();
    Ok(json!({ "items": shown, "total": total, "page": page, "pages": total.div_ceil(PER_PAGE).max(1) }))
}

fn all_by(id: &str) -> Result<Vec<Value>, String> {
    let path = format!("profiles/{id}");
    let (total, mut ids) = made(&path, 1)?;
    let pages = total.div_ceil(PER_PAGE).min(10);
    let rest: Vec<Result<(usize, Vec<String>), String>> = std::thread::scope(|s| {
        let runs: Vec<_> = (2..=pages).map(|p| { let path = &path; s.spawn(move || made(path, p)) }).collect();
        runs.into_iter().map(|r| r.join().unwrap_or_else(|_| Err("a page failed".into()))).collect()
    });
    for r in rest {
        ids.extend(r?.1);
    }
    let mut seen = std::collections::HashSet::new();
    ids.retain(|i| seen.insert(i.clone()));
    let mut out = Vec::new();
    for part in ids.chunks(100) {
        let v = post("GetPublishedFileDetails", "itemcount", part)?;
        for d in v["response"]["publishedfiledetails"].as_array().into_iter().flatten() {
            if d["result"].as_u64() != Some(1) || d["consumer_app_id"].as_u64() != Some(CS2_APP) {
                continue;
            }
            let s = |k: &str| d[k].as_str().unwrap_or("").to_string();
            let n = |k: &str| d[k].as_u64().unwrap_or(0);
            out.push(json!({
                "map": s("publishedfileid"), "title": clean(&s("title")), "author": null, "authorId": id, "preview": picture(s("preview_url")),
                "desc": plain(&s("description")), "subs": n("subscriptions"), "updated": n("time_updated"), "created": n("time_created"),
                "tags": d["tags"].as_array().into_iter().flatten().filter_map(|t| t["tag"].as_str()).collect::<Vec<_>>(),
            }));
        }
    }
    Ok(out)
}

/// A page of someone's CS2 maps on the Workshop: how many there are, and the IDs on this page.
fn made(path: &str, page: usize) -> Result<(usize, Vec<String>), String> {
    let html = body(community(&format!("{path}/myworkshopfiles/"))
        .query("appid", "730").query("requiredtags[]", "Cs2").query("requiredtags[]", "Map")
        .query("numperpage", &PER_PAGE.to_string()).query("p", &page.to_string()).query("l", "english"))?;
    Ok(parse_made(&html))
}

fn parse_made(html: &str) -> (usize, Vec<String>) {
    let mut ids: Vec<String> = Vec::new();
    for part in html.split("data-publishedfileid=\"").skip(1) {
        let id: String = part.chars().take_while(char::is_ascii_digit).collect();
        if (1..=20).contains(&id.len()) && !ids.contains(&id) {
            ids.push(id);
        }
    }
    // "Showing 1-30 of 1,234 entries"
    let total = between(html, "Showing ", " entries").and_then(|t| t.rsplit(' ').next()?.replace(',', "").parse().ok()).unwrap_or(0);
    (if ids.is_empty() { 0 } else { ids.len().max(total) }, ids)
}

/// Steam's search for people, as (profile path, name). It wants the session cookie any visitor gets.
fn people(text: &str) -> Result<Vec<(String, String)>, String> {
    let resp = community("search/users/").call().map_err(|e| format!("Steam did not answer: {e}"))?;
    let cookies: Vec<String> = resp.all("set-cookie").iter().filter_map(|c| c.split(';').next()).map(str::to_string).collect();
    let session = cookies.iter().find_map(|c| c.strip_prefix("sessionid=")).ok_or("Steam gave no session to search people with")?;
    let answer = body(community("search/SearchCommunityAjax").set("Cookie", &cookies.join("; "))
        .query("text", text).query("filter", "users").query("sessionid", session).query("steamid_user", "false").query("page", "1"))?;
    let v: Value = serde_json::from_str(&answer).map_err(|e| format!("unexpected answer from Steam: {e}"))?;
    Ok(parse_people(v["html"].as_str().unwrap_or("")))
}

fn parse_people(html: &str) -> Vec<(String, String)> {
    html.split("class=\"searchPersonaName\"").skip(1)
        .filter_map(|p| Some((profile_path(between(p, "href=\"", "\"")?)?, clean(&unescape(between(p, ">", "<")?)))))
        .collect()
}

/// `profiles/<SteamID>` or `id/<custom address>` out of a profile link or a bare SteamID.
fn profile_path(text: &str) -> Option<String> {
    if steam_id(text) {
        return Some(format!("profiles/{text}"));
    }
    let rest = &text[text.find("steamcommunity.com/")? + "steamcommunity.com/".len()..];
    let mut parts = rest.split(['/', '?', '#']);
    match (parts.next()?, parts.next()?) {
        ("profiles", id) if steam_id(id) => Some(format!("profiles/{id}")),
        ("id", v) => vanity(v).map(|v| format!("id/{v}")),
        _ => None,
    }
}

fn steam_id(s: &str) -> bool {
    s.len() == 17 && s.starts_with("7656") && s.bytes().all(|b| b.is_ascii_digit())
}

fn vanity(s: &str) -> Option<&str> {
    ((2..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')).then_some(s)
}

fn between<'a>(s: &'a str, a: &str, b: &str) -> Option<&'a str> {
    let s = &s[s.find(a)? + a.len()..];
    Some(&s[..s.find(b)?])
}

fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(100).collect::<String>().trim().to_string()
}

fn unescape(s: &str) -> String {
    [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#039;", "'"), ("&#39;", "'"), ("&amp;", "&")].iter().fold(s.to_string(), |s, (a, b)| s.replace(a, b))
}

/// The start of a Workshop description without its [b]markup[/b].
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in s.chars().take(2000) {
        match c {
            '[' => tag = true,
            ']' if tag => tag = false,
            _ if tag => {}
            c => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(240).collect()
}

fn parse_browse(html: &str) -> Option<Value> {
    let i = html.find("id=\"valve-ssr-data\"")?;
    let start = i + html[i..].find('>')? + 1;
    let end = start + html[start..].find("</script>")?;
    let data: Value = serde_json::from_str(&html[start..end]).ok()?;
    find_results(&data, 0)
}

/// The object with `results` (Workshop items) and `total_count`, anywhere in the data; JSON inside strings included.
fn find_results(v: &Value, depth: u32) -> Option<Value> {
    if depth > 40 {
        return None;
    }
    match v {
        Value::Object(o) => {
            if let (Some(Value::Array(rs)), Some(total)) = (o.get("results"), o.get("total_count")) {
                if rs.iter().all(|r| r.get("publishedfileid").is_some()) {
                    let authors: std::collections::HashMap<&str, String> = o
                        .get("creator_player_link_details")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|p| {
                            let p = &p["public_data"];
                            Some((p["steamid"].as_str()?, p["persona_name"].as_str()?.chars().filter(|c| !c.is_control()).take(64).collect()))
                        })
                        .collect();
                    let items: Vec<Value> = rs
                        .iter()
                        .filter(|r| r.get("consumer_appid").and_then(Value::as_u64).map_or(true, |a| a == CS2_APP))
                        .map(|r| {
                            let s = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                            let by = s("creator");
                            json!({
                                "author": authors.get(by.as_str()), "authorId": by,
                                "map": s("publishedfileid"), "title": s("title"), "preview": s("preview_url"),
                                "desc": s("short_description").chars().take(240).collect::<String>(),
                                "subs": r.get("subscriptions").and_then(Value::as_u64).unwrap_or(0),
                                "updated": r.get("time_updated").and_then(Value::as_u64).unwrap_or(0),
                            })
                        })
                        .collect();
                    return Some(json!({ "items": items, "total": total, "page": o.get("current_page").cloned().unwrap_or(json!(1)), "pages": o.get("total_pages").cloned().unwrap_or(json!(1)) }));
                }
            }
            o.values().find_map(|x| find_results(x, depth + 1))
        }
        Value::Array(a) => a.iter().find_map(|x| find_results(x, depth + 1)),
        Value::String(s) if s.starts_with('{') || s.starts_with('[') => serde_json::from_str::<Value>(s).ok().and_then(|x| find_results(&x, depth + 1)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_maps_have_their_pictures() {
        for m in STOCK_PICTURES {
            assert!(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../docs/maps/{m}.jpg")).is_file(), "docs/maps/{m}.jpg");
        }
        let d = details(&["de_inferno".into(), "de_unknown".into()]);
        assert!(d["de_inferno"]["preview"].as_str().unwrap().ends_with("/main/docs/maps/de_inferno.jpg"));
        assert!(d.get("de_unknown").is_none());
    }

    #[test]
    fn reads_the_browse_page() {
        let inner = json!({ "queries": [{ "state": { "data": { "total_count": 889, "current_page": 1, "total_pages": 30,
            "creator_player_link_details": [{ "public_data": { "steamid": "100", "persona_name": "Some Mapper" } }], "results": [
            { "publishedfileid": "3121168339", "creator": "100", "consumer_appid": 730, "title": "kz_grotto", "preview_url": "https://x/p.jpg", "short_description": "KZ but in a GROTTO!", "subscriptions": 325258, "time_updated": 1767744736 },
            { "publishedfileid": "1", "consumer_appid": 440, "title": "other game" } ] } } }] });
        let page = format!("<html><script type=\"application/json\" id=\"valve-ssr-data\" nonce=\"x\">{}</script>", json!({ "route": "/workshop/browse", "loaderData": [inner.to_string()] }));
        let r = parse_browse(&page).unwrap();
        assert_eq!(r["total"], 889);
        assert_eq!(r["items"].as_array().unwrap().len(), 1);
        assert_eq!(r["items"][0]["map"], "3121168339");
        assert_eq!(r["items"][0]["subs"], 325258);
        assert_eq!((&r["items"][0]["author"], &r["items"][0]["authorId"]), (&json!("Some Mapper"), &json!("100")));
        assert!(parse_browse("<html>nothing</html>").is_none());
    }

    #[test]
    fn titles_are_compared_loosely() {
        for t in ["1 VS 1 AIM MAP", "duels_mirage_1x1", "aim_crashz_dust_1on1", "Aim_map1v1cfg", "1V1"] {
            assert!(plain_word(t).contains(&plain_word("1v1")), "{t}");
        }
        for t in ["Aim Botz - Aim Training (CS2)", "Crosshair Generator v4", "prac_test1", "Reflex-Spray-1Taps", "x"] {
            assert!(!plain_word(t).contains(&plain_word("1v1")), "{t}");
        }
        assert!(plain_word("PWUC RETAKE").contains(&plain_word("retakes")) && plain_word("Полярная арена").contains(&plain_word("Арена")));
    }

    #[test]
    fn reads_an_authors_page_and_the_people_search() {
        let item = |i: u32| format!("<a class=\"ugc\" data-publishedfileid=\"{i}\"></a><div data-publishedfileid=\"{i}\">");
        assert_eq!(parse_made(&format!("Showing 1-2 of 1,253 entries {}{}", item(11), item(12))), (1253, vec!["11".into(), "12".into()]));
        assert_eq!(parse_made("<html>This profile is private.</html>"), (0, vec![]));
        let html = "<a class=\"searchPersonaName\" href=\"https://steamcommunity.com/id/some-one\">A &amp; B</a><br /><a class=\"searchPersonaName\" href=\"https://steamcommunity.com/profiles/76561190000000001\">&lt;C&gt;</a>";
        assert_eq!(parse_people(html), vec![("id/some-one".to_string(), "A & B".to_string()), ("profiles/76561190000000001".to_string(), "<C>".to_string())]);
        assert_eq!(profile_path("https://steamcommunity.com/id/some-one/myworkshopfiles/?appid=730").as_deref(), Some("id/some-one"));
        assert_eq!(profile_path("76561190000000001").as_deref(), Some("profiles/76561190000000001"));
        assert!(profile_path("some name").is_none() && profile_path("https://steamcommunity.com/id/../x").is_none() && profile_path("https://steamcommunity.com/app/730").is_none());
        assert_eq!(plain("[h1]Hi[/h1]\r\n\r\nA [b]map[/b]"), "Hi A map");
    }

    #[test]
    fn reads_names_ids_and_links() {
        let (t, bad) = tokens("de_mirage, 3070321829\nhttps://steamcommunity.com/sharedfiles/filedetails/?id=123&searchtext= ??? De_Nuke", &stock_maps(std::path::Path::new("/nonexistent")));
        assert_eq!(t, vec![Token::Stock("de_mirage".into()), Token::Id("3070321829".into()), Token::Id("123".into()), Token::Stock("de_nuke".into())]);
        assert_eq!(bad, vec!["???".to_string()]);
    }
}
