//! Gamemodes and presets (docs/design-gamemodes.md, phase 1).
//!
//! What the UI calls a gamemode is a preset here: a name, maps, settings and a starting point (`mode.toml`: cvars,
//! commands, launch options, and settings only that kind of game has, like Prophunt's). Every other setting is in
//! catalog.toml, the same for all gamemodes; a preset keeps only what differs from its starting point. Starting one writes
//! `game/csgo/cfg/cs2m/active.cfg` and a managed `exec cs2m/active.cfg` block into `server.cfg` and
//! `gamemode_<alias>_server.cfg`. The second hook matters: CS2 runs server.cfg, then gamemode_<alias>.cfg (which would
//! override our cvars), then gamemode_<alias>_server.cfg last (seen in a real server log, 2026-12-16).
//! Layering, last wins: the server's own (servers.rs) < starting point < preset < what a versus series needs (SERIES).

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

const BUILTIN: [(&str, &str); 8] = [
    ("blank", include_str!("../modes/blank.toml")),
    ("practice", include_str!("../modes/practice.toml")),
    ("competitive", include_str!("../modes/competitive.toml")),
    ("casual", include_str!("../modes/casual.toml")),
    ("surf", include_str!("../modes/surf.toml")),
    ("kz", include_str!("../modes/kz.toml")),
    ("prophunt", include_str!("../modes/prophunt.toml")),
    ("versus", include_str!("../modes/versus.toml")),
];
pub const GAME_ALIASES: [&str; 6] = ["competitive", "casual", "wingman", "deathmatch", "custom", "rush"];

/// The console lines that set a game type, for the command line and for a running server. CS2 has no alias for Rush.
pub fn game_type_lines(alias: &str) -> Vec<(&'static str, String)> {
    let (t, m) = game_type_mode(alias);
    let mut v = vec![("game_type", t.to_string()), ("game_mode", m.to_string())];
    if alias != "rush" {
        v.insert(0, ("game_alias", alias.to_string()));
    }
    v
}

/// The cfg CS2 runs for a game type, without `.cfg`: gamemode_<alias>, but Wingman's has another name.
pub fn mode_cfg(alias: &str) -> String {
    format!("gamemode_{}", if alias == "wingman" { "competitive2v2" } else { alias })
}

/// game_type and game_mode for a game alias, to change the mode on a running server.
pub fn game_type_mode(alias: &str) -> (u8, u8) {
    match alias {
        "competitive" => (0, 1),
        "wingman" => (0, 2),
        "deathmatch" => (1, 2),
        "rush" => (0, 6),
        "custom" => (3, 0),
        _ => (0, 0),
    }
}
const TYPES: [&str; 6] = ["bool", "int", "float", "enum", "string", "map"];
const APPLY: [&str; 3] = ["live", "map", "restart"];
const BLOCK_BEGIN: &str = "// >>> CS2//MGR: managed block, edits between these lines are replaced";
const BLOCK_END: &str = "// <<< CS2//MGR";

#[derive(Clone, Debug, Serialize)]
pub struct Opt {
    pub label: String,
    pub value: Value,
}

#[derive(Clone, Debug, Serialize)]
pub struct Setting {
    pub id: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub default: Value,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// An enum's choices; on a number, named values offered beside the field.
    pub options: Vec<Opt>,
    /// Catalog: more cvars that get the same value (round time on every kind of map).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<String>,
    /// Catalog: a switch that has to be on for this one to do anything.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub needs: String,
    /// Catalog: a switch that makes this one pointless while it is on.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub unless: String,
    /// When a change takes effect: live (console), map (next map load) or restart.
    pub apply: String,
    pub group: String,
    pub help: String,
    pub required: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Launch {
    pub game_alias: String,
    pub max_players: u16,
}

#[derive(Clone, Debug, Serialize)]
pub struct Mode {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub icon: String,
    /// "builtin" or "user"
    pub source: String,
    pub path: Option<PathBuf>,
    pub settings: Vec<Setting>,
    pub cvars: Vec<(String, String)>,
    pub commands: Vec<String>,
    pub launch: Launch,
    /// Maps that come with it: a preset with no playlist of its own uses these.
    pub playlist: Playlist,
    /// Server settings this kind of game decides itself (cvar or `game_alias`), with the reason shown.
    pub locked: Vec<(String, String)>,
}

fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 40 && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

pub fn valid_cvar_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A cvar value or command argument that cannot break out of its line or quotes.
fn safe_value(s: &str) -> bool {
    s.len() <= 200 && !s.chars().any(|c| c == ';' || c == '"' || c == '\'' || c == '\\' || c.is_control())
}

/// The Wingman version of a map is a map of its own here: "de_inferno@wingman". It is the same file, loaded in Wingman's
/// game mode (one bomb site), whatever the gamemode's game type.
const WINGMAN: &str = "@wingman";

/// The map CS2 knows: without the version.
pub fn game_map(map: &str) -> &str {
    map.strip_suffix(WINGMAN).unwrap_or(map)
}

/// The game type a map brings itself: Wingman for a Wingman version, Rush for the maps made for that.
pub fn map_alias(map: &str) -> Option<String> {
    if map.ends_with(WINGMAN) { Some("wingman".into()) } else { map.starts_with("rush_").then(|| "rush".into()) }
}

/// What people call a playlist's map: its title or name, and which version it is.
pub fn map_label(m: &PlaylistMap) -> String {
    let name = if m.title.is_empty() { game_map(&m.map) } else { &m.title };
    if m.map.ends_with(WINGMAN) { format!("{name} (Wingman)") } else { name.to_string() }
}

/// A stock map name (de_mirage) or a Workshop map ID (digits), or the Wingman version of one.
pub fn valid_map(s: &str) -> bool {
    let s = game_map(s);
    (!s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
        && (s.chars().any(|c| !c.is_ascii_digit()) || s.len() <= 12)
}

pub fn is_workshop(map: &str) -> bool {
    let map = game_map(map);
    !map.is_empty() && map.chars().all(|c| c.is_ascii_digit())
}

/// The `{name}` placeholders in a template.
fn refs(t: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = t;
    while let Some(i) = rest.find('{') {
        let after = &rest[i + 1..];
        match after.find('}') {
            Some(j) => {
                out.push(after[..j].to_string());
                rest = &after[j + 1..];
            }
            None => break,
        }
    }
    out
}

fn str_of(t: &toml::Table, k: &str) -> String {
    t.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string()
}

fn to_json(v: &toml::Value) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

fn parse_settings(t: &toml::Table) -> Result<Vec<Setting>, String> {
    let mut settings = Vec::new();
    if let Some(st) = t.get("settings").and_then(|v| v.as_table()) {
        for (sid, sv) in st {
            let s = sv.as_table().ok_or(format!("settings.{sid} must be a table"))?;
            // Setting ids double as cvar names in the catalog and in older rules, so up to 64 like a cvar.
            if sid.is_empty() || sid.len() > 64 || !sid.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
                return Err(format!("setting id {sid:?}: lowercase letters, digits and _ only"));
            }
            let kind = str_of(s, "type");
            if !TYPES.contains(&kind.as_str()) {
                return Err(format!("settings.{sid}: type must be one of {}", TYPES.join(", ")));
            }
            let options: Vec<Opt> = s
                .get("options")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|o| o.as_table()).map(|o| Opt { label: str_of(o, "label"), value: o.get("value").map(to_json).unwrap_or(Value::Null) }).collect())
                .unwrap_or_default();
            if kind == "enum" && options.is_empty() {
                return Err(format!("settings.{sid}: an enum needs options"));
            }
            let apply = s.get("apply").and_then(|v| v.as_str()).unwrap_or(if kind == "map" { "map" } else { "restart" }).to_string();
            if !APPLY.contains(&apply.as_str()) {
                return Err(format!("settings.{sid}: apply must be live, map or restart"));
            }
            let num = |k: &str| s.get(k).and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)));
            let mut setting = Setting {
                id: sid.clone(),
                label: { let l = str_of(s, "label"); if l.is_empty() { sid.clone() } else { l } },
                kind,
                default: s.get("default").map(to_json).unwrap_or(Value::Null),
                min: num("min"),
                max: num("max"),
                options,
                also: s.get("also").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
                needs: str_of(s, "needs"),
                unless: str_of(s, "unless"),
                apply,
                group: str_of(s, "group"),
                help: str_of(s, "help"),
                required: s.get("required").and_then(|v| v.as_bool()).unwrap_or(false),
            };
            // The default must itself be valid (an empty required map is allowed: the user fills it in).
            let d = setting.default.clone();
            if !(setting.required && d.as_str() == Some("")) {
                setting.default = check(&setting, &d).map_err(|e| format!("settings.{sid}: default: {e}"))?;
            }
            settings.push(setting);
        }
    }
    Ok(settings)
}

pub fn parse_mode(text: &str, source: &str, path: Option<PathBuf>) -> Result<Mode, String> {
    let t: toml::Table = text.parse().map_err(|e: toml::de::Error| e.message().to_string())?;
    let id = str_of(&t, "id");
    if !valid_id(&id) {
        return Err(format!("id {id:?}: lowercase letters, digits, - and _ only"));
    }
    let name = str_of(&t, "name");
    if name.is_empty() || name.len() > 60 {
        return Err("name is required (at most 60 characters)".into());
    }
    let settings = parse_settings(&t)?;
    let ids: Vec<String> = settings.iter().map(|s| s.id.clone()).collect();
    let known = |tmpl: &str, what: &str| -> Result<(), String> {
        for r in refs(tmpl) {
            if !ids.contains(&r) {
                return Err(format!("{what} uses {{{r}}}, which is not a setting"));
            }
        }
        Ok(())
    };
    let mut cvars = Vec::new();
    if let Some(c) = t.get("cvars").and_then(|v| v.as_table()) {
        for (k, v) in c {
            let v = match v {
                toml::Value::String(s) => s.clone(),
                toml::Value::Integer(i) => i.to_string(),
                toml::Value::Float(f) => f.to_string(),
                toml::Value::Boolean(b) => (*b as u8).to_string(),
                _ => return Err(format!("cvars.{k}: must be text or a number")),
            };
            if !valid_cvar_name(k) || !safe_value(&v) {
                return Err(format!("cvars.{k}: names are letters, digits and _; values cannot contain ; quotes or backslashes"));
            }
            known(&v, &format!("cvars.{k}"))?;
            cvars.push((k.clone(), v));
        }
    }
    let commands: Vec<String> = t
        .get("commands")
        .and_then(|v| v.get("after"))
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    for c in &commands {
        // "{id}" alone: a choice setting whose options are all command names (practice: end or start the warmup).
        if let Some(id) = c.strip_prefix('{').and_then(|x| x.strip_suffix('}')) {
            let ok = settings.iter().any(|s| s.id == id && s.kind == "enum" && s.options.iter().all(|o| o.value.as_str().is_some_and(valid_cvar_name)));
            if ok {
                continue;
            }
        }
        if is_comment(c) || valid_command(c).is_err() {
            return Err(format!("commands.after: {c:?} is not a plain console command"));
        }
        known(c, "commands.after")?;
    }
    let l = t.get("launch").and_then(|v| v.as_table()).ok_or("[launch] is required (game_alias)")?;
    // Launch options are plain values; older files name a setting ("{max_players}"), whose default counts then.
    let defaults: Map<String, Value> = settings.iter().map(|s| (s.id.clone(), s.default.clone())).collect();
    let launch_text = |k: &str| -> Result<String, String> {
        let v = l.get(k).map(|v| cvar_text(&to_json(v))).unwrap_or_default();
        known(&v, &format!("launch.{k}"))?;
        Ok(subst(&v, &defaults).trim().to_string())
    };
    let (game_alias, map, max_players, timer) = (launch_text("game_alias")?, launch_text("map")?, launch_text("max_players")?, launch_text("sharptimer")?);
    if !GAME_ALIASES.contains(&game_alias.as_str()) {
        return Err(format!("launch.game_alias {game_alias:?} is not one of {}", GAME_ALIASES.join(", ")));
    }
    let max_players = if max_players.is_empty() { 10 } else { max_players.parse::<u16>().ok().filter(|n| (1..=64).contains(n)).ok_or("launch.max_players must be 1 to 64")? };
    if matches!(timer.as_str(), "1" | "true") && !cvars.iter().any(|(k, _)| k == TIMER) {
        cvars.push((TIMER.into(), "1".into()));
    }
    let mut playlist = match t.get("playlist") {
        None => Playlist::default(),
        Some(v) => {
            let p: Playlist = v.clone().try_into().map_err(|e: toml::de::Error| format!("[playlist]: {}", e.message()))?;
            normalize_playlist(&p).map_err(|e| format!("[playlist]: {e}"))?
        }
    };
    // Maps live in one place, the map list.
    for m in settings.iter().filter(|s| s.kind == "map").filter_map(|s| s.default.as_str()).chain([map.as_str()]).filter(|m| !m.is_empty()) {
        if !valid_map(m) {
            return Err(format!("map {m:?} is not a map name or Workshop ID"));
        }
        starts_on(&mut playlist, m);
    }
    // A setting that only repeats a server setting (older rules made in the manager) is that server setting: its default
    // becomes the starting point's value. What nothing uses any more goes.
    for (k, v) in cvars.iter_mut() {
        if *v == format!("{{{k}}}") && setting_of(k).is_some() {
            *v = subst(v, &defaults);
        }
    }
    let used: Vec<String> = cvars.iter().map(|(_, v)| v).chain(&commands).flat_map(|t| refs(t)).collect();
    let settings: Vec<Setting> = settings.into_iter().filter(|s| s.kind != "map" && used.contains(&s.id)).collect();
    let mut locked = Vec::new();
    for (k, v) in t.get("locked").and_then(|v| v.as_table()).into_iter().flatten() {
        if k != "game_alias" && setting_of(k).is_none() {
            return Err(format!("locked.{k} is not a server setting"));
        }
        locked.push((k.clone(), v.as_str().unwrap_or("").to_string()));
    }
    Ok(Mode {
        playlist,
        id,
        name,
        version: str_of(&t, "version"),
        description: str_of(&t, "description"),
        icon: str_of(&t, "icon"),
        source: source.into(),
        path,
        settings,
        cvars,
        commands,
        launch: Launch { game_alias, max_players },
        locked,
    })
}

