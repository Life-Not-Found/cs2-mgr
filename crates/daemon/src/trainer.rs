//! Lineups for the in-game trainer and /lineups: the playbook's lineups that were recorded in game (they
//! have a stand position, view angles and a landing spot), grouped by map. The plugin fetches this with GET
//! /api/trainer and does the rest itself (teleport, give the grenade, count hits, change map).

use serde_json::{json, Value};

const TYPES: [&str; 5] = ["smoke", "flash", "molly", "he", "wallbang"];

fn vec3(v: Option<&Value>) -> Option<[f64; 3]> {
    let a = v?.as_array()?;
    if a.len() < 3 {
        return None;
    }
    let mut out = [0.0; 3];
    for (i, x) in a.iter().take(3).enumerate() {
        out[i] = x.as_f64().filter(|f| f.is_finite())?;
    }
    Some(out)
}

/// `{ maps: [{ map, lineups: [{ id, name, type, how, pos, ang, land, radius? }] }] }`, maps in playbook order
/// (alphabetical), lineups in playbook order. Maps without usable lineups are left out. A wallbang also carries
/// `weapon`, `spray` (where its bullets that hit someone went through the wall), `normal` (the wall's), `target` (the
/// body hit, or null) with `targetYaw` and `targetCrouch`: the trainer puts a bot there.
pub fn lineups(db: &Value) -> Value {
    let mut maps = Vec::new();
    if let Some(m) = db.get("maps").and_then(Value::as_object) {
        for (key, map) in m {
            let mut list = Vec::new();
            for l in map.get("lineups").and_then(Value::as_array).into_iter().flatten() {
                let ty = l.get("type").and_then(Value::as_str).unwrap_or("");
                let g = l.get("game");
                let (Some(pos), Some(ang), Some(land)) = (
                    vec3(g.and_then(|g| g.get("pos"))),
                    vec3(g.and_then(|g| g.get("ang"))),
                    vec3(g.and_then(|g| g.get("land"))),
                ) else {
                    continue;
                };
                if !TYPES.contains(&ty) {
                    continue;
                }
                let mut e = json!({
                    "id": l.get("id").and_then(Value::as_str).unwrap_or(""),
                    "name": l.get("name").and_then(Value::as_str).unwrap_or(""),
                    "type": ty,
                    "how": l.get("how").and_then(Value::as_str).unwrap_or(""),
                    "pos": pos, "ang": ang, "land": land,
                });
                // Optional per-lineup hit radius in game units; otherwise the server's cs2m_train_radius applies.
                if let Some(r) = l.get("radius").and_then(Value::as_f64).filter(|r| *r > 0.0 && *r <= 2000.0) {
                    e["radius"] = json!(r);
                }
                if ty == "wallbang" {
                    let g = g.unwrap();
                    let spray: Vec<Value> = g.get("spray").and_then(Value::as_array).into_iter().flatten().filter_map(|p| vec3(Some(p))).map(|p| json!(p)).collect();
                    e["weapon"] = json!(g.get("weapon").and_then(Value::as_str).unwrap_or(""));
                    e["spray"] = json!(spray);
                    e["normal"] = json!(vec3(g.get("normal")));
                    e["target"] = json!(vec3(g.get("target")));
                    e["targetYaw"] = json!(g.get("targetYaw").and_then(Value::as_f64).unwrap_or(0.0));
                    e["targetCrouch"] = json!(g.get("targetCrouch").and_then(Value::as_bool).unwrap_or(false));
                }
                list.push(e);
            }
            if !list.is_empty() {
                maps.push(json!({ "map": key, "lineups": list }));
            }
        }
    }
    json!({ "maps": maps })
}

