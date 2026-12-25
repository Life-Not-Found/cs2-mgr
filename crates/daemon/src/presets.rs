//! Gamemodes and presets (docs/design-gamemodes.md, phase 1).
//!
//! A gamemode is a `mode.toml`: a settings schema (the UI builds its form from it), cvar templates, commands to run
//! after them, and launch options. A preset is a gamemode plus saved values. Starting a preset writes
//! `game/csgo/cfg/cs2m/active.cfg` and a managed `exec cs2m/active.cfg` block into `server.cfg` and
//! `gamemode_<alias>_server.cfg`. The second hook matters: CS2 runs server.cfg, then gamemode_<alias>.cfg (which would
//! override our cvars), then gamemode_<alias>_server.cfg last (seen in a real server log, 2026-12-16).
//! Layering, last wins: profile (servers.rs ServerConfig) < mode defaults < preset values.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

const BUILTIN: [(&str, &str); 7] = [
    ("practice", include_str!("../modes/practice.toml")),
    ("competitive", include_str!("../modes/competitive.toml")),
    ("casual", include_str!("../modes/casual.toml")),
    ("surf", include_str!("../modes/surf.toml")),
    ("kz", include_str!("../modes/kz.toml")),
    ("prophunt", include_str!("../modes/prophunt.toml")),
    ("versus", include_str!("../modes/versus.toml")),
];
pub const GAME_ALIASES: [&str; 5] = ["competitive", "casual", "wingman", "deathmatch", "custom"];