/// Checks one value against its setting and returns it normalised.
fn check(s: &Setting, v: &Value) -> Result<Value, String> {
    let range = |x: f64| -> Result<(), String> {
        if s.min.is_some_and(|m| x < m) || s.max.is_some_and(|m| x > m) {
            return Err(format!("must be between {} and {}", s.min.map_or("-".into(), |m| m.to_string()), s.max.map_or("-".into(), |m| m.to_string())));
        }
        Ok(())
    };
    match s.kind.as_str() {
        "bool" => v.as_bool().map(Value::Bool).ok_or_else(|| "must be true or false".into()),
        "int" => {
            let i = v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)).ok_or("must be a whole number")?;
            range(i as f64)?;
            Ok(json!(i))
        }
        "float" => {
            let f = v.as_f64().filter(|f| f.is_finite()).ok_or("must be a number")?;
            range(f)?;
            Ok(json!(f))
        }
        "enum" => s
            .options
            .iter()
            // A bool (saved before a setting became a choice) reads as 1 / 0.
            .find(|o| {
                let n = v.as_bool().map(|b| b as u8 as f64).or_else(|| v.as_f64());
                o.value == *v || (o.value.as_f64().is_some() && o.value.as_f64() == n)
            })
            .map(|o| o.value.clone())
            .ok_or_else(|| "is not one of the options".into()),
        "string" => {
            let t = v.as_str().ok_or("must be text")?;
            if !safe_value(t) || t.len() > 120 {
                return Err("text cannot contain ; quotes or backslashes (at most 120 characters)".into());
            }
            Ok(json!(t))
        }
        "map" => {
            let t = v.as_str().ok_or("must be text")?.trim();
            // Empty: the playlist's first map (plan checks that there is one).
            if t.is_empty() {
                return Ok(json!(""));
            }
            if !valid_map(t) {
                return Err("a map name (lowercase letters, digits, _) or a Workshop ID (digits)".into());
            }
            Ok(json!(t))
        }
        _ => Err("unknown type".into()),
    }
}

/// Fills in defaults and checks every value. Unknown keys are dropped. Errors name the setting.
pub fn normalize(mode: &Mode, values: &Map<String, Value>) -> Result<Map<String, Value>, String> {
    let mut out = Map::new();
    for s in &mode.settings {
        let v = match values.get(&s.id) {
            Some(v) if !v.is_null() => check(s, v).map_err(|e| format!("{}: {e}", s.label))?,
            _ => s.default.clone(),
        };
        out.insert(s.id.clone(), v);
    }
    Ok(out)
}

/// For values already saved in a preset: a gamemode may have changed since (a smaller max, an option removed), and
/// that must not stop the preset from launching. Numbers are clamped into range, anything else falls back to the
/// default. Returns the values and one note per value that was changed.
pub fn normalize_saved(mode: &Mode, values: &Map<String, Value>) -> (Map<String, Value>, Vec<String>) {
    let mut out = Map::new();
    let mut notes = Vec::new();
    for s in &mode.settings {
        let v = match values.get(&s.id) {
            Some(v) if !v.is_null() => match check(s, v) {
                Ok(v) => v,
                Err(_) => {
                    let clamped = v.as_f64().filter(|_| s.kind == "int" || s.kind == "float").map(|x| {
                        let x = x.max(s.min.unwrap_or(f64::MIN)).min(s.max.unwrap_or(f64::MAX));
                        if s.kind == "int" { json!(x.round() as i64) } else { json!(x) }
                    });
                    let fixed = clamped.filter(|c| check(s, c).is_ok()).unwrap_or_else(|| s.default.clone());
                    notes.push(format!("{} was {v}, which the gamemode no longer allows; using {fixed}", s.label));
                    fixed
                }
            },
            _ => s.default.clone(),
        };
        out.insert(s.id.clone(), v);
    }
    (out, notes)
}

fn cvar_text(v: &Value) -> String {
    match v {
        Value::Bool(b) => (*b as u8).to_string(),
        Value::String(s) => s.clone(),
        // Whole floats as integers: 400, not 400.0.
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < 1e15 => (f as i64).to_string(),
            _ => n.to_string(),
        },
        _ => String::new(),
    }
}

fn subst(t: &str, values: &Map<String, Value>) -> String {
    let mut out = t.to_string();
    for (k, v) in values {
        out = out.replace(&format!("{{{k}}}"), &cvar_text(v));
    }
    out
}

/// `name "value"`, except for SharpTimer's settings: it parses the raw argument, quotes included, so `"0"` would
/// count as on and `"12"` is rejected as a number (seen on a real server).
pub fn cvar_line(k: &str, v: &str) -> String {
    if k.starts_with("sharptimer_") && !v.is_empty() && !v.contains(char::is_whitespace) {
        format!("{k} {v}")
    } else {
        format!("{k} \"{v}\"")
    }
}

/// Everything needed to start the server with a preset.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Plan {
    pub preset_id: String,
    pub preset_name: String,
    pub mode_id: String,
    pub mode_name: String,
    pub game_alias: String,
    /// Stock map name or Workshop ID (see is_workshop).
    pub map: String,
    pub max_players: u16,
    pub cheats: Option<String>,
    pub cvars: Vec<(String, String)>,
    pub commands: Vec<String>,
    /// Saved values that had to be adjusted to fit the gamemode (see normalize_saved).
    pub notes: Vec<String>,
    pub playlist: Playlist,
    /// The server starts on the playlist's first map (a random one when it shuffles), not on one it was told.
    pub from_playlist: bool,
    /// The preset uses SharpTimer (always loaded when installed; hidden and inactive otherwise).
    pub sharptimer: bool,
    /// Cvars an earlier preset of this server run set and this one does not, with CS2's default. They go into a cfg
    /// because leaving a Workshop map puts back the values from before it was loaded (seen on a real server: "Unmounting addon"
    /// turned a reset sv_airaccelerate 12 back into Surf's 150): cs2m/resets.cfg, run from server.cfg, so the game
    /// mode's own cfg (gamemode_competitive.cfg: round time, freeze time) still wins over these console defaults.
    pub resets: Vec<(String, String)>,
    /// The running map's own game type (map_alias), over the gamemode's `game_alias`.
    #[serde(default)]
    pub map_alias: Option<String>,
}

impl Plan {
    /// The game type of the map that is on (or about to load).
    pub fn alias(&self) -> &str {
        self.map_alias.as_deref().unwrap_or(&self.game_alias)
    }

    pub fn cfg(&self) -> String {
        let mut s = format!(
            "// Written by CS2//MGR for preset \"{}\" (gamemode {}). Change the preset in CS2//MGR; this file is replaced.\n",
            self.preset_name.replace(['\n', '\r'], " "),
            self.mode_id
        );
        // sv_cheats first, so cheat-protected cvars below it are accepted.
        let mut cv: Vec<&(String, String)> = self.cvars.iter().collect();
        cv.sort_by_key(|(k, _)| k != "sv_cheats");
        for (k, v) in cv {
            s.push_str(&cvar_line(k, v));
            s.push('\n');
        }
        for c in &self.commands {
            s.push_str(c);
            s.push('\n');
        }
        if self.playlist.votes() {
            s.push_str("mp_endmatch_votenextmap \"0\"   // the plugin's vote offers the playlist instead\n");
            // The end-of-match screen stays up while the chat vote runs (the winner loads right after it).
            let own = self.cvars.iter().any(|(k, _)| k == "mp_match_restart_delay") || self.commands.iter().any(|c| c.trim_start().starts_with("mp_match_restart_delay"));
            if !own {
                let secs = self.playlist.vote_seconds;
                s.push_str(&format!("mp_match_restart_delay \"{}\"   // the map vote runs on the end screen\n", secs + 10));
            }
        }
        if self.playlist.drafts() {
            for (k, v) in DRAFT_LINES {
                s.push_str(&format!("{k} \"{v}\"   // the plugin's versus series changes the map\n"));
            }
        }
        s
    }

    /// cs2m/resets.cfg: an earlier preset's cvars back to CS2's defaults (runs before the game mode's cfg).
    pub fn resets_cfg(&self) -> String {
        let mut s = String::from("// Written by CS2//MGR: settings an earlier gamemode of this run changed, back to CS2's defaults. Runs from\n// server.cfg, before the game mode's own cfg. This file is replaced.\n");
        let mut cv: Vec<&(String, String)> = self.resets.iter().collect();
        cv.sort_by_key(|(k, _)| k != "sv_cheats");
        for (k, v) in cv {
            s.push_str(&cvar_line(k, v));
            s.push('\n');
        }
        s
    }

    /// Console command that changes to this plan's map.
    pub fn changelevel(&self) -> String {
        crate::servers::changelevel(&self.map)
    }
}

const BOT_ADJUST: &str = "sv_auto_adjust_bot_difficulty";

/// Server setting "Endless round" (cs2m_endless_round, Match): on, the round ignores win conditions and lasts 60 minutes.
/// It wins over the rules' values of the same cvars, not over the gamemode's own server settings; off adds nothing, so the
/// game mode's own round comes back (at the next map, like any setting taken away). The plugin reads it too (/round).
pub const ENDLESS_ROUND: [(&str, &str); 4] =
    [("mp_ignore_round_win_conditions", "1"), ("mp_roundtime", "60"), ("mp_roundtime_defuse", "60"), ("mp_roundtime_hostage", "60")];

/// The catalog's switch for SharpTimer. Not a cvar: Plan::sharptimer carries it.
const TIMER: &str = "cs2m_sharptimer";

/// What a versus series needs in any gamemode; it wins over everything, and the editor locks these.
pub const SERIES: [(&str, &str); 12] = [
    // The plugin ends the warmup once everyone is in, and runs active.cfg again then: Workshop maps set their own rules.
    ("mp_warmup_pausetimer", "1"),
    ("cs2m_no_warmup", "0"),
    ("cs2m_endless_round", "0"),
    ("mp_ignore_round_win_conditions", "0"),
    ("mp_respawn_on_death_ct", "0"),
    ("mp_respawn_on_death_t", "0"),
    ("mp_limitteams", "0"),
    ("mp_autoteambalance", "0"),
    ("mp_autokick", "0"),
    ("mp_spectators_max", "64"), // everyone who is not playing watches; CS2 allows 2
    ("bot_quota", "0"),
    ("cs2m_draft", "1"),
];

fn put(cvars: &mut Vec<(String, String)>, k: &str, v: &str) {
    match cvars.iter_mut().find(|(n, _)| n == k) {
        Some(c) => c.1 = v.into(),
        None => cvars.push((k.into(), v.into())),
    }
}

fn is_on(v: &str) -> bool {
    matches!(v.trim(), "1" | "true")
}