/// The skill jumps by map, for /train jumps and /train boosts: `[{ map, jumps: [{ id, name, pos, ang, land, hops: [{ from, speed, to }],
/// bases: [{ pos, yaw, crouch, stands }], from: [x, y] or null, path: [[x, y, z]], crouch (it ends crouched) }] }]`. Bases are the teammates of a boost; a boost may have no hops (just being up there).
/// Apart from the lineups, since the lineup trainer walks through the maps in that list.
pub fn jumps(db: &Value) -> Value {
    let mut maps = Vec::new();
    for (key, map) in db.get("maps").and_then(Value::as_object).into_iter().flatten() {
        let list: Vec<Value> = map.get("jumps").and_then(Value::as_array).into_iter().flatten().filter_map(|j| {
            let g = j.get("game")?;
            let hops: Vec<Value> = g.get("hops")?.as_array()?.iter().filter_map(|h| {
                Some(json!({ "from": vec3(h.get("from"))?, "speed": h.get("speed")?.as_f64()?, "to": vec3(h.get("to"))? }))
            }).collect();
            let bases: Vec<Value> = g.get("bases").and_then(Value::as_array).into_iter().flatten().filter_map(|b| {
                Some(json!({ "pos": vec3(b.get("pos"))?, "yaw": b.get("yaw").and_then(Value::as_f64).unwrap_or(0.0), "crouch": b.get("crouch").and_then(Value::as_bool).unwrap_or(false), "stands": b.get("stands").and_then(Value::as_bool).unwrap_or(false) }))
            }).collect();
            // x, y of a start picked on the map (boosts recorded from the teammate's head up).
            let from = g.get("from").and_then(Value::as_array).and_then(|a| Some(json!([a.first()?.as_f64()?, a.get(1)?.as_f64()?])));
            let path: Vec<Value> = g.get("path").and_then(Value::as_array).into_iter().flatten().filter_map(|q| vec3(Some(q))).map(|q| json!(q)).collect();
            if hops.is_empty() && bases.is_empty() {
                return None;
            }
            Some(json!({
                "id": j.get("id").and_then(Value::as_str).unwrap_or(""),
                "name": j.get("name").and_then(Value::as_str).unwrap_or(""),
                "pos": vec3(g.get("pos"))?, "ang": vec3(g.get("ang"))?, "land": vec3(g.get("land"))?, "hops": hops, "bases": bases, "from": from, "path": path, "crouch": g.get("crouch").and_then(Value::as_bool).unwrap_or(false),
            }))
        }).collect();
        if !list.is_empty() {
            maps.push(json!({ "map": key, "jumps": list }));
        }
    }
    json!(maps)
}

/// A lineup's in-game recording as the plugin sends it (POST /api/trainer/lineup): stand spot, aim and landing spot.
pub fn lineup_ok(game: &Value) -> bool {
    ["pos", "ang", "land"].iter().all(|k| vec3(game.get(*k)).is_some())
}

/// A recording the trainer can use: start, view, landing and at least one jump, all with coordinates.
pub fn jump_ok(game: &Value) -> bool {
    ["pos", "ang", "land"].iter().all(|k| vec3(game.get(*k)).is_some())
        && game.get("hops").and_then(Value::as_array).is_some_and(|h| {
            !h.is_empty() && h.iter().all(|h| vec3(h.get("from")).is_some() && vec3(h.get("to")).is_some() && h.get("speed").is_some_and(Value::is_number))
        })
}

/// One in-game lineup by id: `(map, lineup)` in the same shape as `lineups`.
pub fn find(db: &Value, id: &str) -> Option<(String, Value)> {
    let all = lineups(db);
    for m in all["maps"].as_array()? {
        if let Some(l) = m["lineups"].as_array()?.iter().find(|l| l["id"] == id) {
            return Some((m["map"].as_str()?.to_string(), l.clone()));
        }
    }
    None
}