/// game_type and game_mode for a game alias, to change the mode on a running server.
pub fn game_type_mode(alias: &str) -> (u8, u8) {
    match alias {
        "competitive" => (0, 1),
        "wingman" => (0, 2),
        "deathmatch" => (1, 2),
        "custom" => (3, 0),
        _ => (0, 0),
    }
}
const TYPES: [&str; 6] = ["bool", "int", "float", "enum", "string", "map"];
const APPLY: [&str; 3] = ["live", "map", "restart"];
const BLOCK_BEGIN: &str = "// >>> CS2 Manager: managed block, edits between these lines are replaced";
const BLOCK_END: &str = "// <<< CS2 Manager";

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
    pub options: Vec<Opt>,
    /// When a change takes effect: live (console), map (next map load) or restart. Settings used in [launch] are
    /// forced to map (the map itself) or restart, whatever the file says.
    pub apply: String,
    pub group: String,
    pub help: String,
    pub required: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Launch {
    pub game_alias: String,
    pub map: String,
    pub max_players: String,
    /// "1"/"true" (or a {setting} that gives one): load SharpTimer for this preset (surf timer and HUD).
    pub sharptimer: String,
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
    /// Maps that come with the gamemode: a preset with no playlist of its own uses these.
    pub playlist: Playlist,
    /// Written by the gamemode maker (`made_with = "cs2-manager"`), so the maker can open it again.
    pub made: bool,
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

/// A stock map name (de_mirage) or a Workshop map ID (digits).
pub fn valid_map(s: &str) -> bool {
    (!s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
        && (s.chars().any(|c| !c.is_ascii_digit()) || s.len() <= 12)
}

pub fn is_workshop(map: &str) -> bool {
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
    let mut settings = Vec::new();
    if let Some(st) = t.get("settings").and_then(|v| v.as_table()) {
        for (sid, sv) in st {
            let s = sv.as_table().ok_or(format!("settings.{sid} must be a table"))?;
            // Setting ids double as cvar names in the catalog and made gamemodes, so up to 64 like a cvar.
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
    let l = t.get("launch").and_then(|v| v.as_table()).ok_or("[launch] is required (game_alias and map)")?;
    let launch = Launch { game_alias: str_of(l, "game_alias"), map: str_of(l, "map"), max_players: { let m = str_of(l, "max_players"); if m.is_empty() { "10".into() } else { m } }, sharptimer: str_of(l, "sharptimer") };
    known(&launch.sharptimer, "launch.sharptimer")?;
    for (what, tmpl) in [("launch.game_alias", &launch.game_alias), ("launch.map", &launch.map), ("launch.max_players", &launch.max_players)] {
        if tmpl.is_empty() {
            return Err(format!("{what} is required"));
        }
        known(tmpl, what)?;
    }
    // Settings the launch line depends on cannot apply live.
    for s in settings.iter_mut() {
        let r = format!("{{{}}}", s.id);
        if launch.max_players.contains(&r) {
            s.apply = "restart".into();
        } else if launch.map.contains(&r) || launch.game_alias.contains(&r) {
            s.apply = "map".into();
        }
    }
    let playlist = match t.get("playlist") {
        None => Playlist::default(),
        Some(v) => {
            let p: Playlist = v.clone().try_into().map_err(|e: toml::de::Error| format!("[playlist]: {}", e.message()))?;
            normalize_playlist(&p).map_err(|e| format!("[playlist]: {e}"))?
        }
    };
    // Maps live in one place, the map list: a map setting's default becomes the list's first map.
    let mut playlist = playlist;
    for s in settings.iter_mut().filter(|s| s.kind == "map") {
        if let Some(m) = s.default.as_str().filter(|m| !m.is_empty()) {
            starts_on(&mut playlist, m);
        }
        s.default = json!("");
    }
    Ok(Mode {
        playlist,
        made: str_of(&t, "made_with") == MADE_WITH,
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
        launch,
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
    /// The map setting was empty, so the server starts on the playlist's first map (a random one when it shuffles).
    pub from_playlist: bool,
    /// The preset uses SharpTimer (always loaded when installed; hidden and inactive otherwise).
    pub sharptimer: bool,
    /// Cvars an earlier preset of this server run set and this one does not, with CS2's default. They go into a cfg
    /// because leaving a Workshop map puts back the values from before it was loaded (seen on a real server: "Unmounting addon"
    /// turned a reset sv_airaccelerate 12 back into Surf's 150): cs2m/resets.cfg, run from server.cfg, so the game
    /// mode's own cfg (gamemode_competitive.cfg: round time, freeze time) still wins over these console defaults.
    pub resets: Vec<(String, String)>,
}

impl Plan {
    pub fn cfg(&self) -> String {
        let mut s = format!(
            "// Written by CS2 Manager for preset \"{}\" (gamemode {}). Change the preset in CS2 Manager; this file is replaced.\n",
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
        let mut s = String::from("// Written by CS2 Manager: settings an earlier gamemode of this run changed, back to CS2's defaults. Runs from\n// server.cfg, before the game mode's own cfg. This file is replaced.\n");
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
        if is_workshop(&self.map) { format!("host_workshop_map {}", self.map) } else { format!("changelevel {}", self.map) }
    }
}

/// Server setting "Endless round" (cs2m_endless_round, Match): on, the round ignores win conditions and lasts 60 minutes.
/// It wins over the rules' values of the same cvars, not over the gamemode's own server settings; off adds nothing, so the
/// game mode's own round comes back (at the next map, like any setting taken away). The plugin reads it too (/round).
pub const ENDLESS_ROUND: [(&str, &str); 4] =
    [("mp_ignore_round_win_conditions", "1"), ("mp_roundtime", "60"), ("mp_roundtime_defuse", "60"), ("mp_roundtime_hostage", "60")];

fn endless_round(cvars: &mut Vec<(String, String)>, overrides: &Map<String, Value>) {
    if !cvars.iter().any(|(k, v)| k == "cs2m_endless_round" && matches!(v.trim(), "1" | "true")) {
        return;
    }
    for (k, v) in ENDLESS_ROUND.into_iter().filter(|(k, _)| !overrides.contains_key(*k)) {
        match cvars.iter_mut().find(|(n, _)| n == k) {
            Some(c) => c.1 = v.into(),
            None => cvars.push((k.into(), v.into())),
        }
    }
}

pub fn plan(mode: &Mode, preset: &Preset) -> Result<Plan, String> {
    let (values, mut notes) = normalize_saved(mode, &preset.values);
    // A preset without maps of its own uses the gamemode's.
    let own = if preset.playlist.maps.is_empty() && !mode.playlist.maps.is_empty() { &mode.playlist } else { &preset.playlist };
    let playlist = normalize_playlist(own).unwrap_or_else(|e| {
        notes.push(format!("{e}; the playlist is not used"));
        Playlist::default()
    });
    for s in &mode.settings {
        // An empty map means the playlist's first map, so it is fine when there is a playlist.
        let empty = values.get(&s.id).and_then(Value::as_str) == Some("");
        if empty && (s.required || s.kind == "map") && !(s.kind == "map" && !playlist.maps.is_empty()) {
            return Err(if s.kind == "map" { "the map list is empty: add a map under Maps before starting".into() } else { format!("{} is empty: set it in the gamemode before starting", s.label) });
        }
    }
    let sharptimer = matches!(subst(&mode.launch.sharptimer, &values).trim(), "1" | "true");
    let game_alias = subst(&mode.launch.game_alias, &values);
    if !GAME_ALIASES.contains(&game_alias.as_str()) {
        return Err(format!("launch.game_alias {game_alias:?} is not one of {}", GAME_ALIASES.join(", ")));
    }
    // The map setting wins when it is set; empty, the server starts on the playlist's first map.
    let set = subst(&mode.launch.map, &values);
    let from_playlist = set.is_empty() && !playlist.maps.is_empty();
    let map = if from_playlist { playlist.maps[0].map.clone() } else { set };
    if !valid_map(&map) {
        return Err(format!("map {map:?} is not a map name or Workshop ID"));
    }
    let max_players = subst(&mode.launch.max_players, &values).parse::<u16>().ok().filter(|n| (1..=64).contains(n)).ok_or("max players must be 1 to 64")?;
    let mut cvars: Vec<(String, String)> = mode.cvars.iter().map(|(k, t)| (k.clone(), subst(t, &values))).collect();
    for (k, v) in &cvars {
        if !safe_value(v) {
            return Err(format!("{k}: value {v:?} is not allowed"));
        }
    }
    // The preset's server settings win over the gamemode's cvars of the same name.
    let (overrides, more) = overrides_saved(&preset.overrides);
    notes.extend(more);
    for (k, v) in &overrides {
        let text = cvar_text(v);
        match cvars.iter_mut().find(|(n, _)| n == k) {
            Some(c) => c.1 = text,
            None => cvars.push((k.clone(), text)),
        }
    }
    endless_round(&mut cvars, &overrides);
    if playlist.drafts() {
        cvars.retain(|(k, _)| k != "cs2m_draft");
        cvars.push(("cs2m_draft".into(), "1".into()));
    }
    if playlist.votes() || playlist.drafts() {
        cvars.retain(|(k, _)| k != "cs2m_vote_seconds");
        cvars.push(("cs2m_vote_seconds".into(), playlist.vote_seconds.to_string()));
    }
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
        from_playlist,
        sharptimer,
        resets: Vec::new(),
    })
}

fn sets_cvar(mode: &Mode, p: &Preset, cvar: &str) -> bool {
    mode.cvars.iter().any(|(k, _)| k == cvar) || p.overrides.contains_key(cvar) || p.commands.iter().any(|c| c.trim_start().starts_with(cvar))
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
            self.wait(level, &u.id, u.wait);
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
            self.console.push(format!("cs2m_vote_seconds \"{}\"", new.vote_seconds));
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

fn label_of(mode: &Mode, id: &str) -> String {
    mode.settings.iter().find(|s| s.id == id).or_else(|| catalog_setting(id)).map_or_else(|| id.to_string(), |s| s.label.clone())
}

fn first_word(line: &str) -> &str {
    line.split_whitespace().next().unwrap_or("")
}

fn command_wait(line: &str) -> Wait {
    Wait { key: format!("c:{line}"), label: format!("removed line: {line}"), was: line.into(), ..Default::default() }
}

/// Everything an edit of a gamemode changes: settings (by their apply level), server settings (live), console lines
/// (new ones run at once) and the playlist (used at once). Call `settle` after it.
pub fn preset_changes(mode: &Mode, old: &Preset, new: &Preset) -> Changes {
    let nv = normalize_saved(mode, &new.values).0;
    let mut c = changes(mode, &normalize_saved(mode, &old.values).0, &nv);
    let (oo, no) = (overrides_saved(&old.overrides).0, overrides_saved(&new.overrides).0);
    // What the server runs before and after: a removed override goes back to it, and Endless round's cvars follow it.
    let (op, np) = (plan(mode, old).ok(), plan(mode, new).ok());
    let planned = |p: &Option<Plan>, k: &str| p.as_ref().and_then(|p| p.cvars.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()));
    let mut keys: Vec<&String> = oo.keys().chain(no.keys()).collect();
    keys.sort();
    keys.dedup();
    for k in keys {
        if oo.get(k) == no.get(k) {
            continue;
        }
        // A removed override goes back to the gamemode's value, or without one to the server's default (settle).
        let val = match no.get(k) {
            Some(v) => cvar_text(v),
            None => match planned(&np, k).or_else(|| mode.cvars.iter().find(|(n, _)| n == k).map(|(_, t)| subst(t, &nv))) {
                Some(v) => v,
                None => {
                    c.unset(k, k, Wait { key: format!("o:{k}"), label: label_of(mode, k), was: oo.get(k).map(cvar_text).unwrap_or_default(), ..Default::default() });
                    continue;
                }
            },
        };
        c.live.push(k.clone());
        c.done.push(format!("o:{k}"));
        c.console.push(format!("{k} \"{val}\""));
    }
    for (k, _) in ENDLESS_ROUND.into_iter().filter(|(k, _)| !oo.contains_key(*k) && !no.contains_key(*k)) {
        let (was, now) = (planned(&op, k), planned(&np, k));
        if was == now {
            continue;
        }
        match now {
            Some(v) => {
                c.live.push(k.into());
                c.done.push(format!("o:{k}"));
                c.console.push(format!("{k} \"{v}\""));
            }
            None => c.unset(k, k, Wait { key: format!("o:{k}"), label: label_of(mode, k), was: was.unwrap_or_default(), ..Default::default() }),
        }
    }
    let added: Vec<String> = new.commands.iter().filter(|l| !is_comment(l) && !old.commands.contains(l) && valid_command(l).is_ok()).cloned().collect();
    if !added.is_empty() {
        c.live.push("commands".into());
        c.done.extend(added.iter().map(|l| format!("c:{}", l.trim())));
        c.console.extend(added);
    }
    for l in old.commands.iter().filter(|l| !is_comment(l) && !new.commands.contains(l)) {
        c.unset("commands", first_word(l), command_wait(l.trim()));
    }
    c.playlist(&old.playlist, &new.playlist, sets_cvar(mode, new, "mp_match_restart_delay"));
    c
}

/// What an edit of the rules under a running gamemode changes, from the plan the server runs to the new one. `mode` is
/// the new rules. Call `settle` after it.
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
        // The same key a gamemode edit uses for this setting.
        let id = if r.len() == 1 { r[0].clone() } else { k.clone() };
        let key = if r.len() == 1 { format!("s:{id}") } else { format!("o:{id}") };
        if level("restart") || level("map") {
            let l = if level("restart") { "restart" } else { "map" };
            c.wait(l, &id, Wait { key, label: label_of(mode, &id), was: was.unwrap_or_default(), now: v.clone(), ..Default::default() });
        } else {
            if !c.live.contains(&id) {
                c.live.push(id);
            }
            c.done.extend([key, format!("o:{k}")]);
            if !k.starts_with("sharptimer_") {
                c.console.push(cvar_line(k, v));
            }
        }
    }
    for (k, v) in &old.cvars {
        if find(new, k).is_none() && !PLAYLIST_CVARS.contains(&k.as_str()) && !k.starts_with("sharptimer_") {
            c.unset(k, k, Wait { key: format!("o:{k}"), label: label_of(mode, k), was: v.clone(), ..Default::default() });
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
        c.wait("map", "sharptimer", Wait { key: "s:sharptimer".into(), label: "SharpTimer".into(), was: old.sharptimer.to_string(), now: new.sharptimer.to_string(), ..Default::default() });
    }
    let own = new.cvars.iter().any(|(k, _)| k == "mp_match_restart_delay") || new.commands.iter().any(|l| l.starts_with("mp_match_restart_delay"));
    c.playlist(&old.playlist, &new.playlist, own);
    c
}

/// After an edit of its rules, a gamemode's values that were just the rules' defaults follow the new defaults, and so
/// does a map list that was the rules' own. What was changed in the gamemode stays.
pub fn follow_rules(old: &Mode, new: &Mode, p: &mut Preset) -> bool {
    let before = p.clone();
    p.values = normalize_saved(old, &p.values).0;
    let (od, nd) = (normalize_saved(old, &Map::new()).0, normalize_saved(new, &Map::new()).0);
    for s in new.settings.iter().filter(|s| s.kind != "map") {
        if od.contains_key(&s.id) && p.values.get(&s.id) == od.get(&s.id) {
            p.values.insert(s.id.clone(), nd[&s.id].clone());
        }
    }
    p.values = normalize_saved(new, &p.values).0;
    if p.playlist == old.playlist && !new.playlist.maps.is_empty() {
        p.playlist = new.playlist.clone();
    }
    fill_playlist(p, new);
    before.values != p.values || before.playlist != p.playlist
}

pub fn changes(mode: &Mode, old: &Map<String, Value>, new: &Map<String, Value>) -> Changes {
    let mut c = Changes::default();
    let mut live_ids = Vec::new();
    for s in &mode.settings {
        if old.get(&s.id) == new.get(&s.id) {
            continue;
        }
        let key = format!("s:{}", s.id);
        if s.apply == "live" {
            c.live.push(s.id.clone());
            live_ids.push(s.id.clone());
            c.done.push(key);
        } else {
            let text = |v: &Map<String, Value>| v.get(&s.id).map(cvar_text).unwrap_or_default();
            c.wait(&s.apply, &s.id, Wait { key, label: s.label.clone(), was: text(old), now: text(new), ..Default::default() });
        }
    }
    for (k, t) in &mode.cvars {
        if refs(t).iter().any(|r| live_ids.contains(r)) {
            c.console.push(cvar_line(k, &subst(t, new)));
        }
    }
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

// ------------------------------------------------------------------ gamemode maker

const MADE_WITH: &str = "cs2-manager";

/// What the gamemode maker sends: a whole gamemode built from catalog settings. Each picked setting becomes a setting
/// of the gamemode (its value is the default, so presets can still change it) and a `cvar = "{cvar}"` line.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModeDraft {
    pub name: String,
    pub description: String,
    pub game_alias: String,
    /// Default map: a map name or Workshop ID; empty = the playlist's first map.
    pub map: String,
    pub max_players: u16,
    pub sharptimer: bool,
    /// Catalog setting id (= cvar) -> value.
    pub settings: Map<String, Value>,
    /// Console lines run after the cvars (`//` comments allowed).
    pub commands: Vec<String>,
    pub playlist: Playlist,
}

fn toml_of(v: &Value) -> toml::Value {
    match v {
        Value::Bool(b) => toml::Value::Boolean(*b),
        Value::Number(n) => n.as_i64().map(toml::Value::Integer).unwrap_or_else(|| toml::Value::Float(n.as_f64().unwrap_or(0.0))),
        other => toml::Value::String(other.as_str().map(str::to_string).unwrap_or_else(|| other.to_string())),
    }
}

/// The mode.toml for a draft, checked by parsing it back. Errors name the field.
pub fn draft_toml(id: &str, d: &ModeDraft) -> Result<String, String> {
    use toml::{Table, Value as T};
    if !valid_id(id) {
        return Err(format!("id {id:?}: lowercase letters, digits, - and _ only"));
    }
    if !valid_name(&d.name) {
        return Err("name: 1 to 60 characters".into());
    }
    if d.description.len() > 500 || d.description.chars().any(|c| c.is_control() && c != '\n') {
        return Err("description: at most 500 characters".into());
    }
    if !GAME_ALIASES.contains(&d.game_alias.as_str()) {
        return Err(format!("game type must be one of {}", GAME_ALIASES.join(", ")));
    }
    if !(1..=64).contains(&d.max_players) {
        return Err("max players: 1 to 64".into());
    }
    let playlist = normalize_playlist(&d.playlist)?;
    let map = d.map.trim();
    if map.is_empty() && playlist.maps.is_empty() {
        return Err("add at least one map".into());
    }
    if !map.is_empty() && !valid_map(map) {
        return Err(format!("map {map:?} is not a map name or Workshop ID"));
    }
    let commands = normalize_commands(&d.commands.iter().map(|c| json!(c)).collect::<Vec<_>>())?;

    let mut t = Table::new();
    t.insert("id".into(), T::String(id.into()));
    t.insert("name".into(), T::String(d.name.trim().into()));
    t.insert("description".into(), T::String(d.description.trim().into()));
    t.insert("made_with".into(), T::String(MADE_WITH.into()));
    let mut settings = Table::new();
    let mut st = |id: &str, f: Vec<(&str, T)>| {
        settings.insert(id.into(), T::Table(f.into_iter().map(|(k, v)| (k.to_string(), v)).collect()));
    };
    st("map", vec![("label", T::String("Map".into())), ("type", T::String("map".into())), ("default", T::String(map.into())), ("apply", T::String("map".into())), ("group", T::String("Map and players".into())), ("help", T::String("Empty: the playlist's first map.".into()))]);
    st("max_players", vec![("label", T::String("Max players".into())), ("type", T::String("int".into())), ("min", T::Integer(1)), ("max", T::Integer(64)), ("default", T::Integer(d.max_players as i64)), ("apply", T::String("restart".into())), ("group", T::String("Map and players".into()))]);
    let mut cvars = Table::new();
    let mut keys: Vec<&String> = d.settings.keys().collect();
    keys.sort_by_key(|k| catalog().iter().position(|c| &c.id == *k).unwrap_or(usize::MAX));
    for k in keys {
        let c = catalog_setting(k).ok_or_else(|| format!("{k} is not one of the server settings the manager knows; add it as a command line instead"))?;
        let v = check(c, &d.settings[k]).map_err(|e| format!("{}: {e}", c.label))?;
        let mut f = vec![("label", T::String(c.label.clone())), ("type", T::String(c.kind.clone()))];
        if let Some(m) = c.min { f.push(("min", toml_of(&json!(m)))); }
        if let Some(m) = c.max { f.push(("max", toml_of(&json!(m)))); }
        if !c.options.is_empty() {
            f.push(("options", T::Array(c.options.iter().map(|o| T::Table([("label".to_string(), T::String(o.label.clone())), ("value".to_string(), toml_of(&o.value))].into_iter().collect())).collect())));
        }
        f.push(("default", toml_of(&v)));
        f.push(("apply", T::String(c.apply.clone())));
        if !c.group.is_empty() { f.push(("group", T::String(c.group.clone()))); }
        if !c.help.is_empty() { f.push(("help", T::String(c.help.clone()))); }
        st(k, f);
        cvars.insert(k.clone(), T::String(format!("{{{k}}}")));
    }
    t.insert("settings".into(), T::Table(settings));
    t.insert("cvars".into(), T::Table(cvars));
    let lines: Vec<T> = commands.iter().filter(|c| !is_comment(c)).map(|c| T::String(c.clone())).collect();
    if !lines.is_empty() {
        t.insert("commands".into(), T::Table([("after".to_string(), T::Array(lines))].into_iter().collect()));
    }
    let mut launch = Table::new();
    launch.insert("game_alias".into(), T::String(d.game_alias.clone()));
    launch.insert("map".into(), T::String("{map}".into()));
    launch.insert("max_players".into(), T::String("{max_players}".into()));
    launch.insert("sharptimer".into(), T::String(if d.sharptimer { "1" } else { "" }.into()));
    t.insert("launch".into(), T::Table(launch));
    if !playlist.maps.is_empty() {
        let p = toml::Value::try_from(&playlist).map_err(|e| e.to_string())?;
        t.insert("playlist".into(), p);
    }
    let text = format!("# Made with CS2 Manager's gamemode maker: edit it there (Gamemodes tab). This file is replaced on save.\n{}", toml::to_string(&t).map_err(|e| e.to_string())?);
    parse_mode(&text, "user", None).map_err(|e| format!("could not build the gamemode: {e}"))?;
    Ok(text)
}

// ------------------------------------------------------------------ presets

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub mode: String,
    #[serde(default)]
    pub values: Map<String, Value>,
    /// Server settings from the catalog (cvar -> value), set after the gamemode's cvars, so they win.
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
    /// Stock map name or Workshop ID.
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
}

/// Plugin cvars that follow the playlist, not a setting of their own.
const PLAYLIST_CVARS: [&str; 2] = ["cs2m_vote_seconds", "cs2m_draft"];

/// Maps a draft needs in the list: what a best of 3 picks. A best of 5 needs 6; the plugin and the UI say so.
pub const DRAFT_MAPS: usize = 4;

/// While a draft runs the map, CS2 must not change it by itself after a match.
pub const DRAFT_LINES: [(&str, &str); 3] = [("mp_endmatch_votenextmap", "0"), ("mp_match_end_restart", "1"), ("mp_match_restart_delay", "30")];

/// Unless it says otherwise, a playlist has the players vote for the next map when a match ends.
impl Default for Playlist {
    fn default() -> Self {
        Playlist { maps: vec![], shuffle: false, minutes: 0, match_end: true, vote: true, draft: false, vote_seconds: 25 }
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

/// The server settings any preset can add (catalog.toml). The setting id is the cvar.
pub fn catalog() -> &'static [Setting] {
    static C: std::sync::OnceLock<Vec<Setting>> = std::sync::OnceLock::new();
    C.get_or_init(|| parse_mode(include_str!("../catalog.toml"), "builtin", None).unwrap_or_else(|e| panic!("catalog.toml: {e}")).settings)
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
    // An empty list gets the rules' maps.
    if p.draft && (1..DRAFT_MAPS).contains(&p.maps.len()) {
        return Err(format!("the teams picking the maps needs at least {DRAFT_MAPS} maps in the list"));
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

/// The map list is the one place for a gamemode's maps: a map saved in a map setting (older versions, or an API call)
/// moves to the front of the list, and a gamemode with no maps gets its rules' (Prophunt's five), so the editor shows
/// its own list and nothing falls back silently. Returns true when it changed anything.
pub fn fill_playlist(p: &mut Preset, mode: &Mode) -> bool {
    let taken = moved_settings(&mut p.overrides, &mut p.playlist);
    let mut moved = false;
    for s in mode.settings.iter().filter(|s| s.kind == "map") {
        let Some(v) = p.values.get_mut(&s.id) else { continue };
        if let Some(m) = v.as_str().map(str::to_string).filter(|m| !m.is_empty() && valid_map(m)) {
            starts_on(&mut p.playlist, &m);
            *v = json!("");
            moved = true;
        }
    }
    if moved {
        return true;
    }
    if p.playlist.maps.is_empty() && !mode.playlist.maps.is_empty() {
        p.playlist = mode.playlist.clone();
        return true;
    }
    taken
}

/// fill_playlist for a whole list (presets.json at startup), and saved server settings in today's form.
pub fn fill_playlists(list: &mut [Preset], modes: &[Mode]) -> bool {
    let mut changed = false;
    for p in list.iter_mut() {
        // Values saved in an older form (true/false for a setting that is now a choice) in today's form, so the
        // editor shows them; ones that do not fit any more stay as they are (left out when planning, with a note).
        for (k, v) in p.overrides.iter_mut() {
            if let Some(Ok(x)) = catalog_setting(k).map(|s| check(s, v)) {
                if x != *v {
                    *v = x;
                    changed = true;
                }
            }
        }
        if let Some(m) = modes.iter().find(|m| m.id == p.mode) {
            changed |= fill_playlist(p, m);
        }
        // A setting that no longer exists cannot be shown or cleared in the editor, and saving would refuse it.
        let n = p.overrides.len();
        changed |= moved_settings(&mut p.overrides, &mut p.playlist);
        p.overrides.retain(|k, _| catalog_setting(k).is_some());
        changed |= p.overrides.len() != n;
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
        if p.id == "practice" && valid_map(legacy_map) && !is_workshop(legacy_map) && p.values.contains_key("map") {
            p.values.insert("map".into(), json!(legacy_map));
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
pub fn write_server_files(install_dir: &Path, game_alias: &str, plan: Option<&Plan>) -> Result<(), String> {
    let cfg = install_dir.join("game/csgo/cfg");
    let body = match plan {
        Some(p) => p.cfg(),
        None => "// Written by CS2 Manager: no preset is active, so nothing is set here.\n".into(),
    };
    write_atomic(&cfg.join("cs2m/active.cfg"), &body)?;
    write_atomic(&cfg.join("cs2m/resets.cfg"), &plan.map_or_else(|| "// Written by CS2 Manager: nothing to reset.\n".to_string(), Plan::resets_cfg))?;
    let st = match plan {
        Some(p) => crate::addons::sharptimer_values(p.sharptimer, &p.cvars),
        None => crate::addons::sharptimer_values(false, &[]),
    };
    crate::addons::write_sharptimer_config(&install_dir.join("game/csgo"), &st)?;
    for f in ["server.cfg".to_string(), format!("gamemode_{game_alias}_server.cfg")] {
        let p = cfg.join(&f);
        let old = std::fs::read_to_string(&p).unwrap_or_default();
        let line = if f == "server.cfg" { "exec cs2m/resets.cfg\nexec cs2m/active.cfg" } else { "exec cs2m/active.cfg" };
        let new = upsert_block(&old, line);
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
    fn made_gamemode_round_trips() {
        let d: ModeDraft = serde_json::from_value(json!({
            "name": "Gun game lite", "description": "Test", "gameAlias": "deathmatch", "map": "", "maxPlayers": 12, "sharptimer": false,
            "settings": { "cs2m_godmode": true, "sv_gravity": 400, "mp_death_drop_gun": 0, "mp_t_default_primary": "weapon_ak47" },
            "commands": ["// a comment", "mp_teamname_1 \"Blue team\""],
            "playlist": { "maps": [{ "map": "de_inferno" }, { "map": "3070321829", "title": "surf_beginner" }], "shuffle": true },
        })).unwrap();
        let text = draft_toml("gun-game-lite", &d).unwrap();
        let m = parse_mode(&text, "user", None).unwrap();
        assert!(m.made);
        assert_eq!(m.playlist.maps.len(), 2);
        assert!(m.playlist.shuffle);
        assert_eq!(m.settings.iter().find(|s| s.id == "sv_gravity").unwrap().default, json!(400.0));
        let p = Preset { id: "p".into(), name: "P".into(), mode: m.id.clone(), ..Default::default() };
        let plan = plan(&m, &p).unwrap();
        assert_eq!(plan.map, "de_inferno");
        assert!(plan.from_playlist);
        assert_eq!(plan.max_players, 12);
        assert_eq!(plan.game_alias, "deathmatch");
        let cfg = plan.cfg();
        for line in ["cs2m_godmode \"1\"", "sv_gravity \"400\"", "mp_death_drop_gun \"0\"", "mp_t_default_primary \"weapon_ak47\"", "mp_teamname_1 \"Blue team\""] {
            assert!(cfg.contains(line), "{line} missing from\n{cfg}");
        }
        assert!(!cfg.contains("a comment"));
        // Unknown settings, bad values and a missing map are refused.
        let bad = |f: &dyn Fn(&mut ModeDraft)| { let mut x = d.clone(); f(&mut x); draft_toml("x", &x).unwrap_err() };
        assert!(bad(&|x| { x.settings.insert("not_a_cvar".into(), json!(1)); }).contains("not one of"));
        assert!(bad(&|x| { x.settings.insert("sv_gravity".into(), json!(99999)); }).contains("Gravity"));
        assert!(bad(&|x| { x.playlist.maps.clear(); }).contains("add at least one map"));
        assert!(bad(&|x| { x.commands = vec!["say hi; quit".into()]; }).contains("one command per line"));
        assert!(bad(&|x| { x.game_alias = "zombies".into(); }).contains("game type"));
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
        assert!(fill_playlists(&mut list, &modes));
        assert_eq!(list[0].playlist.maps.len(), 5, "Prophunt's own list is the rules' five maps");
        assert!(list[0].playlist.match_end && list[0].playlist.vote);
        assert_eq!(list[1].playlist.maps.len(), 1, "a gamemode with its own maps keeps them");
        // A map saved in the old map setting goes to the front of the list, once.
        let maps = |p: &Preset| p.playlist.maps.iter().map(|m| m.map.clone()).collect::<Vec<_>>();
        let mut old = vec![preset("practice", json!({ "map": "de_nuke" })), preset("practice", json!({ "map": "de_nuke" })), preset("competitive", json!({}))];
        old[1].playlist.maps = ["de_mirage", "de_nuke"].map(|m| PlaylistMap { map: m.into(), title: "".into() }).to_vec();
        assert!(fill_playlists(&mut old, &modes));
        assert_eq!((maps(&old[0]), maps(&old[1]), maps(&old[2])), (vec!["de_nuke".into()], vec!["de_nuke".into(), "de_mirage".into()], vec!["de_dust2".into()]));
        assert_eq!(old[0].values["map"], json!(""));
        assert_eq!(plan(&mode("practice"), &old[1]).unwrap().map, "de_nuke");
        assert!(!fill_playlists(&mut old, &modes));
        assert!(!fill_playlists(&mut list, &modes), "nothing to fill the second time");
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
        }
        assert_eq!(list.iter().find(|p| p.id == "practice").unwrap().values["map"], json!("de_nuke"), "Practice starts on the profile's old map");
    }

    #[test]
    fn builtins_parse_in_file_order() {
        let ids: Vec<String> = modes().iter().map(|m| m.id.clone()).collect();
        assert_eq!(ids, ["practice", "competitive", "casual", "surf", "kz", "prophunt", "versus"]);
        let s: Vec<String> = mode("surf").settings.iter().map(|s| s.id.clone()).collect();
        assert_eq!(s, ["map", "difficulty", "autobhop", "sharptimer", "st_timer", "st_speed", "st_keys", "st_sync", "st_mapinfo", "max_players"]);
    }

    #[test]
    fn a_draft_runs_the_maps() {
        let m = mode("versus");
        let mut p = preset("versus", json!({ "max_rounds": 16 }));
        fill_playlist(&mut p, &m);
        assert!(p.playlist.drafts() && !p.playlist.votes() && p.playlist.maps.len() >= DRAFT_MAPS);
        let was = plan(&m, &p).unwrap();
        let cfg = was.cfg();
        for l in ["cs2m_draft \"1\"", "cs2m_best_of \"3\"", "cs2m_team_size \"1\"", "cs2m_vote_seconds \"25\"", "mp_maxrounds \"16\"", "mp_warmup_pausetimer \"1\"", "mp_endmatch_votenextmap \"0\"", "mp_match_end_restart \"1\""] {
            assert!(cfg.contains(l), "{l} in {cfg}");
        }
        // Back to a vote while the server runs: the plugin is told, and the vote's lines come.
        p.playlist.draft = false;
        p.playlist.vote = true;
        let now = plan(&m, &p).unwrap();
        assert!(!now.cfg().contains("cs2m_draft"));
        let c = plan_changes(&m, &was, &now);
        assert!(c.console.contains(&"cs2m_draft \"0\"".to_string()) && c.console.contains(&"mp_match_restart_delay \"35\"".to_string()), "{:?}", c.console);
        // Three maps are too few; a draft sets the rest itself.
        let maps = |n: usize| (0..n).map(|i| PlaylistMap { map: format!("aim_{i}"), title: String::new() }).collect::<Vec<_>>();
        let pl = |n| normalize_playlist(&Playlist { maps: maps(n), draft: true, minutes: 30, ..Default::default() });
        assert!(pl(3).unwrap_err().contains("at least 4"));
        assert!(pl(0).is_ok());
        let ok = pl(4).unwrap();
        assert!(ok.minutes == 0 && !ok.vote && ok.match_end);
    }

    #[test]
    fn launch_settings_cannot_be_live() {
        let c = mode("competitive");
        let a = |id: &str| c.settings.iter().find(|s| s.id == id).unwrap().apply.clone();
        assert_eq!(a("map"), "map");
        assert_eq!(a("max_players"), "restart");
        assert_eq!(a("bots"), "live");
    }

    #[test]
    fn golden_practice_cfg() {
        let p = plan(&mode("practice"), &preset("practice", json!({"map": "de_mirage", "bots": 2, "trail": 5}))).unwrap();
        assert_eq!((p.map.as_str(), p.game_alias.as_str(), p.max_players, p.cheats.as_deref()), ("de_mirage", "competitive", 10, Some("1")));
        let want = "// Written by CS2 Manager for preset \"P\" (gamemode practice). Change the preset in CS2 Manager; this file is replaced.\n\
sv_cheats \"1\"\nmp_team_intro_type \"none\"\nsv_infinite_ammo \"1\"\nammo_grenade_limit_total \"5\"\nsv_grenade_trajectory_prac_trailtime \"5\"\n\
sv_grenade_trajectory_prac_pipreview \"1\"\nmp_buy_anywhere \"1\"\n\
mp_buytime \"9999\"\nmp_maxmoney \"60000\"\nmp_startmoney \"60000\"\nmp_freezetime \"0\"\n\
mp_limitteams \"0\"\nmp_autoteambalance \"0\"\nmp_respawn_on_death_ct \"1\"\nmp_respawn_on_death_t \"1\"\ncs2m_endless_round \"1\"\n\
cs2m_train_hits \"5\"\ncs2m_train_radius \"80\"\ncs2m_train_flash_blind \"1.5\"\ncs2m_train_miss_resets \"1\"\ncs2m_train_trail \"1\"\n\
cs2m_train_mode \"easy\"\ncs2m_train_mode_jumps \"easy\"\ncs2m_train_mode_boosts \"easy\"\ncs2m_train_mode_wallbangs \"easy\"\ncs2m_normal_movement \"1\"\n\
cs2m_no_warmup \"1\"\nbot_quota_mode \"normal\"\nbot_quota \"2\"\n\
mp_ignore_round_win_conditions \"1\"\nmp_roundtime \"60\"\nmp_roundtime_defuse \"60\"\nmp_roundtime_hostage \"60\"\nmp_warmup_end\n";
        assert_eq!(p.cfg(), want);
        // Endless round off (a server setting over the rules' 1): the game mode's own round; on again: live.
        let mut off = preset("practice", json!({"map": "de_mirage"}));
        off.overrides = normalize_overrides(json!({"cs2m_endless_round": false}).as_object().unwrap()).unwrap();
        let cfg = plan(&mode("practice"), &off).unwrap().cfg();
        assert!(cfg.contains("cs2m_endless_round \"0\"") && !cfg.contains("mp_ignore_round_win_conditions") && !cfg.contains("mp_roundtime"));
        let on = preset("practice", json!({"map": "de_mirage"}));
        let c = preset_changes(&mode("practice"), &off, &on);
        assert!(c.console.contains(&"mp_ignore_round_win_conditions \"1\"".to_string()) && c.console.contains(&"mp_roundtime \"60\"".to_string()), "{:?}", c.console);
        let c = preset_changes(&mode("practice"), &on, &off);
        assert_eq!(c.unset.iter().map(|u| u.cvar.as_str()).collect::<Vec<_>>(), ENDLESS_ROUND.map(|(k, _)| k), "turning it off: the game mode's round at the next map");
    }

    #[test]
    fn golden_surf_cfg_and_workshop() {
        let m = mode("surf");
        assert!(plan(&m, &preset("surf", json!({}))).unwrap_err().contains("is empty"));
        let p = plan(&m, &preset("surf", json!({"map": "3070321829", "difficulty": 800, "autobhop": true}))).unwrap();
        assert!(p.cfg().contains("sv_airaccelerate \"800\"\nsv_accelerate \"10\"\nsv_autobunnyhopping \"1\"\n"));
        assert_eq!(p.changelevel(), "host_workshop_map 3070321829");
        assert_eq!(p.game_alias, "casual");
    }

    #[test]
    fn kz_plan() {
        let m = mode("kz");
        let p = plan(&m, &preset("kz", json!({"map": "3121168339", "movement": 100}))).unwrap();
        let cfg = p.cfg();
        assert!(cfg.contains("sv_airaccelerate \"100\"") && cfg.contains("sv_staminajumpcost \"0\"") && cfg.contains("cs2m_godmode \"1\""), "{cfg}");
        assert!(cfg.contains("sharptimer_checkpoints_enabled 1\n"), "{cfg}");
        assert_eq!(p.changelevel(), "host_workshop_map 3121168339");
        let v = plan(&m, &preset("kz", json!({"map": "3121168339"}))).unwrap().cfg();
        assert!(v.contains("sv_airaccelerate \"12\""));
    }

    #[test]
    fn values_are_checked() {
        let m = mode("surf");
        let bad = |v: Value| normalize(&m, v.as_object().unwrap()).unwrap_err();
        assert!(bad(json!({"difficulty": 123})).contains("options"));
        assert!(bad(json!({"map": "de_dust2; quit"})).contains("Workshop"));
        assert!(bad(json!({"max_players": 99})).contains("between"));
        assert!(bad(json!({"autobhop": "yes"})).contains("true or false"));
        let ok = normalize(&m, json!({"difficulty": 400.0, "junk": 1}).as_object().unwrap()).unwrap();
        assert_eq!(ok["difficulty"], json!(400));
        assert!(ok.get("junk").is_none());
    }

    #[test]
    fn saved_values_that_no_longer_fit_are_adjusted_not_fatal() {
        let m = mode("practice");
        let p = preset("practice", json!({"trail": 10, "bots": "lots", "map": "de_nuke"}));
        let plan = plan(&m, &p).unwrap();
        assert!(plan.cvars.contains(&("sv_grenade_trajectory_prac_trailtime".into(), "8".into())), "clamped to the new max");
        assert!(plan.cvars.contains(&("bot_quota".into(), "0".into())), "unusable value falls back to the default");
        assert_eq!(plan.notes.len(), 2);
        assert_eq!(plan.map, "de_nuke");
    }

    #[test]
    fn change_classes_and_console_lines() {
        let m = mode("practice");
        let a = normalize(&m, &Map::new()).unwrap();
        let mut b = a.clone();
        b.insert("bots".into(), json!(3));
        b.insert("map".into(), json!("de_nuke"));
        let c = changes(&m, &a, &b);
        assert_eq!(c.live, ["bots"]);
        assert_eq!(c.map, ["map"]);
        assert_eq!(c.console, ["bot_quota \"3\""]);
    }

    #[test]
    fn bad_modes_are_rejected() {
        let base = "id = \"x\"\nname = \"X\"\n[launch]\ngame_alias = \"casual\"\nmap = \"de_dust2\"\n";
        assert!(parse_mode(base, "user", None).is_ok());
        assert!(parse_mode(&format!("{base}[cvars]\nsv_x = \"{{nope}}\"\n"), "user", None).unwrap_err().contains("not a setting"));
        assert!(parse_mode(&format!("{base}[cvars]\nsv_x = \"1; quit\"\n"), "user", None).is_err());
        assert!(parse_mode(&format!("{base}[commands]\nafter = [\"say hi; quit\"]\n"), "user", None).is_err());
        assert!(parse_mode(&base.replace("id = \"x\"", "id = \"../x\""), "user", None).is_err());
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
        assert_eq!(normalize_overrides(&comp.overrides).unwrap()["cs2m_cmd_god"], json!(2));
        let mut old = vec![Preset { overrides: json!({ "cs2m_cmd_noclip": false, "cs2m_cmd_route": false }).as_object().cloned().unwrap(), ..comp }];
        assert!(fill_playlists(&mut old, &[]));
        assert_eq!(old[0].overrides["cs2m_cmd_noclip"], json!(0));
        assert!(!old[0].overrides.contains_key("cs2m_cmd_route"), "a removed setting goes, or the gamemode could not be saved");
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
        let mut p = preset("practice", json!({"map": "de_mirage"}));
        p.overrides = normalize_overrides(json!({"mp_roundtime": 5, "hostname": "My practice", "sv_gravity": 400}).as_object().unwrap()).unwrap();
        p.commands = vec!["// my lines".into(), "mp_give_player_c4 1".into(), "say \"hello there\"".into()];
        let plan = plan(&mode("practice"), &p).unwrap();
        let cfg = plan.cfg();
        assert!(cfg.contains("mp_roundtime \"5\"\n") && !cfg.contains("mp_roundtime \"60\""), "override replaces the gamemode's value in place");
        assert!(cfg.contains("hostname \"My practice\"\n") && cfg.contains("sv_gravity \"400\"\n"));
        assert!(cfg.ends_with("mp_warmup_end\nmp_give_player_c4 1\nsay \"hello there\"\n"), "preset commands after the gamemode's, comments left out");
        assert!(normalize_overrides(json!({"rcon_password": "x"}).as_object().unwrap()).unwrap_err().contains("not one of"));
        assert!(normalize_overrides(json!({"sv_gravity": -5}).as_object().unwrap()).is_err());
        assert!(normalize_overrides(json!({"hostname": "a\"b"}).as_object().unwrap()).is_err());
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
        // A map that is set wins over the playlist; an emptied map with no playlist cannot launch.
        let mut q = preset("practice", json!({ "map": "de_nuke" }));
        q.playlist = p.playlist.clone();
        let ql = plan(&mode("practice"), &q).unwrap();
        assert_eq!((ql.map.as_str(), ql.from_playlist), ("de_nuke", false));
        q.values.insert("map".into(), json!(""));
        assert_eq!(plan(&mode("practice"), &q).unwrap().map, "3070321829");
        q.playlist = Playlist::default();
        assert_eq!(plan(&mode("practice"), &q).unwrap().map, "de_dust2", "no maps: the rules' own");
        assert!(normalize_playlist(&Playlist { maps: vec![PlaylistMap { map: "bad map".into(), title: "".into() }], ..Default::default() }).is_err());

        let old = preset("practice", json!({}));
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
        assert_eq!(c.console, ["mp_roundtime \"60\""]);
        c.settle(&Default::default(), None);
        assert_eq!(c.restart, ["sv_gravity", "commands"]);
        let mut c = preset_changes(&mode("practice"), &a, &old);
        let resets = c.settle(&[("sv_gravity".to_string(), "800".to_string())].into(), None);
        assert_eq!(resets, [("sv_gravity".to_string(), "800".to_string())]);
        assert_eq!((c.map, c.restart), (vec!["sv_gravity".to_string()], vec!["commands".to_string()]));
    }

    #[test]
    fn rules_edits_are_classified_and_followed() {
        let make = |max: u16, alias: &str, set: Value, cmds: Value, maps: Value| {
            let d: ModeDraft = serde_json::from_value(json!({ "name": "R", "gameAlias": alias, "maxPlayers": max, "settings": set, "commands": cmds, "playlist": { "maps": maps } })).unwrap();
            parse_mode(&draft_toml("r", &d).unwrap(), "user", None).unwrap()
        };
        let a = make(10, "casual", json!({ "sv_gravity": 400, "mp_friendlyfire": true, "sv_airaccelerate": 100 }), json!(["mp_warmuptime 5"]), json!([{ "map": "de_dust2" }]));
        let b = make(12, "deathmatch", json!({ "sv_gravity": 500, "mp_friendlyfire": true, "mp_freezetime": 2 }), json!(["mp_warmuptime 9"]), json!([{ "map": "de_dust2" }, { "map": "de_nuke" }]));
        let mut p = Preset { id: "p".into(), name: "P".into(), mode: "r".into(), values: normalize(&a, &Map::new()).unwrap(), ..Default::default() };
        fill_playlist(&mut p, &a);
        let old = plan(&a, &p).unwrap();
        let mut own = p.clone();
        own.values.insert("sv_gravity".into(), json!(300));
        own.playlist.maps.push(PlaylistMap { map: "de_inferno".into(), title: "".into() });
        assert!(follow_rules(&a, &b, &mut p));
        assert_eq!(p.playlist.maps.len(), 2);
        let new = plan(&b, &p).unwrap();
        let mut c = plan_changes(&b, &old, &new);
        let resets = c.settle(&[("sv_airaccelerate".to_string(), "12".to_string())].into(), Some(&new));
        assert_eq!(resets, [("sv_airaccelerate".to_string(), "12".to_string())]);
        assert!(c.console.contains(&"sv_gravity \"500\"".to_string()) && c.console.contains(&"mp_freezetime \"2\"".to_string()) && c.console.contains(&"mp_warmuptime 9".to_string()), "{:?}", c.console);
        assert!(!c.console.iter().any(|l| l.contains("friendlyfire")));
        assert_eq!(c.map, ["game_alias", "sv_airaccelerate"]);
        assert_eq!(c.restart, ["max_players", "commands"]);
        // A value and a map list changed in the gamemode stay.
        follow_rules(&a, &b, &mut own);
        assert_eq!((cvar_text(&own.values["sv_gravity"]).as_str(), own.playlist.maps[1].map.as_str()), ("300", "de_inferno"));
    }
}