pub fn plan(mode: &Mode, preset: &Preset) -> Result<Plan, String> {
    let (values, mut notes) = normalize_saved(mode, &preset.values);
    // A preset without maps of its own uses the starting point's.
    let own = if preset.playlist.maps.is_empty() && !mode.playlist.maps.is_empty() { &mode.playlist } else { &preset.playlist };
    let playlist = normalize_playlist(own).unwrap_or_else(|e| {
        notes.push(format!("{e}; the playlist is not used"));
        Playlist::default()
    });
    let Some(first) = playlist.maps.first() else {
        return Err("the map list is empty: add a map under Maps before starting".into());
    };
    let map = first.map.clone();
    let game_alias = preset.game_alias.clone().filter(|a| GAME_ALIASES.contains(&a.as_str()) && !is_locked(mode, "game_alias")).unwrap_or_else(|| mode.launch.game_alias.clone());
    let mut max_players = preset.max_players.unwrap_or(mode.launch.max_players).clamp(1, 64);
    if playlist.drafts() {
        // A tournament has at least three teams.
        max_players = max_players.max(playlist.team_size as u16 * if playlist.tournament { 6 } else { 2 });
    }
    let mut cvars: Vec<(String, String)> = Vec::new();
    for (k, t) in &mode.cvars {
        let v = subst(t, &values);
        if !safe_value(&v) {
            return Err(format!("{k}: value {v:?} is not allowed"));
        }
        cvars.push((k.clone(), v));
    }
    // One setting for several cvars: the starting point may name only the first.
    for (k, v) in cvars.clone() {
        for a in setting_of(&k).filter(|s| s.id == k).map(|s| s.also.as_slice()).unwrap_or_default() {
            if !cvars.iter().any(|(n, _)| n == a) {
                cvars.push((a.clone(), v.clone()));
            }
        }
    }
    // The preset's server settings win over the starting point's cvars of the same name.
    let (mut overrides, more) = overrides_saved(&preset.overrides);
    overrides.retain(|k, _| !is_locked(mode, k));
    notes.extend(more);
    let mut own: Vec<&str> = Vec::new();
    for (k, v) in &overrides {
        let text = cvar_text(v);
        for c in cvars_of(k) {
            put(&mut cvars, c, &text);
            own.push(c);
        }
    }
    if playlist.drafts() {
        for (k, v) in SERIES {
            put(&mut cvars, k, v);
        }
        for (k, v) in playlist.series() {
            put(&mut cvars, k, &v.to_string());
        }
    } else if cvars.iter().any(|(k, v)| k == "cs2m_endless_round" && is_on(v)) {
        for (k, v) in ENDLESS_ROUND.into_iter().filter(|(k, _)| !own.contains(k)) {
            put(&mut cvars, k, v);
        }
    }
    // CS2 changes every bot's difficulty each round by how the players score (on by default): a chosen one was gone after a
    // round (Expert, then Hard, then Normal; measured on a real server).
    if let Some(level) = cvars.iter().find(|(k, _)| k == "bot_difficulty").map(|(_, v)| v.parse::<u32>().unwrap_or(1)) {
        if !own.contains(&BOT_ADJUST) {
            put(&mut cvars, BOT_ADJUST, "0");
        }
        // Past CS2's own four the bots are its Expert ones, helped by the plugin (Bots.cs).
        if level > 3 {
            put(&mut cvars, "bot_difficulty", "3");
        }
        put(&mut cvars, "cs2m_bot_skill", &level.saturating_sub(3).to_string());
    }
    if playlist.votes() || playlist.drafts() {
        put(&mut cvars, "cs2m_vote_seconds", &playlist.vote_seconds.to_string());
    }
    let sharptimer = cvars.iter().any(|(k, v)| k == TIMER && is_on(v));
    cvars.retain(|(k, _)| k != TIMER);
    let mut commands: Vec<String> = mode.commands.iter().map(|c| subst(c, &values)).collect();
    for c in &preset.commands {
        if valid_command(c).is_ok() && !is_comment(c) {
            commands.push(c.trim().to_string());
        } else if !is_comment(c) {
            notes.push(format!("command {c:?} is not valid; left out"));
        }
    }
    Ok(Plan {
        preset_id: preset.id.clone(),
        preset_name: preset.name.clone(),
        mode_id: mode.id.clone(),
        mode_name: mode.name.clone(),
        game_alias,
        map,
        max_players,
        cheats: cvars.iter().find(|(k, _)| k == "sv_cheats").map(|(_, v)| v.clone()),
        commands,
        // Without SharpTimer its HUD lines stay out of the cfg: the manager gives it a profile that hides it.
        cvars: if sharptimer { cvars } else { cvars.into_iter().filter(|(k, _)| !k.starts_with("sharptimer_")).collect() },
        notes,
        playlist,
        from_playlist: true,
        sharptimer,
        resets: Vec::new(),
        map_alias: None,
    })
}

fn is_locked(mode: &Mode, id: &str) -> bool {
    mode.locked.iter().any(|(k, _)| k == id)
}

/// What a saved change needs: ids per apply level, and the console lines to send right away.
#[derive(Debug, Default, Serialize, PartialEq)]
pub struct Changes {
    pub live: Vec<String>,
    pub map: Vec<String>,
    pub restart: Vec<String>,
    /// Console lines for the live changes (`name "value"`).
    pub console: Vec<String>,
    /// The changes that wait for a map change or a restart, for the running server's list.
    #[serde(skip)]
    pub waits: Vec<Wait>,
    /// Keys (see Wait) of changes that are in effect now, so nothing older waits for them.
    #[serde(skip)]
    pub done: Vec<String>,
    /// Cvars nothing sets any more: `settle` decides what putting them back takes.
    #[serde(skip)]
    pub unset: Vec<Unset>,
}

/// A saved change the running server does not have yet. `was` is what it still runs with: saving that again ends the wait.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Wait {
    pub key: String,
    pub label: String,
    pub restart: bool,
    pub was: String,
    #[serde(default)]
    pub now: String,
}

#[derive(Debug, PartialEq)]
pub struct Unset {
    /// Id for the `map` / `restart` lists.
    id: String,
    cvar: String,
    wait: Wait,
}

impl Changes {
    fn wait(&mut self, level: &str, id: &str, w: Wait) {
        let restart = level != "map";
        let l = if restart { &mut self.restart } else { &mut self.map };
        if !l.iter().any(|x| x == id) {
            l.push(id.to_string());
        }
        self.waits.push(Wait { restart, ..w });
    }

    fn unset(&mut self, id: &str, cvar: &str, w: Wait) {
        self.unset.push(Unset { id: id.into(), cvar: cvar.into(), wait: w });
    }

    /// Cvars that lost their value go back to CS2's default at the next map when the default is known (`defaults`, read
    /// from the server) or when the plan still sets them another way; otherwise that takes a restart. Returns the resets
    /// for Plan::resets.
    pub fn settle(&mut self, defaults: &std::collections::HashMap<String, String>, plan: Option<&Plan>) -> Vec<(String, String)> {
        let mut resets = Vec::new();
        for u in std::mem::take(&mut self.unset) {
            let set = plan.is_some_and(|p| p.cvars.iter().any(|(k, _)| *k == u.cvar));
            let level = match defaults.get(&u.cvar).filter(|d| safe_value(d)) {
                _ if set => "map",
                Some(d) => {
                    resets.push((u.cvar.clone(), d.clone()));
                    "map"
                }
                None => "restart",
            };
            // Several cvars of one setting wait as one.
            if !self.waits.iter().any(|w| w.key == u.wait.key && w.restart == (level != "map")) {
                self.wait(level, &u.id, u.wait);
            }
        }
        resets
    }

    /// The playlist is used at once; the running map's vote takes the new length too.
    fn playlist(&mut self, old: &Playlist, new: &Playlist, own_delay: bool) {
        if old == new {
            return;
        }
        self.live.push("playlist".into());
        if new.drafts() {
            if !old.drafts() {
                self.console.extend(DRAFT_LINES.iter().map(|(k, v)| format!("{k} \"{v}\"")));
                self.console.push("cs2m_draft \"1\"".into());
            }
            for (k, v) in [("cs2m_vote_seconds", new.vote_seconds)].into_iter().chain(new.series()) {
                self.console.push(format!("{k} \"{v}\""));
            }
        } else if old.drafts() {
            self.console.extend(["cs2m_draft \"0\"".into(), "mp_match_end_restart \"0\"".into()]);
        }
        if new.votes() && (!old.votes() || old.vote_seconds != new.vote_seconds) {
            if !old.votes() {
                self.console.push("mp_endmatch_votenextmap \"0\"".into());
            }
            self.console.push(format!("cs2m_vote_seconds \"{}\"", new.vote_seconds));
            if !own_delay {
                self.console.push(format!("mp_match_restart_delay \"{}\"", new.vote_seconds + 10));
            }
        }
    }
}

/// The movement SharpTimer sets on every player command (addons.rs SHARPTIMER_MOVEMENT).
const TIMER_MOVEMENT: [&str; 4] = ["sv_airaccelerate", "sv_accelerate", "sv_air_max_wishspeed", "sv_friction"];

/// The server setting a cvar belongs to, by its own name or as one of several a setting sets.
fn setting_of(cvar: &str) -> Option<&'static Setting> {
    catalog().iter().find(|s| s.id == cvar || s.also.iter().any(|a| a == cvar))
}

fn id_of(cvar: &str) -> String {
    setting_of(cvar).map_or_else(|| cvar.to_string(), |s| s.id.clone())
}

/// The cvars a server setting sets.
fn cvars_of(id: &str) -> Vec<&'static str> {
    catalog_setting(id).into_iter().flat_map(|s| std::iter::once(s.id.as_str()).chain(s.also.iter().map(String::as_str))).collect()
}

fn label_of(mode: &Mode, id: &str) -> String {
    mode.settings.iter().find(|s| s.id == id).or_else(|| setting_of(id)).map_or_else(|| id.to_string(), |s| s.label.clone())
}

fn first_word(line: &str) -> &str {
    line.split_whitespace().next().unwrap_or("")
}

fn command_wait(line: &str) -> Wait {
    Wait { key: format!("c:{line}"), label: format!("removed line: {line}"), was: line.into(), ..Default::default() }
}

/// Everything an edit of a gamemode changes (plan_changes). Nothing when either cannot run: there is no server to tell.
pub fn preset_changes(mode: &Mode, old: &Preset, new: &Preset) -> Changes {
    match (plan(mode, old), plan(mode, new)) {
        (Ok(o), Ok(n)) => plan_changes(mode, &o, &n),
        _ => Changes::default(),
    }
}

/// What changes from the plan the server runs to the new one: settings (by when they take effect), console lines (new
/// ones run at once) and the playlist (used at once). `mode` is the new plan's starting point. Call `settle` after it.
pub fn plan_changes(mode: &Mode, old: &Plan, new: &Plan) -> Changes {
    let mut c = Changes::default();
    let find = |p: &Plan, k: &str| p.cvars.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    for (k, v) in &new.cvars {
        let was = find(old, k);
        // The vote length goes with the playlist, SharpTimer's values with apply_live.
        if was.as_ref() == Some(v) || PLAYLIST_CVARS.contains(&k.as_str()) {
            continue;
        }
        let r = mode.cvars.iter().find(|(n, _)| n == k).map(|(_, t)| refs(t)).unwrap_or_default();
        let level = |l: &str| mode.settings.iter().any(|s| s.apply == l && r.contains(&s.id));
        let id = if r.len() == 1 { r[0].clone() } else { id_of(k) };
        let key = if r.len() == 1 { format!("s:{id}") } else { format!("o:{id}") };
        // SharpTimer sets the movement itself and takes new values when a map loads.
        let timer = new.sharptimer && old.sharptimer && TIMER_MOVEMENT.contains(&k.as_str());
        if level("restart") || level("map") || timer {
            let l = if level("restart") { "restart" } else { "map" };
            c.wait(l, &id, Wait { key, label: label_of(mode, &id), was: was.unwrap_or_default(), now: v.clone(), ..Default::default() });
        } else {
            if !c.live.contains(&id) {
                c.live.push(id);
            }
            c.done.extend([key, format!("o:{}", id_of(k))]);
            if !k.starts_with("sharptimer_") {
                c.console.push(cvar_line(k, v));
            }
        }
    }
    for (k, v) in &old.cvars {
        if find(new, k).is_none() && !PLAYLIST_CVARS.contains(&k.as_str()) && !k.starts_with("sharptimer_") {
            let id = id_of(k);
            c.unset(&id, k, Wait { key: format!("o:{id}"), label: label_of(mode, k), was: v.clone(), ..Default::default() });
        }
    }
    let added: Vec<String> = new.commands.iter().filter(|l| !old.commands.contains(l)).cloned().collect();
    if !added.is_empty() {
        c.live.push("commands".into());
        c.done.extend(added.iter().map(|l| format!("c:{l}")));
        c.console.extend(added.into_iter().filter(|l| valid_command(l).is_ok()));
    }
    for l in old.commands.iter().filter(|l| !new.commands.contains(l)) {
        c.unset("commands", first_word(l), command_wait(l));
    }
    if old.game_alias != new.game_alias {
        c.wait("map", "game_alias", Wait { key: "game_alias".into(), label: "Game type".into(), was: old.game_alias.clone(), now: new.game_alias.clone(), ..Default::default() });
    }
    if old.max_players != new.max_players {
        c.wait("restart", "max_players", Wait { key: "s:max_players".into(), label: "Max players".into(), was: old.max_players.to_string(), now: new.max_players.to_string(), ..Default::default() });
    }
    if old.sharptimer != new.sharptimer {
        c.live.push(TIMER.into());   // shown or hidden at once (servers.rs send_sharptimer)
    }
    let own = new.cvars.iter().any(|(k, _)| k == "mp_match_restart_delay") || new.commands.iter().any(|l| l.starts_with("mp_match_restart_delay"));
    c.playlist(&old.playlist, &new.playlist, own);
    c
}