/// One skill jump or boost by id: `(map, jump)` in the same shape as `jumps`.
pub fn find_jump(db: &Value, id: &str) -> Option<(String, Value)> {
    jumps(db).as_array()?.iter().find_map(|m| {
        let j = m["jumps"].as_array()?.iter().find(|j| j["id"] == id)?;
        Some((m["map"].as_str()?.to_string(), j.clone()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_jumps() {
        let hop = json!({ "from": [1, 2, 3], "speed": 247.5, "to": [4, 5, 6] });
        let db = json!({ "maps": { "de_mirage": { "jumps": [
            { "id": "w", "name": "Window", "game": { "pos": [0, 0, 0], "ang": [0, 90, 0], "land": [4, 5, 6], "hops": [hop], "path": [[1, 2, 3, 0], [4, 5, 6, 0.5]] } },
            { "id": "x", "name": "No hops", "game": { "pos": [0, 0, 0], "ang": [0, 90, 0], "land": [4, 5, 6], "hops": [] } },
            { "id": "b", "name": "Boost", "game": { "pos": [0, 0, 72], "ang": [0, 90, 0], "land": [0, 0, 72], "crouch": true, "hops": [], "from": [5, 6.5], "bases": [{ "pos": [0, 0, 0], "yaw": 90, "crouch": true, "stands": true }] } },
            { "id": "y" } ] }, "de_nuke": { "lineups": [] } } });
        let r = jumps(&db);
        assert_eq!(r.as_array().unwrap().len(), 1);
        assert_eq!(r[0]["jumps"].as_array().unwrap().len(), 2);
        assert_eq!(r[0]["jumps"][0]["bases"], json!([]));
        assert_eq!((&r[0]["jumps"][0]["crouch"], &r[0]["jumps"][1]["crouch"]), (&json!(false), &json!(true)));
        assert_eq!((&r[0]["jumps"][0]["path"], &r[0]["jumps"][1]["path"]), (&json!([[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]), &json!([])));
        assert_eq!(r[0]["jumps"][1]["bases"][0]["crouch"], json!(true));
        assert_eq!((&r[0]["jumps"][1]["from"], &r[0]["jumps"][0]["from"], &r[0]["jumps"][1]["bases"][0]["stands"]), (&json!([5.0, 6.5]), &Value::Null, &json!(true)));
        assert_eq!(r[0]["jumps"][0]["hops"][0]["speed"], json!(247.5));
        assert_eq!(jumps(&Value::Null), json!([]));
        assert_eq!(lineups(&db)["maps"], json!([]));
    }

    #[test]
    fn only_lineups_recorded_in_game() {
        let db = json!({ "maps": {
            "de_mirage": { "lineups": [
                { "id": "a", "name": "Window", "type": "smoke", "how": "Jump throw, left click",
                  "game": { "pos": [1, 2, 3], "ang": [-10, 90, 0], "land": [4, 5, 6] }, "radius": 50 },
                { "id": "b", "name": "Drawn only", "type": "smoke", "throw": [0.1, 0.2], "land": [0.3, 0.4] },
                { "id": "c", "name": "Bad type", "type": "decoy", "game": { "pos": [1, 2, 3], "ang": [0, 0, 0], "land": [1, 1, 1] } },
                { "id": "d", "name": "Silly radius", "type": "he", "game": { "pos": [1, 2, 3], "ang": [0, 0, 0], "land": [1, 1, 1] }, "radius": -4 }
            ]},
            "de_nuke": { "lineups": [] },
            "de_dust2": { "lineups": [ { "id": "e", "type": "flash", "game": { "pos": [1, 2], "ang": [0, 0, 0], "land": [1, 1, 1] } } ] }
        }});
        let out = lineups(&db);
        let maps = out["maps"].as_array().unwrap();
        assert_eq!(maps.len(), 1);
        assert_eq!(maps[0]["map"], "de_mirage");
        let l = maps[0]["lineups"].as_array().unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(l[0]["radius"], 50.0);
        assert_eq!(l[0]["pos"], json!([1.0, 2.0, 3.0]));
        assert!(l[1].get("radius").is_none());
        assert_eq!(lineups(&json!({}))["maps"], json!([]));
    }

    #[test]
    fn wallbangs_carry_gun_and_spray() {
        let db = json!({ "maps": { "de_mirage": { "lineups": [
            { "id": "w", "name": "Through window", "type": "wallbang", "how": "AK-47, 6 shots",
              "game": { "pos": [1, 2, 3], "ang": [0, 90, 0], "land": [10, 20, 64], "weapon": "weapon_ak47",
                        "spray": [[10, 20, 60], [11, 21, 66], "bad"], "normal": [0, -1, 0], "target": null } }
        ]}}});
        let l = &lineups(&db)["maps"][0]["lineups"][0];
        assert_eq!((&l["type"], &l["weapon"], &l["target"]), (&json!("wallbang"), &json!("weapon_ak47"), &Value::Null));
        assert_eq!(l["spray"], json!([[10.0, 20.0, 60.0], [11.0, 21.0, 66.0]]));
        assert_eq!(l["normal"], json!([0.0, -1.0, 0.0]));
        assert_eq!((&l["targetYaw"], &l["targetCrouch"]), (&json!(0.0), &json!(false)));
    }
}
