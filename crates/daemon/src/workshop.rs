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

/// CS2's own maps in this server install (game/csgo/maps/*.vpk: de_, cs_, ar_), or the usual ones before it is installed.
pub fn stock_maps(install_dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(install_dir.join("game/csgo/maps")).into_iter().flatten().flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".vpk").map(str::to_string))
        .filter(|n| ["de_", "cs_", "ar_"].iter().any(|p| n.starts_with(p)) && !n.ends_with("_vanity") && crate::presets::valid_map(n))
        .collect();
    if v.is_empty() {
        v = ["de_ancient", "de_ancient_night", "de_anubis", "de_cache", "de_cbble", "de_debris", "de_dust2", "de_eldorado", "de_inferno", "de_mirage", "de_nuke", "de_overpass", "de_poseidon", "de_train", "de_vertigo", "cs_italy", "cs_office", "ar_baggage", "ar_pool_day", "ar_shoots", "ar_shoots_night"].map(String::from).to_vec();
    }
    v.sort_by_key(|m| (!m.starts_with("de_"), !m.starts_with("cs_"), m.clone()));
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
                let preview = s("preview_url");
                // Only Steam's own image hosts, so a crafted answer cannot point the UI elsewhere.
                let preview = if preview.starts_with("https://") && (preview.contains(".steamusercontent.com/") || preview.contains(".steamstatic.com/") || preview.contains("steamuserimages")) { preview } else { String::new() };
                c.insert(id.to_string(), json!({ "title": s("title"), "preview": preview }));
            }
        }
    }
    let c = cache.lock().unwrap();
    Value::Object(ids.iter().filter_map(|i| c.get(i).map(|v| (i.clone(), v.clone()))).collect())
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

pub fn search(text: &str, page: u32, sort: &str, days: i32, tag: &str) -> Result<Value, String> {
    let base = std::env::var("CS2M_STEAM_COMMUNITY").unwrap_or_else(|_| COMMUNITY.to_string());
    let page = page.clamp(1, 100).to_string();
    let text: String = text.trim().chars().take(100).collect();
    let mut req = crate::http::get(&format!("{base}/workshop/browse/"))
        .timeout(Duration::from_secs(20))
        .set("User-Agent", "Mozilla/5.0 (cs2-mgr)")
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
    }
    let days = if days == -1 { -1 } else { days.clamp(1, 365) }.to_string();
    req = match (sort, text.is_empty()) {
        ("popular", _) => req.query("browsesort", "totaluniquesubscribers"),
        ("new", _) => req.query("browsesort", "mostrecent"),
        ("updated", _) => req.query("browsesort", "lastupdated"),
        ("trend", _) | (_, true) => req.query("browsesort", "trend").query("days", &days),
        _ => req.query("browsesort", "textsearch"),
    };
    let resp = req.call().map_err(|e| format!("Steam Workshop did not answer: {e}"))?;
    let mut html = String::new();
    resp.into_reader().take(16 * 1024 * 1024).read_to_string(&mut html).map_err(|e| e.to_string())?;
    parse_browse(&html).ok_or_else(|| "the Steam Workshop page changed: no search results found in it".to_string())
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
    fn reads_names_ids_and_links() {
        let (t, bad) = tokens("de_mirage, 3070321829\nhttps://steamcommunity.com/sharedfiles/filedetails/?id=123&searchtext= ??? De_Nuke", &stock_maps(std::path::Path::new("/nonexistent")));
        assert_eq!(t, vec![Token::Stock("de_mirage".into()), Token::Id("3070321829".into()), Token::Id("123".into()), Token::Stock("de_nuke".into())]);
        assert_eq!(bad, vec!["???".to_string()]);
    }
}