// ------------------------------------------------------------------ loading modes

/// Built-in modes plus `<data>/modes/<folder>/mode.toml`. A user mode with a built-in's id is skipped.
pub fn load_modes(data_dir: &Path) -> (Vec<Mode>, Vec<String>) {
    let mut modes: Vec<Mode> = BUILTIN.iter().map(|(id, t)| parse_mode(t, "builtin", None).unwrap_or_else(|e| panic!("built-in mode {id}: {e}"))).collect();
    let mut errors = Vec::new();
    if let Ok(rd) = std::fs::read_dir(user_modes_dir(data_dir)) {
        let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.join("mode.toml").is_file()).collect();
        dirs.sort();
        for d in dirs {
            let f = d.join("mode.toml");
            match std::fs::read_to_string(&f).map_err(|e| e.to_string()).and_then(|t| parse_mode(&t, "user", Some(d.clone()))) {
                Ok(m) if modes.iter().any(|x| x.id == m.id) => errors.push(format!("{}: id {} is already used", f.display(), m.id)),
                Ok(m) => modes.push(m),
                Err(e) => errors.push(format!("{}: {e}", f.display())),
            }
        }
    }
    (modes, errors)
}

pub fn user_modes_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("modes")
}

// ------------------------------------------------------------------ presets

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub mode: String,
    #[serde(default)]
    pub values: Map<String, Value>,
    /// None: the starting point's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_players: Option<u16>,
    /// Server settings from the catalog (cvar -> value) that differ from the starting point's.
    #[serde(default)]
    pub overrides: Map<String, Value>,
    /// The preset's own console lines, run after the gamemode's commands. `//` lines are comments.
    #[serde(default)]
    pub commands: Vec<String>,
    #[serde(default)]
    pub playlist: Playlist,
    #[serde(default)]
    pub created: u64,
    #[serde(default)]
    pub last_used: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistMap {
    /// Stock map name or Workshop ID, with "@wingman" for the Wingman version (game_map, map_alias).
    pub map: String,
    /// Workshop title, for display.
    #[serde(default)]
    pub title: String,
}

/// Maps the server goes through. With maps, the preset starts on the first (a random one with shuffle) instead of the
/// gamemode's map setting.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Playlist {
    pub maps: Vec<PlaylistMap>,
    pub shuffle: bool,
    /// Minutes on each map before the manager changes to the next; 0 = only by hand or at match end.
    pub minutes: u32,
    /// Change to the next map when a match ends (the CaptureThrows plugin reports it).
    pub match_end: bool,
    /// With match_end: the players vote for the next map from the playlist (the plugin runs the vote, !1 to !5)
    /// instead of the manager taking the next one. CS2's own end-of-match vote only offers its map group, so it is off.
    pub vote: bool,
    /// Instead of all that: a versus series between two teams, who pick their maps from the list (the plugin runs it and
    /// changes the map).
    pub draft: bool,
    /// How long that vote runs (or a draft pick may take), in seconds.
    pub vote_seconds: u32,
    /// The series: players per team (1 to 5) and best of 1, 3 or 5 maps.
    pub team_size: u32,
    pub best_of: u32,
    /// The maps are drawn from the list instead of picked by the teams.
    pub random_maps: bool,
    /// Minutes a match waits for someone who is not there; then the players vote on waiting, playing on or giving up.
    pub wait_minutes: u32,
    /// Series after series: a bracket with a losers' bracket (tournament.rs). The grand final has a best of of its own;
    /// with second_final the winners' bracket's team has to lose twice there too.
    pub tournament: bool,
    pub final_best_of: u32,
    pub second_final: bool,
    /// The tournament's teams are drawn from everyone who entered.
    pub random_teams: bool,
    /// Bots take the free places of a team that is short of players.
    pub fill_teams: bool,
}

/// Plugin cvars that follow the playlist, not a setting of their own.
const PLAYLIST_CVARS: [&str; 8] = ["cs2m_vote_seconds", "cs2m_draft", "cs2m_team_size", "cs2m_best_of", "cs2m_random_maps", "cs2m_wait_minutes", "cs2m_tournament", "cs2m_fill_teams"];

/// Maps a draft needs in the list: what a best of 3 picks. A best of 5 needs 6; the plugin and the UI say so.
pub const DRAFT_MAPS: usize = 4;

/// While a draft runs the map, CS2 must not change it by itself after a match.
/// Its restart ends the end screen: only then do keys and bots work again, and the plugin goes on (Versus.cs, Phase.Over).
pub const DRAFT_LINES: [(&str, &str); 3] = [("mp_endmatch_votenextmap", "0"), ("mp_match_end_restart", "1"), ("mp_match_restart_delay", "8")];

/// Unless it says otherwise, a playlist has the players vote for the next map when a match ends.
impl Default for Playlist {
    fn default() -> Self {
        Playlist { maps: vec![], shuffle: false, minutes: 0, match_end: true, vote: true, draft: false, vote_seconds: 25, team_size: 1, best_of: 3, random_maps: false, wait_minutes: 3, tournament: false, final_best_of: 3, second_final: false, random_teams: false, fill_teams: false }
    }
}

impl Playlist {
    /// The players choose the next map, at match end and when the time per map is up.
    pub fn votes(&self) -> bool {
        self.match_end && self.vote && !self.draft && self.maps.len() > 1
    }

    /// Two players draft their maps from it.
    pub fn drafts(&self) -> bool {
        self.draft && self.maps.len() >= DRAFT_MAPS
    }

    /// What the plugin has to know of a series.
    pub fn series(&self) -> [(&'static str, u32); 6] {
        [("cs2m_team_size", self.team_size), ("cs2m_best_of", self.best_of), ("cs2m_random_maps", self.random_maps as u32), ("cs2m_wait_minutes", self.wait_minutes), ("cs2m_tournament", self.tournament as u32), ("cs2m_fill_teams", (self.fill_teams && self.team_size > 1) as u32)]
    }

    /// The tournament part of the settings, whether it is on or not.
    pub fn tournament_settings(&self) -> crate::tournament::Settings {
        crate::tournament::Settings { team_size: self.team_size, best_of: self.best_of, final_best_of: self.final_best_of, second_final: self.second_final, random_teams: self.random_teams && self.team_size > 1, fill_teams: self.fill_teams && self.team_size > 1 }
    }

    /// The tournament's settings, when this list has one.
    pub fn tournament(&self) -> Option<crate::tournament::Settings> {
        (self.drafts() && self.tournament).then(|| self.tournament_settings())
    }
}

/// Two server settings that are part of the map list now (older saves and exports have them as overrides).
pub fn moved_settings(overrides: &mut Map<String, Value>, pl: &mut Playlist) -> bool {
    let mut take = |k: &str| overrides.remove(k).map(|v| v.as_u64().unwrap_or(0) as u32);
    let (secs, mins) = (take("cs2m_vote_seconds"), take("mp_timelimit"));
    if let Some(n) = secs.filter(|n| *n > 0) {
        pl.vote_seconds = n.clamp(10, 120);
    }
    if let Some(n) = mins.filter(|_| pl.minutes == 0) {
        pl.minutes = n.min(1440);
    }
    secs.is_some() || mins.is_some()
}

// ------------------------------------------------------------------ server settings, commands, playlist

/// The server settings every preset has (catalog.toml). The setting id is the cvar.
pub fn catalog() -> &'static [Setting] {
    static C: std::sync::OnceLock<Vec<Setting>> = std::sync::OnceLock::new();
    C.get_or_init(|| include_str!("../catalog.toml").parse::<toml::Table>().map_err(|e| e.to_string()).and_then(|t| parse_settings(&t)).unwrap_or_else(|e| panic!("catalog.toml: {e}")))
}

/// Something set_extras takes in `overrides`.
pub fn is_setting(k: &str) -> bool {
    catalog_setting(k).is_some() || matches!(k, "mp_roundtime_defuse" | "mp_timelimit" | "cs2m_vote_seconds")
}

fn catalog_setting(cvar: &str) -> Option<&'static Setting> {
    catalog().iter().find(|s| s.id == cvar)
}

/// A cvar (or setting named after one) that holds a password.
pub fn is_password(name: &str) -> bool {
    matches!(name.trim_matches('"').to_ascii_lowercase().as_str(), "sv_password" | "rcon_password" | "tv_password" | "tv_relaypassword" | "sv_setsteamaccount")
}

/// A mode.toml without passwords, for giving away. The text stays as it is when it has none.
pub fn without_passwords(text: &str) -> String {
    let Ok(mut t) = text.parse::<toml::Table>() else { return text.to_string() };
    let mut changed = false;
    let mut blank = |v: &mut toml::Value| {
        if v.as_str().is_some_and(|s| !s.is_empty() && !s.starts_with('{')) {
            *v = toml::Value::String(String::new());
            changed = true;
        }
    };
    if let Some(c) = t.get_mut("cvars").and_then(toml::Value::as_table_mut) {
        c.iter_mut().filter(|(k, _)| is_password(k)).for_each(|(_, v)| blank(v));
    }
    if let Some(s) = t.get_mut("settings").and_then(toml::Value::as_table_mut) {
        s.iter_mut().filter(|(k, _)| is_password(k)).filter_map(|(_, v)| v.get_mut("default")).for_each(blank);
    }
    if changed { toml::to_string(&t).unwrap_or_default() } else { text.to_string() }
}

/// Checks overrides strictly (for saving): every key must be in the catalog. Null removes a key.
pub fn normalize_overrides(v: &Map<String, Value>) -> Result<Map<String, Value>, String> {
    let mut out = Map::new();
    for (k, x) in v {
        let s = catalog_setting(k).ok_or_else(|| format!("{k} is not one of the server settings the manager knows; add it as a command instead"))?;
        if !x.is_null() {
            out.insert(k.clone(), check(s, x).map_err(|e| format!("{}: {e}", s.label))?);
        }
    }
    Ok(out)
}

/// Saved overrides that no longer fit the catalog are dropped (with a note), not fatal.
fn overrides_saved(v: &Map<String, Value>) -> (Map<String, Value>, Vec<String>) {
    let mut out = Map::new();
    let mut notes = Vec::new();
    for (k, x) in v {
        match catalog_setting(k).map(|s| check(s, x)) {
            Some(Ok(x)) => { out.insert(k.clone(), x); }
            _ => notes.push(format!("server setting {k} = {x} is not valid any more; left out")),
        }
    }
    (out, notes)
}

fn is_comment(line: &str) -> bool {
    let t = line.trim();
    t.is_empty() || t.starts_with("//")
}

/// One console line: a command or cvar name, then arguments. Quotes must pair up; no `;` (one command per line),
/// backslashes or control characters.
pub fn valid_command(line: &str) -> Result<(), String> {
    let t = line.trim();
    if is_comment(t) {
        return if t.len() <= 200 && !t.chars().any(char::is_control) { Ok(()) } else { Err("comment too long".into()) };
    }
    if t.len() > 200 {
        return Err(format!("{t:.40}…: at most 200 characters"));
    }
    if t.chars().any(|c| c == ';' || c == '\\' || c.is_control()) {
        return Err(format!("{t}: one command per line, without ; or backslashes"));
    }
    if t.matches('"').count() % 2 != 0 {
        return Err(format!("{t}: a quote is not closed"));
    }
    if !t.split_whitespace().next().is_some_and(valid_cvar_name) {
        return Err(format!("{t}: must start with a command or cvar name (letters, digits, _)"));
    }
    Ok(())
}

/// Trims lines, drops empty ones and checks the rest.
pub fn normalize_commands(lines: &[Value]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for l in lines {
        let t = l.as_str().ok_or("commands must be text lines")?.trim();
        if t.is_empty() {
            continue;
        }
        valid_command(t)?;
        out.push(t.to_string());
    }
    if out.len() > 100 {
        return Err("at most 100 command lines".into());
    }
    Ok(out)
}

pub fn normalize_playlist(p: &Playlist) -> Result<Playlist, String> {
    if p.maps.len() > 300 {
        return Err("a playlist holds at most 300 maps".into());
    }
    if p.minutes > 1440 {
        return Err("minutes per map: 0 to 1440".into());
    }
    if !(10..=120).contains(&p.vote_seconds) {
        return Err("the map vote runs 10 to 120 seconds".into());
    }
    if !(1..=5).contains(&p.team_size) || ![1, 3, 5].contains(&p.best_of) || ![1, 3, 5].contains(&p.final_best_of) {
        return Err("a series is 1 to 5 players per team, best of 1, 3 or 5".into());
    }
    if !(1..=15).contains(&p.wait_minutes) {
        return Err("a match waits 1 to 15 minutes for a player".into());
    }
    // The teams pick one map more than can be needed. An empty list gets the starting point's maps.
    let need = DRAFT_MAPS.max(if p.best_of == 5 || (p.tournament && p.final_best_of == 5) { 6 } else { 0 });
    if p.draft && (1..need).contains(&p.maps.len()) {
        return Err(format!("the teams picking the maps needs at least {need} maps in the list"));
    }
    let mut maps = Vec::new();
    for m in &p.maps {
        let map = m.map.trim().to_string();
        if !valid_map(&map) {
            return Err(format!("playlist: {map:?} is not a map name or Workshop ID"));
        }
        let title: String = m.title.chars().filter(|c| !c.is_control()).take(100).collect();
        maps.push(PlaylistMap { map, title: title.trim().to_string() });
    }
    let mut p = Playlist { maps, ..p.clone() };
    if p.draft {
        // The series decides when the map changes.
        (p.match_end, p.vote, p.minutes) = (true, false, 0);
    }
    Ok(p)
}

pub fn valid_name(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty() && t.len() <= 60 && !t.chars().any(|c| c.is_control())
}

/// An id made from the name, unique among `taken`.
pub fn new_id(name: &str, taken: &[String]) -> String {
    let mut base: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    base = base.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    base.truncate(32);
    if base.is_empty() {
        base = "preset".into();
    }
    let mut id = base.clone();
    let mut n = 2;
    while taken.contains(&id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// The presets a fresh install starts with. Practice takes the map the manager was using before presets existed.

/// Puts `map` first in the list (moved there when it is already in it).
fn starts_on(pl: &mut Playlist, map: &str) {
    let e = match pl.maps.iter().position(|m| m.map == map) {
        Some(i) => pl.maps.remove(i),
        None => PlaylistMap { map: map.to_string(), title: String::new() },
    };
    pl.maps.insert(0, e);
}

/// Settings the starting points had of their own before they were server settings.
const MOVED: [(&str, &str); 28] = [
    ("bots", "bot_quota"),
    ("max_rounds", "mp_maxrounds"),
    ("overtime", "mp_overtime_enable"),
    ("round_time", "mp_roundtime"),
    ("freeze_time", "mp_freezetime"),
    ("trail", "sv_grenade_trajectory_prac_trailtime"),
    ("pip_preview", "sv_grenade_trajectory_prac_pipreview"),
    ("infinite_ammo", "sv_infinite_ammo"),
    ("buy_anywhere", "mp_buy_anywhere"),
    ("difficulty", "sv_airaccelerate"),
    ("movement", "sv_airaccelerate"),
    ("autobhop", "sv_autobunnyhopping"),
    ("train_hits", "cs2m_train_hits"),
    ("train_radius", "cs2m_train_radius"),
    ("train_flash_blind", "cs2m_train_flash_blind"),
    ("train_trail", "cs2m_train_trail"),
    ("train_mode", "cs2m_train_mode"),
    ("train_mode_jumps", "cs2m_train_mode_jumps"),
    ("train_mode_boosts", "cs2m_train_mode_boosts"),
    ("train_mode_wallbangs", "cs2m_train_mode_wallbangs"),
    ("train_miss_resets", "cs2m_train_miss_resets"),
    ("normal_movement", "cs2m_normal_movement"),
    ("sharptimer", TIMER),
    ("st_timer", "sharptimer_enable_timer_hud"),
    ("st_speed", "sharptimer_enable_velocity_hud"),
    ("st_keys", "sharptimer_enable_keys_hud"),
    ("st_sync", "sharptimer_enable_strafesync_hud"),
    ("st_mapinfo", "sharptimer_enable_map_name_hud"),
];

/// Server settings that belong to the whole server now (servers.rs), not to a gamemode.
pub const SERVER_WIDE: [&str; 4] = ["hostname", "sv_password", "sv_visiblemaxplayers", "sv_hibernate_when_empty"];

/// Two pairs of settings said the same thing: "Rounds never end" is Endless round now, "Warmup at the start" is Skip
/// warmup. Returns true when the endless round was set through its old name.
pub fn doubled_settings(o: &mut Map<String, Value>) -> bool {
    if o.remove("mp_warmup_online_enabled").is_some_and(|v| !is_on(&cvar_text(&v))) {
        o.entry("cs2m_no_warmup").or_insert(json!(true));
    }
    let Some(v) = o.remove("mp_ignore_round_win_conditions") else { return false };
    o.entry("cs2m_endless_round").or_insert(json!(is_on(&cvar_text(&v))));
    true
}

/// Brings a gamemode into today's form: settings saved under an older name become server settings, a map saved in a map
/// setting goes to the front of the map list, an empty list gets the starting point's maps, and what only repeats the
/// starting point is left out, so the gamemode follows it. Returns true when it changed anything.
pub fn tidy(p: &mut Preset, mode: &Mode) -> bool {
    let before = p.clone();
    moved_settings(&mut p.overrides, &mut p.playlist);
    let old: Vec<String> = p.values.keys().filter(|k| !mode.settings.iter().any(|s| s.id == **k)).cloned().collect();
    for k in old {
        let Some(v) = p.values.remove(&k) else { continue };
        let n = v.as_u64().and_then(|n| u32::try_from(n).ok());
        match k.as_str() {
            "map" => {
                if let Some(m) = v.as_str().map(str::trim).filter(|m| valid_map(m)) {
                    starts_on(&mut p.playlist, m);
                }
            }
            "max_players" => p.max_players = p.max_players.or(n.filter(|n| (1..=64).contains(n)).map(|n| n as u16)),
            "team_size" => p.playlist.team_size = n.filter(|n| (1..=5).contains(n)).unwrap_or(1),
            "best_of" => p.playlist.best_of = n.filter(|n| matches!(n, 1 | 3 | 5)).unwrap_or(3),
            _ => {
                let id = MOVED.iter().find(|(o, _)| *o == k).map_or(k.as_str(), |(_, id)| id);
                // At its default and not set by the starting point: it was saved only because every value was.
                let set = |s: &Setting| check(s, &v).is_ok_and(|v| v != s.default) || mode.cvars.iter().any(|(c, _)| c == id);
                if catalog_setting(id).is_some_and(|s| check(s, &v).is_ok() && set(s)) {
                    p.overrides.entry(id.to_string()).or_insert(v);
                }
            }
        }
    }
    // Round time was two settings; most maps are bomb maps.
    if let Some(v) = p.overrides.remove("mp_roundtime_defuse") {
        p.overrides.insert("mp_roundtime".into(), v);
    }
    if doubled_settings(&mut p.overrides) && p.overrides["cs2m_endless_round"] == json!(false) && !mode.cvars.iter().any(|(k, _)| k == "cs2m_endless_round") {
        p.overrides.remove("cs2m_endless_round"); // off is what it is anyway
    }
    let mut keep = Map::new();
    for (k, v) in std::mem::take(&mut p.overrides) {
        let Some(s) = catalog_setting(&k).filter(|_| !is_locked(mode, &k)) else { continue };
        // Saved in an older form (true/false for what is a choice now); one that does not fit stays (plan leaves it out, with a note).
        let v = check(s, &v).unwrap_or(v);
        let base = mode.cvars.iter().find(|(c, _)| *c == k).map(|(_, t)| t.clone());
        if base != Some(cvar_text(&v)) {
            keep.insert(k, v);
        }
    }
    p.overrides = keep;
    p.max_players = p.max_players.filter(|n| *n != mode.launch.max_players);
    p.game_alias = p.game_alias.take().filter(|a| *a != mode.launch.game_alias && !is_locked(mode, "game_alias"));
    if p.playlist.maps.is_empty() && !mode.playlist.maps.is_empty() {
        p.playlist = Playlist { team_size: p.playlist.team_size, best_of: p.playlist.best_of, ..mode.playlist.clone() };
    }
    // A best of 5 needs more maps than an older version asked for.
    if p.playlist.draft && p.playlist.best_of == 5 && p.playlist.maps.len() < 6 {
        p.playlist.best_of = 3;
    }
    *p != before
}

/// tidy for a whole list (presets.json at startup).
pub fn tidy_all(list: &mut [Preset], modes: &[Mode]) -> bool {
    let mut changed = false;
    for p in list.iter_mut() {
        if let Some(m) = modes.iter().find(|m| m.id == p.mode) {
            changed |= tidy(p, m);
        }
    }
    changed
}

/// The gamemodes a new install starts with, snapshotted with scripts/snapshot-defaults.sh into
/// defaults/gamemodes.json. Practice starts on the profile's old map when there is one; settings the catalog no
/// longer knows are left out.
pub fn starter_presets(legacy_map: &str, now: u64) -> Vec<Preset> {
    let mut list: Vec<Preset> = serde_json::from_str(include_str!("../defaults/gamemodes.json")).unwrap_or_else(|e| panic!("defaults/gamemodes.json: {e}"));
    for p in &mut list {
        p.created = now;
        p.last_used = 0;
        p.overrides.retain(|k, v| catalog_setting(k).is_some_and(|s| check(s, v).is_ok()));
        if p.id == "practice" && valid_map(legacy_map) && !is_workshop(legacy_map) {
            starts_on(&mut p.playlist, legacy_map);
        }
    }
    list
}

// ------------------------------------------------------------------ server files

fn upsert_block(text: &str, line: &str) -> String {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let block = format!("{BLOCK_BEGIN}{nl}{line}{nl}{BLOCK_END}");
    if let (Some(a), Some(b)) = (text.find(BLOCK_BEGIN), text.find(BLOCK_END)) {
        if a < b {
            return format!("{}{block}{}", &text[..a], &text[b + BLOCK_END.len()..]);
        }
    }
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(nl);
    }
    out.push_str(&block);
    out.push_str(nl);
    out
}

pub(crate) fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("cs2m-tmp");
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| format!("could not write {}: {e}", path.display()))
}

/// Writes cfg/cs2m/active.cfg (empty of settings when no preset is used, so an older preset's cvars do not linger)
/// and cs2m/resets.cfg, and makes sure server.cfg execs both and gamemode_<alias>_server.cfg execs active.cfg.
/// server.cfg also sets the game type: leaving a Workshop map puts the old one back while the next map loads, after
/// any console command could, and server.cfg runs after that but before the map's entities spawn (seen on a real
/// server: Inferno came up with its Wingman spawns). CS2 has picked the old type's cfg by then, so the right one is run here.
pub fn write_server_files(install_dir: &Path, game_alias: &str, plan: Option<&Plan>) -> Result<(), String> {
    let cfg = install_dir.join("game/csgo/cfg");
    let body = match plan {
        Some(p) => p.cfg(),
        None => "// Written by CS2//MGR: no preset is active, so nothing is set here.\n".into(),
    };
    write_atomic(&cfg.join("cs2m/active.cfg"), &body)?;
    write_atomic(&cfg.join("cs2m/resets.cfg"), &plan.map_or_else(|| "// Written by CS2//MGR: nothing to reset.\n".to_string(), Plan::resets_cfg))?;
    let st = match plan {
        Some(p) => crate::addons::sharptimer_values(p.sharptimer, &p.cvars),
        None => crate::addons::sharptimer_values(false, &[]),
    };
    crate::addons::write_sharptimer_config(&install_dir.join("game/csgo"), &st)?;
    for f in ["server.cfg".to_string(), format!("{}_server.cfg", mode_cfg(game_alias))] {
        let p = cfg.join(&f);
        let old = std::fs::read_to_string(&p).unwrap_or_default();
        let line = if f == "server.cfg" {
            let ((t, m), c) = (game_type_mode(game_alias), mode_cfg(game_alias));
            format!("game_type {t}\ngame_mode {m}\nexec cs2m/resets.cfg\nexec {c}.cfg\nexec {c}_server.cfg")
        } else {
            "exec cs2m/active.cfg".to_string()
        };
        let new = upsert_block(&old, &line);
        if new != old {
            write_atomic(&p, &new)?;
        }
    }
    Ok(())
}

/// The playlist entry a player means (`/map mirage`, `/map kitsune`). An exact name or title beats one without its
/// prefix ("de_", "surf_", a title's first word), which beats a part of one (3 letters or more). Several different
/// maps at the best level: Err with them; none: Err(empty).
pub fn find_map(query: &str, maps: &[PlaylistMap]) -> Result<usize, Vec<usize>> {
    fn compact(s: &str) -> String {
        s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
    }
    fn rest(s: &str) -> &str {
        s.split_once(|c: char| c == '_' || c == ' ').map(|(_, r)| r).unwrap_or("")
    }
    let q = compact(query);
    if q.is_empty() {
        return Err(vec![]);
    }
    let level = |m: &PlaylistMap| -> Option<u8> {
        let names: Vec<String> = [&m.map, &m.title].into_iter().filter(|n| !n.is_empty()).map(|n| n.to_lowercase()).collect();
        if names.iter().any(|n| compact(n) == q) {
            Some(0)
        } else if names.iter().any(|n| !rest(n).is_empty() && compact(rest(n)) == q) {
            Some(1)
        } else if q.len() >= 3 && names.iter().any(|n| compact(n).contains(&q)) {
            Some(2)
        } else {
            None
        }
    };
    let Some(best) = maps.iter().filter_map(level).min() else { return Err(vec![]) };
    let mut found: Vec<usize> = Vec::new();
    for (i, m) in maps.iter().enumerate() {
        if level(m) == Some(best) && !found.iter().any(|&f| maps[f].map == m.map) {
            found.push(i);
        }
    }
    if found.len() == 1 { Ok(found[0]) } else { Err(found) }
}

#[cfg(test)]
mod find_map_tests {
    use super::*;
    fn m(map: &str, title: &str) -> PlaylistMap {
        PlaylistMap { map: map.into(), title: title.into() }
    }

    #[test]
    fn finds_playlist_maps_by_what_players_type() {
        let maps = ["de_ancient", "de_ancient_night", "de_dust2", "de_inferno", "de_mirage", "cs_office"].iter().map(|s| m(s, ""))
            .chain([m("3076153623", "surf_kitsune"), m("3121168339", "Grotto KZ")]).collect::<Vec<_>>();
        let at = |q: &str| find_map(q, &maps).map(|i| maps[i].map.clone());
        assert_eq!(at("mirage").unwrap(), "de_mirage");
        assert_eq!(at("Inferno").unwrap(), "de_inferno");
        assert_eq!(at("de_inferno").unwrap(), "de_inferno");
        assert_eq!(at("dust 2").unwrap(), "de_dust2");
        assert_eq!(at("ancient").unwrap(), "de_ancient");
        assert_eq!(at("ancient night").unwrap(), "de_ancient_night");
        assert_eq!(at("kitsune").unwrap(), "3076153623");
        assert_eq!(at("3076153623").unwrap(), "3076153623");
        assert_eq!(at("grotto").unwrap(), "3121168339");
        assert_eq!(at("offi").unwrap(), "cs_office");
        assert_eq!(at("nuke"), Err(vec![]));
        assert_eq!(at("an"), Err(vec![]));
        assert_eq!(at("  "), Err(vec![]));
        let two = [m("1", "surf_beginner"), m("2", "bhop_beginner"), m("1", "surf_beginner")];
        assert_eq!(find_map("beginner", &two), Err(vec![0, 1]));
        let two = [m("1", "surf_kitsune"), m("2", "surf_kitsune_2")];
        assert_eq!(find_map("kitsune", &two), Ok(0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_made_before_server_settings_still_load() {
        // What the old rules editor wrote: every server setting a setting of its own, launch options as {settings}.
        let text = "id = \"dm\"\nname = \"Headshot DM\"\nmade_with = \"cs2-mgr\"\n\
[settings.map]\ntype = \"map\"\ndefault = \"de_nuke\"\n[settings.max_players]\ntype = \"int\"\nmin = 1\nmax = 64\ndefault = 12\n\
[settings.sv_gravity]\ntype = \"float\"\ndefault = 400.0\napply = \"live\"\n[settings.mp_roundtime_defuse]\ntype = \"float\"\ndefault = 3\n\
[settings.knives]\ntype = \"bool\"\ndefault = true\napply = \"live\"\n\
[cvars]\nsv_gravity = \"{sv_gravity}\"\nmp_roundtime_defuse = \"{mp_roundtime_defuse}\"\nmp_some_knives = \"{knives}\"\n\
[launch]\ngame_alias = \"deathmatch\"\nmap = \"{map}\"\nmax_players = \"{max_players}\"\nsharptimer = \"1\"\n";
        let m = parse_mode(text, "user", None).unwrap();
        assert_eq!(m.settings.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["knives"], "only what is not a server setting stays its own");
        assert_eq!((m.launch.max_players, m.launch.game_alias.as_str(), m.playlist.maps[0].map.as_str()), (12, "deathmatch", "de_nuke"));
        let mut p = preset("dm", json!({ "map": "", "max_players": 20, "sv_gravity": 300.0, "knives": false, "mp_roundtime_defuse": 3 }));
        assert!(tidy(&mut p, &m));
        assert_eq!((p.max_players, p.overrides.get("sv_gravity"), p.values.len()), (Some(20), Some(&json!(300.0)), 1));
        let plan = plan(&m, &p).unwrap();
        let cfg = plan.cfg();
        assert!(plan.sharptimer && cfg.contains("sv_gravity \"300\"") && cfg.contains("mp_some_knives \"0\"") && cfg.contains("mp_roundtime_defuse \"3\""), "{cfg}");
        assert!(!cfg.contains("cs2m_sharptimer"), "the timer switch is not a cvar");
    }

    fn modes() -> Vec<Mode> {
        let (m, e) = load_modes(Path::new("/nonexistent"));
        assert!(e.is_empty());
        m
    }
    fn mode(id: &str) -> Mode {
        modes().into_iter().find(|m| m.id == id).unwrap()
    }
    fn preset(mode: &str, v: Value) -> Preset {
        Preset { id: "p".into(), name: "P".into(), mode: mode.into(), values: v.as_object().unwrap().clone(), ..Default::default() }
    }
    /// A gamemode on `mode` with maps and server settings.
    fn game(mode: &str, maps: &[&str], set: Value) -> Preset {
        let maps = maps.iter().map(|m| PlaylistMap { map: m.to_string(), title: String::new() }).collect();
        Preset { overrides: normalize_overrides(set.as_object().unwrap()).unwrap(), playlist: Playlist { maps, ..Default::default() }, ..preset(mode, json!({})) }
    }

    #[test]
    fn prophunt_settings_reach_the_plugin() {
        let m = mode("prophunt");
        let p = Preset { id: "ph".into(), name: "Prophunt".into(), mode: "prophunt".into(), values: json!({ "knife": false, "hide_time": 30, "taunts": false }).as_object().cloned().unwrap(), ..Default::default() };
        let plan = plan(&m, &p).unwrap();
        let cfg = plan.cfg();
        for line in ["cs2m_ph \"1\"", "cs2m_ph_knife \"0\"", "cs2m_ph_hidetime \"30\"", "cs2m_ph_forcetaunt \"0\"", "cs2m_ph_tagrenade \"1\"", "cs2m_ph_roundtime \"6\"", "sv_hibernate_when_empty \"0\""] {
            assert!(cfg.contains(line), "{line} missing:\n{cfg}");
        }
        assert_eq!(plan.playlist.maps.len(), 5, "plays the rules' maps");
        assert!(plan.playlist.match_end && plan.playlist.vote && cfg.contains("mp_endmatch_votenextmap \"0\""), "players vote at match end; CS2's own vote is off");
        assert!(cfg.contains("mp_match_restart_delay \"35\""), "the end screen outlasts the vote");
    }

    #[test]
    fn gamemodes_get_their_rules_maps() {
        let modes: Vec<Mode> = BUILTIN.iter().map(|(_, t)| parse_mode(t, "builtin", None).unwrap()).collect();
        let mut list = vec![
            Preset { id: "ph".into(), name: "Prophunt".into(), mode: "prophunt".into(), ..Default::default() },
            Preset { playlist: Playlist { maps: vec![PlaylistMap { map: "3070321829".into(), title: "surf_beginner".into() }], ..Default::default() }, id: "surf".into(), name: "Surf".into(), mode: "surf".into(), ..Default::default() },
        ];
        assert!(tidy_all(&mut list, &modes));
        assert_eq!(list[0].playlist.maps.len(), 5, "Prophunt's own list is the rules' five maps");
        assert!(list[0].playlist.match_end && list[0].playlist.vote);
        assert_eq!(list[1].playlist.maps.len(), 1, "a gamemode with its own maps keeps them");
        // A map saved in the old map setting goes to the front of the list, once.
        let maps = |p: &Preset| p.playlist.maps.iter().map(|m| m.map.clone()).collect::<Vec<_>>();
        let mut old = vec![preset("practice", json!({ "map": "de_nuke" })), preset("practice", json!({ "map": "de_nuke" })), preset("competitive", json!({}))];
        old[1].playlist.maps = ["de_mirage", "de_nuke"].map(|m| PlaylistMap { map: m.into(), title: "".into() }).to_vec();
        assert!(tidy_all(&mut old, &modes));
        assert_eq!((maps(&old[0]), maps(&old[1]), maps(&old[2])), (vec!["de_nuke".into()], vec!["de_nuke".into(), "de_mirage".into()], vec!["de_dust2".into()]));
        assert!(old[0].values.is_empty());
        assert_eq!(plan(&mode("practice"), &old[1]).unwrap().map, "de_nuke");
        assert!(!tidy_all(&mut old, &modes));
        assert!(!tidy_all(&mut list, &modes), "nothing to fill the second time");
    }

    #[test]
    fn wingman_versions_are_maps_of_their_own() {
        let w = PlaylistMap { map: "de_inferno@wingman".into(), title: "".into() };
        assert!(valid_map(&w.map) && !valid_map("de_inferno@rush") && !valid_map("@wingman") && is_workshop("3483894219@wingman"));
        assert_eq!((game_map(&w.map), map_alias(&w.map).as_deref(), map_label(&w).as_str()), ("de_inferno", Some("wingman"), "de_inferno (Wingman)"));
        assert_eq!(crate::servers::changelevel("3483894219@wingman"), "host_workshop_map 3483894219");
        let both = [w, PlaylistMap { map: "de_inferno".into(), title: "".into() }];
        assert_eq!((find_map("inferno", &both), find_map("inferno wingman", &both)), (Ok(1), Ok(0)));
    }

    #[test]
    fn shipped_gamemodes_are_valid() {
        let list = starter_presets("de_nuke", 7);
        assert!(!list.is_empty());
        for p in &list {
            let m = mode(&p.mode);
            let (_, notes) = normalize_saved(&m, &p.values);
            assert!(notes.is_empty(), "{}: {notes:?}", p.id);
            normalize_overrides(&p.overrides).unwrap_or_else(|e| panic!("{}: {e}", p.id));
            plan(&m, p).unwrap_or_else(|e| panic!("{}: {e}", p.id));
            assert_eq!(p.created, 7);
            let mut t = p.clone();
            tidy(&mut t, &m);
            assert_eq!((t.values, t.overrides), (p.values.clone(), p.overrides.clone()), "{}: holds only what differs from its starting point", p.id);
        }
        assert_eq!(list.iter().find(|p| p.id == "practice").unwrap().playlist.maps[0].map, "de_nuke", "Practice starts on the profile's old map");
    }

    #[test]
    fn builtins_only_have_settings_no_other_gamemode_could_use() {
        let ids: Vec<String> = modes().iter().map(|m| m.id.clone()).collect();
        assert_eq!(ids, ["blank", "practice", "competitive", "casual", "surf", "kz", "prophunt", "versus"]);
        for m in modes() {
            assert_eq!(m.settings.len(), if m.id == "prophunt" { 11 } else { 0 }, "{}", m.id);
            // A starting point's value of a server setting is one the editor can show.
            for (k, v) in &m.cvars {
                if let Some(s) = catalog_setting(k) {
                    let j = match s.kind.as_str() { "bool" => json!(v == "1"), "string" => json!(v), "enum" => v.parse::<f64>().map_or(json!(v), |f| json!(f)), _ => json!(v.parse::<f64>().unwrap()) };
                    assert!(check(s, &j).is_ok(), "{}: {k} = {v}", m.id);
                }
            }
        }
    }

    #[test]
    fn saved_gamemodes_come_into_todays_form() {
        let mut p = preset("practice", json!({ "map": "de_nuke", "bots": 2, "infinite_ammo": true, "trail": 7, "train_mode": "medium", "train_hits": 5, "buy_anywhere": false }));
        p.overrides = json!({ "hostname": "X", "mp_roundtime_defuse": 5, "sv_cheats": true, "nope": 1 }).as_object().unwrap().clone();
        let m = mode("practice");
        assert!(tidy(&mut p, &m));
        assert!(p.values.is_empty());
        assert_eq!(json!(p.overrides), json!({ "bot_quota": 2, "sv_grenade_trajectory_prac_trailtime": 7, "cs2m_train_mode": "medium", "mp_buy_anywhere": false, "mp_roundtime": 5.0 }), "what the starting point says anyway is left out");
        assert!(!tidy(&mut p, &m), "nothing left to do");
        let cfg = plan(&m, &p).unwrap().cfg();
        for l in ["mp_roundtime \"5\"", "mp_roundtime_defuse \"5\"", "mp_roundtime_hostage \"5\"", "bot_quota \"2\"", "sv_infinite_ammo \"1\""] {
            assert!(cfg.contains(l), "{l} in {cfg}");
        }
        // Surf and KZ named the same thing differently; the timer's parts keep their values; slots follow when they are the same.
        let mut s = preset("surf", json!({ "difficulty": 800, "sharptimer": false, "st_mapinfo": false, "max_players": 16 }));
        tidy(&mut s, &mode("surf"));
        assert_eq!(json!(s.overrides), json!({ "sv_airaccelerate": 800.0, "cs2m_sharptimer": false, "sharptimer_enable_map_name_hud": false }));
        assert_eq!(s.max_players, None);
        let mut v = preset("versus", json!({ "team_size": 2, "best_of": 5, "round_time": 1.5, "freeze_time": 3 }));
        tidy(&mut v, &mode("versus"));
        assert_eq!((v.playlist.team_size, v.playlist.best_of, v.playlist.maps.len()), (2, 5, 7), "a series setting is part of the map list");
        assert_eq!(json!(v.overrides), json!({ "mp_roundtime": 1.5 }));
    }

    #[test]
    fn locked_settings_stay_the_games_own() {
        let m = mode("prophunt");
        let mut p = game("prophunt", &["3758986810"], json!({ "mp_roundtime": 3, "mp_maxrounds": 17 }));
        p.game_alias = Some("deathmatch".into());
        let was = plan(&m, &p).unwrap();
        assert!(was.game_alias == "casual" && !was.cfg().contains("mp_roundtime ") && was.cfg().contains("mp_maxrounds \"17\""));
        tidy(&mut p, &m);
        assert!(p.game_alias.is_none() && p.overrides.len() == 1);
        // A series wins over settings that would stop it, in any gamemode, and has room for everyone.
        let mut p = game("practice", &["aim_a", "aim_b", "aim_c", "aim_d"], json!({ "mp_respawn_on_death_t": true }));
        p.playlist = normalize_playlist(&Playlist { draft: true, team_size: 5, ..p.playlist }).unwrap();
        p.max_players = Some(4);
        let plan = plan(&mode("practice"), &p).unwrap();
        assert_eq!(plan.max_players, 10);
        for (k, v) in SERIES {
            assert!(plan.cvars.contains(&(k.to_string(), v.to_string())), "{k}");
        }
        assert!(!plan.cfg().contains("mp_roundtime"), "Practice's endless round is off in a series");
    }

    #[test]
    fn a_draft_runs_the_maps() {
        let m = mode("versus");
        let mut p = preset("versus", json!({ "max_rounds": 16 }));
        tidy(&mut p, &m);
        assert!(p.playlist.drafts() && !p.playlist.votes() && p.playlist.maps.len() >= DRAFT_MAPS);
        let was = plan(&m, &p).unwrap();
        let cfg = was.cfg();
        for l in ["cs2m_draft \"1\"", "cs2m_best_of \"3\"", "cs2m_team_size \"1\"", "cs2m_vote_seconds \"25\"", "mp_maxrounds \"16\"", "mp_warmup_pausetimer \"1\"", "mp_min_halftime_duration \"3\"", "mp_roundtime_hostage \"2\"", "mp_endmatch_votenextmap \"0\"", "mp_match_end_restart \"1\""] {
            assert!(cfg.contains(l), "{l} in {cfg}");
        }
        // Back to a vote while the server runs: the plugin is told, and the vote's lines come.
        p.playlist.draft = false;
        p.playlist.vote = true;
        let now = plan(&m, &p).unwrap();
        assert!(!now.cfg().contains("cs2m_draft"));
        let c = plan_changes(&m, &was, &now);
        assert!(c.console.contains(&"cs2m_draft \"0\"".to_string()) && c.console.contains(&"mp_match_restart_delay \"35\"".to_string()), "{:?}", c.console);
        // Other numbers for the next series reach the plugin at once.
        let mut bigger = plan(&m, &Preset { playlist: Playlist { draft: true, team_size: 2, ..p.playlist.clone() }, ..p.clone() }).unwrap();
        bigger.max_players = was.max_players;
        let c = plan_changes(&m, &was, &bigger);
        assert!(c.console.contains(&"cs2m_team_size \"2\"".to_string()) && c.live == ["playlist"], "{c:?}");
        // Three maps are too few; a draft sets the rest itself.
        let maps = |n: usize| (0..n).map(|i| PlaylistMap { map: format!("aim_{i}"), title: String::new() }).collect::<Vec<_>>();
        let pl = |n| normalize_playlist(&Playlist { maps: maps(n), draft: true, minutes: 30, ..Default::default() });
        assert!(pl(3).unwrap_err().contains("at least 4"));
        assert!(normalize_playlist(&Playlist { maps: maps(5), draft: true, best_of: 5, ..Default::default() }).unwrap_err().contains("at least 6"));
        assert!(normalize_playlist(&Playlist { best_of: 2, ..Default::default() }).is_err());
        assert!(pl(0).is_ok());
        let ok = pl(4).unwrap();
        assert!(ok.minutes == 0 && !ok.vote && ok.match_end);
    }



    #[test]
    fn a_chosen_bot_difficulty_stays() {
        let m = mode("competitive");
        let (a, b) = (game("competitive", &["de_mirage"], json!({})), game("competitive", &["de_mirage"], json!({"bot_difficulty": 3})));
        assert!(!plan(&m, &a).unwrap().cfg().contains(BOT_ADJUST), "CS2's own way when nothing is chosen");
        assert!(plan(&m, &b).unwrap().cfg().contains("bot_difficulty \"3\"\nsv_auto_adjust_bot_difficulty \"0\"\n"));
        let c = preset_changes(&m, &a, &b);
        assert!(c.console.contains(&"sv_auto_adjust_bot_difficulty \"0\"".to_string()), "live too: {:?}", c.console);
        // The levels on top: CS2's Expert bots, the plugin does the rest.
        let top = game("competitive", &["de_mirage"], json!({"bot_difficulty": 5}));
        let cfg = plan(&m, &top).unwrap().cfg();
        assert!(cfg.contains("bot_difficulty \"3\"") && cfg.contains("cs2m_bot_skill \"2\""), "{cfg}");
        assert!(preset_changes(&m, &top, &b).console.contains(&"cs2m_bot_skill \"0\"".to_string()));
    }

    #[test]
    fn golden_practice_cfg() {
        let p = plan(&mode("practice"), &game("practice", &["de_mirage"], json!({"bot_quota": 2, "sv_grenade_trajectory_prac_trailtime": 5}))).unwrap();
        assert_eq!((p.map.as_str(), p.game_alias.as_str(), p.max_players, p.cheats.as_deref()), ("de_mirage", "competitive", 10, Some("1")));
        let want = "// Written by CS2//MGR for preset \"P\" (gamemode practice). Change the preset in CS2//MGR; this file is replaced.\n\
sv_cheats \"1\"\nmp_team_intro_type \"none\"\nsv_infinite_ammo \"1\"\nammo_grenade_limit_total \"5\"\nsv_grenade_trajectory_prac_trailtime \"5\"\n\
sv_grenade_trajectory_prac_pipreview \"1\"\nmp_buy_anywhere \"1\"\n\
mp_buytime \"9999\"\nmp_maxmoney \"60000\"\nmp_startmoney \"60000\"\nmp_freezetime \"0\"\n\
mp_limitteams \"0\"\nmp_autoteambalance \"0\"\nmp_respawn_on_death_ct \"1\"\nmp_respawn_on_death_t \"1\"\ncs2m_endless_round \"1\"\n\
cs2m_normal_movement \"1\"\ncs2m_no_warmup \"1\"\nbot_quota_mode \"normal\"\nbot_quota \"2\"\n\
mp_ignore_round_win_conditions \"1\"\nmp_roundtime \"60\"\nmp_roundtime_defuse \"60\"\nmp_roundtime_hostage \"60\"\nmp_warmup_end\n";
        assert_eq!(p.cfg(), want);
        // Endless round off (a server setting over the rules' 1): the game mode's own round; on again: live.
        let off = game("practice", &["de_mirage"], json!({"cs2m_endless_round": false}));
        let cfg = plan(&mode("practice"), &off).unwrap().cfg();
        assert!(cfg.contains("cs2m_endless_round \"0\"") && !cfg.contains("mp_ignore_round_win_conditions") && !cfg.contains("mp_roundtime"));
        let on = game("practice", &["de_mirage"], json!({}));
        let c = preset_changes(&mode("practice"), &off, &on);
        assert!(c.console.contains(&"mp_ignore_round_win_conditions \"1\"".to_string()) && c.console.contains(&"mp_roundtime \"60\"".to_string()), "{:?}", c.console);
        let c = preset_changes(&mode("practice"), &on, &off);
        assert_eq!(c.unset.iter().map(|u| u.cvar.as_str()).collect::<Vec<_>>(), ENDLESS_ROUND.map(|(k, _)| k), "turning it off: the game mode's round at the next map");
    }

    #[test]
    fn settings_that_were_there_twice_become_one() {
        let one = |id: &str, o: Value| {
            let mut p = Preset { overrides: o.as_object().unwrap().clone(), ..game(id, &["de_mirage"], json!({})) };
            tidy(&mut p, &mode(id));
            Value::Object(p.overrides)
        };
        assert_eq!(one("competitive", json!({"mp_ignore_round_win_conditions": true, "mp_warmup_online_enabled": false})), json!({"cs2m_endless_round": true, "cs2m_no_warmup": true}));
        assert_eq!(one("competitive", json!({"mp_ignore_round_win_conditions": false, "mp_warmup_online_enabled": true})), json!({}));
        assert_eq!(one("surf", json!({"mp_ignore_round_win_conditions": false})), json!({"cs2m_endless_round": false}), "Surf starts with it on");
        // Surf and KZ plan the round they always had.
        for id in ["surf", "kz"] {
            let c = plan(&mode(id), &game(id, &["de_mirage"], json!({}))).unwrap().cvars;
            assert!(ENDLESS_ROUND.iter().all(|(k, v)| c.contains(&(k.to_string(), v.to_string()))), "{id}: {c:?}");
        }
    }

    #[test]
    fn golden_surf_cfg_and_workshop() {
        let m = mode("surf");
        assert!(plan(&m, &preset("surf", json!({}))).unwrap_err().contains("is empty"));
        let was = game("surf", &["3070321829"], json!({"sv_airaccelerate": 800, "sv_autobunnyhopping": true}));
        let p = plan(&m, &was).unwrap();
        assert!(p.sharptimer && p.cfg().contains("sv_airaccelerate \"800\"\nsv_accelerate \"10\"\n") && p.cfg().contains("sv_autobunnyhopping \"1\"\n") && p.cfg().contains("cs2m_cmd_noclip \"0\""));
        assert_eq!(p.changelevel(), "host_workshop_map 3070321829");
        assert_eq!(p.game_alias, "casual");
        // SharpTimer takes other movement when a map loads; without it that is live. Its display changes at once.
        let c = preset_changes(&m, &was, &game("surf", &["3070321829"], json!({"sv_airaccelerate": 100, "sv_autobunnyhopping": true, "sharptimer_enable_keys_hud": false})));
        assert_eq!((c.map, c.live, c.console), (vec!["sv_airaccelerate".to_string()], vec!["sharptimer_enable_keys_hud".to_string()], vec![]));
        let off = |a: i32| game("surf", &["3070321829"], json!({"sv_airaccelerate": a, "cs2m_sharptimer": false, "sharptimer_enable_keys_hud": false}));
        assert!(!plan(&m, &off(100)).unwrap().cfg().contains("sharptimer"));
        assert_eq!(preset_changes(&m, &off(100), &off(200)).console, ["sv_airaccelerate \"200\""]);
        assert!(preset_changes(&m, &was, &off(800)).live.contains(&"cs2m_sharptimer".to_string()));
    }

    #[test]
    fn kz_plan() {
        let m = mode("kz");
        let cfg = plan(&m, &game("kz", &["3121168339"], json!({"sv_airaccelerate": 100}))).unwrap().cfg();
        assert!(cfg.contains("sv_airaccelerate \"100\"") && cfg.contains("sv_staminajumpcost \"0\"") && cfg.contains("cs2m_godmode \"1\""), "{cfg}");
        assert!(cfg.contains("sharptimer_checkpoints_enabled 1\n") && cfg.contains("cs2m_cmd_noclip \"0\""), "{cfg}");
        assert!(plan(&m, &game("kz", &["3121168339"], json!({}))).unwrap().cfg().contains("sv_airaccelerate \"12\""));
    }

    #[test]
    fn values_are_checked() {
        let m = mode("prophunt");
        let bad = |v: Value| normalize(&m, v.as_object().unwrap()).unwrap_err();
        assert!(bad(json!({"clones": 99})).contains("between"));
        assert!(bad(json!({"knife": "yes"})).contains("true or false"));
        let ok = normalize(&m, json!({"clones": 3.0, "junk": 1}).as_object().unwrap()).unwrap();
        assert_eq!(ok["clones"], json!(3));
        assert!(ok.get("junk").is_none());
        let bad = |v: Value| normalize_overrides(v.as_object().unwrap()).unwrap_err();
        assert!(bad(json!({"cs2m_train_mode": "expert"})).contains("options"));
        assert_eq!(normalize_overrides(json!({"sv_airaccelerate": 123}).as_object().unwrap()).unwrap()["sv_airaccelerate"], json!(123.0), "a number's named values are only shortcuts");
    }

    #[test]
    fn saved_values_that_no_longer_fit_are_adjusted_not_fatal() {
        let m = mode("prophunt");
        let mut p = preset("prophunt", json!({"clones": 50, "rerolls": "lots"}));
        p.overrides = json!({ "sv_gravity": -5 }).as_object().unwrap().clone();
        let plan = plan(&m, &p).unwrap();
        assert!(plan.cvars.contains(&("cs2m_ph_clones".into(), "10".into())), "clamped to the new max");
        assert!(plan.cvars.contains(&("cs2m_ph_rerolls".into(), "3".into())), "unusable value falls back to the default");
        assert_eq!(plan.notes.len(), 3);
    }

    #[test]
    fn change_classes_and_console_lines() {
        let m = mode("prophunt");
        let c = preset_changes(&m, &preset("prophunt", json!({})), &preset("prophunt", json!({"clones": 2})));
        assert_eq!((c.live, c.console), (vec!["clones".to_string()], vec!["cs2m_ph_clones \"2\"".to_string()]));
        let m = mode("practice");
        let a = game("practice", &["de_mirage"], json!({}));
        let mut b = game("practice", &["de_mirage"], json!({"bot_quota": 3, "cs2m_endless_round": false, "mp_roundtime": 4}));
        b.max_players = Some(20);
        b.game_alias = Some("casual".into());
        let mut c = preset_changes(&m, &a, &b);
        let mut live = c.live.clone();
        live.sort();
        assert_eq!(live, ["bot_quota", "cs2m_endless_round", "mp_roundtime"]);
        assert!(c.console.contains(&"mp_roundtime_hostage \"4\"".to_string()), "one setting, every kind of map: {:?}", c.console);
        assert_eq!((c.map.clone(), c.restart.clone()), (vec!["game_alias".to_string()], vec!["max_players".to_string()]));
        c.settle(&Default::default(), None);
        assert!(c.restart.contains(&"mp_ignore_round_win_conditions".to_string()));
        // Back again: the round time's three cvars wait as one setting.
        let mut c = preset_changes(&mode("competitive"), &game("competitive", &["de_mirage"], json!({"mp_roundtime": 4})), &game("competitive", &["de_mirage"], json!({})));
        let known = ENDLESS_ROUND.iter().map(|(k, _)| (k.to_string(), "1.92".to_string())).collect();
        assert_eq!(c.settle(&known, None).len(), 3);
        assert_eq!((c.map.len(), c.waits.len()), (1, 1));
    }

    #[test]
    fn bad_modes_are_rejected() {
        let base = "id = \"x\"\nname = \"X\"\n[launch]\ngame_alias = \"casual\"\nmap = \"de_dust2\"\n";
        assert!(parse_mode(base, "user", None).is_ok());
        assert!(parse_mode(&format!("{base}[cvars]\nsv_x = \"{{nope}}\"\n"), "user", None).unwrap_err().contains("not a setting"));
        assert!(parse_mode(&format!("{base}[cvars]\nsv_x = \"1; quit\"\n"), "user", None).is_err());
        assert!(parse_mode(&format!("{base}[commands]\nafter = [\"say hi; quit\"]\n"), "user", None).is_err());
        assert!(parse_mode(&base.replace("id = \"x\"", "id = \"../x\""), "user", None).is_err());
        assert!(parse_mode(&format!("{base}[locked]\nsv_nope = \"x\"\n"), "user", None).unwrap_err().contains("not a server setting"));
        assert!(parse_mode(&base.replace("casual", "zombies"), "user", None).unwrap_err().contains("game_alias"));
        assert!(parse_mode(&format!("{base}[settings.a]\ntype = \"int\"\ndefault = 5\nmax = 3\n"), "user", None).unwrap_err().contains("default"));
    }

    #[test]
    fn managed_block_is_replaced_not_duplicated() {
        let user = "hostname \"mine\"\n";
        let once = upsert_block(user, "exec cs2m/active.cfg");
        assert!(once.starts_with(user) && once.contains("exec cs2m/active.cfg"));
        assert_eq!(upsert_block(&once, "exec cs2m/active.cfg"), once);
        let edited = once.replace("exec cs2m/active.cfg", "exec something/else.cfg");
        assert_eq!(upsert_block(&edited, "exec cs2m/active.cfg"), once);
        assert_eq!(upsert_block("", "x"), format!("{BLOCK_BEGIN}\nx\n{BLOCK_END}\n"));
    }

    #[test]
    fn ids() {
        assert_eq!(new_id("Surf, skill!", &[]), "surf-skill");
        assert_eq!(new_id("Surf skill", &["surf-skill".into()]), "surf-skill-2");
        assert_eq!(new_id("!!!", &[]), "preset");
    }

    #[test]
    fn command_levels_read_old_bools_and_starters_fit() {
        let s = catalog_setting("cs2m_cmd_noclip").unwrap();
        assert_eq!(check(s, &json!(false)).unwrap(), json!(0));
        assert_eq!(check(s, &json!(true)).unwrap(), json!(1));
        assert_eq!(check(s, &json!(2)).unwrap(), json!(2));
        assert!(check(s, &json!(3)).is_err());
        let comp = starter_presets("de_dust2", 0).into_iter().find(|p| p.id == "competitive").unwrap();
        assert!(plan(&mode("competitive"), &comp).unwrap().cfg().contains("cs2m_cmd_god \"2\""));
        let mut old = vec![Preset { overrides: json!({ "cs2m_cmd_noclip": false, "cs2m_cmd_god": 2, "cs2m_cmd_route": false }).as_object().cloned().unwrap(), ..comp }];
        assert!(tidy_all(&mut old, &modes()));
        assert_eq!(old[0].overrides["cs2m_cmd_noclip"], json!(0));
        assert_eq!(old[0].overrides.len(), 1, "a removed setting goes, or the gamemode could not be saved; so does what Competitive says anyway");
        normalize_overrides(&old[0].overrides).unwrap();
    }

    #[test]
    fn shared_rules_have_no_passwords() {
        let t = "id = \"x\"\n# note\n[settings.sv_password]\ndefault = \"hunter2\"\n[cvars]\nsv_password = \"{sv_password}\"\nrcon_password = \"abc\"\nsv_gravity = \"800\"\n";
        let o = without_passwords(t);
        assert!(!o.contains("hunter2") && !o.contains("abc") && o.contains("{sv_password}") && o.contains("800"), "{o}");
        let plain = "id = \"x\"\n# note\n[cvars]\nsv_gravity = \"800\"\n";
        assert_eq!(without_passwords(plain), plain);
    }

    #[test]
    fn catalog_parses_and_overrides_win() {
        assert!(catalog().len() > 50);
        assert!(catalog().iter().all(|s| s.apply == "live" && valid_cvar_name(&s.id)));
        let mut p = game("practice", &["de_mirage"], json!({"mp_roundtime": 5, "mp_teamname_1": "My team", "sv_gravity": 400}));
        p.playlist.vote = false;
        p.commands = vec!["// my lines".into(), "mp_give_player_c4 1".into(), "say \"hello there\"".into()];
        let plan = plan(&mode("practice"), &p).unwrap();
        let cfg = plan.cfg();
        assert!(cfg.contains("mp_roundtime \"5\"\n") && !cfg.contains("mp_roundtime \"60\""), "override replaces the gamemode's value in place");
        assert!(cfg.contains("mp_teamname_1 \"My team\"\n") && cfg.contains("sv_gravity \"400\"\n"));
        assert!(cfg.ends_with("mp_warmup_end\nmp_give_player_c4 1\nsay \"hello there\"\n"), "preset commands after the gamemode's, comments left out");
        assert!(SERVER_WIDE.iter().all(|k| catalog_setting(k).is_none()), "the server's own settings are not a gamemode's");
        assert!(catalog().iter().all(|s| s.also.iter().all(|a| catalog_setting(a).is_none()) && [&s.needs, &s.unless].iter().all(|n| n.is_empty() || catalog_setting(n).is_some())));
        assert!(MOVED.iter().all(|(_, id)| catalog_setting(id).is_some()) && SERIES.iter().all(|(k, _)| ["cs2m_draft", "mp_ignore_round_win_conditions"].contains(k) || catalog_setting(k).is_some()));
        assert!(normalize_overrides(json!({"rcon_password": "x"}).as_object().unwrap()).unwrap_err().contains("not one of"));
        assert!(normalize_overrides(json!({"sv_gravity": -5}).as_object().unwrap()).is_err());
        assert!(normalize_overrides(json!({"mp_teamname_1": "a\"b"}).as_object().unwrap()).is_err());
    }

    #[test]
    fn commands_are_checked() {
        for ok in ["sv_cheats 1", "say \"a b\"", "// note; anything", "mp_restartgame 1"] {
            assert!(valid_command(ok).is_ok(), "{ok}");
        }
        for bad in ["say hi; quit", "say \"open", "\"quoted\" start", "echo a\\b", "1abc def\u{7}"] {
            assert!(valid_command(bad).is_err(), "{bad}");
        }
        let lines: Vec<Value> = vec![json!(" sv_cheats 1 "), json!(""), json!("bot_kick")];
        assert_eq!(normalize_commands(&lines).unwrap(), ["sv_cheats 1", "bot_kick"]);
    }

    #[test]
    fn playlist_replaces_the_map_and_changes_are_classified() {
        let m = mode("surf");
        let mut p = preset("surf", json!({}));
        assert!(plan(&m, &p).is_err(), "surf needs a map");
        p.playlist = Playlist { maps: vec![PlaylistMap { map: "3070321829".into(), title: "surf_beginner".into() }, PlaylistMap { map: "de_dust2".into(), title: "".into() }], minutes: 20, ..Default::default() };
        let pl = plan(&m, &p).unwrap();
        assert_eq!((pl.map.as_str(), pl.playlist.maps.len(), pl.playlist.minutes, pl.from_playlist), ("3070321829", 2, 20, true));
        assert_eq!(plan(&mode("practice"), &preset("practice", json!({}))).unwrap().map, "de_dust2", "no maps: the starting point's own");
        assert!(normalize_playlist(&Playlist { maps: vec![PlaylistMap { map: "bad map".into(), title: "".into() }], ..Default::default() }).is_err());

        let old = game("practice", &["de_dust2", "de_mirage"], json!({}));
        let mut new = old.clone();
        new.overrides.insert("sv_gravity".into(), json!(400));
        new.commands = vec!["bot_kick".into()];
        new.playlist.maps.push(PlaylistMap { map: "de_nuke".into(), title: "".into() });
        let c = preset_changes(&mode("practice"), &old, &new);
        assert_eq!(c.live, ["sv_gravity", "commands", "playlist"]);
        assert_eq!(c.console, ["sv_gravity \"400\"", "bot_kick"]);
        assert!(c.map.is_empty() && c.waits.is_empty());
        // Removing them: the gamemode's value comes back (practice sets mp_roundtime); otherwise the server's default
        // at the next map, or a restart when that is not known.
        let mut a = old.clone();
        a.overrides.insert("mp_roundtime".into(), json!(5));
        a.overrides.insert("sv_gravity".into(), json!(400));
        a.commands = vec!["bot_kick".into()];
        let mut c = preset_changes(&mode("practice"), &a, &old);
        assert_eq!(c.console, ["mp_roundtime \"60\"", "mp_roundtime_defuse \"60\"", "mp_roundtime_hostage \"60\""]);
        c.settle(&Default::default(), None);
        assert_eq!(c.restart, ["sv_gravity", "commands"]);
        let mut c = preset_changes(&mode("practice"), &a, &old);
        let resets = c.settle(&[("sv_gravity".to_string(), "800".to_string())].into(), None);
        assert_eq!(resets, [("sv_gravity".to_string(), "800".to_string())]);
        assert_eq!((c.map, c.restart), (vec!["sv_gravity".to_string()], vec!["commands".to_string()]));
    }
}
