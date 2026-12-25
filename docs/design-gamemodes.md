# Server presets and the gamemode framework (plan)

**Superseded in part (2026-12-26):** a gamemode (preset) is now a starting point (`modes/*.toml`: cvars, launch, maps) plus
what differs from it, picked from one list of settings (`catalog.toml`) that every gamemode shares. There is no rules editor
and no `{setting}` templating for new files; only Prophunt has settings of its own. The server's name, password, slots shown
and sleep are set once for the server. The text below is the original plan.

Status (2026-12-17): the gamemode maker (phase 4, settings, commands and maps only; no plugins or behaviour) is built: it writes mode.toml files with a `[playlist]` section. Earlier: **phase 1 built** (2026-12-16): sections 2, 3, 4 (types bool, int, float, enum, string,
map), 5 (steps 1, 2, 4, 5; plugins in step 3 are phase 2) and the console dock. A `map` setting takes a stock map or a
Workshop map ID, launched with `+host_workshop_map` (**unverified** on a real server). Checked on a real server:
`exec cs2m/active.cfg` from `gamemode_<alias>_server.cfg` runs after the gamemode's own cfg, so preset cvars win;
the Practice cvars take effect; `sv_grenade_trajectory_prac_trailtime` caps at 8. Decisions so far: surf timer only as a per-run timer; trainer miss policy and hit
radius are user settings; multiple players supported through per-player sessions. Facts below were checked against the sources named in brackets; items marked
**unverified** are assumptions to test on a real server.

## 1. Goals

1. The Server section is easy to find and pleasant to use.
2. **Presets**: saved server setups ("Surf", "Lineup practice: Mirage A") that launch the server with the right
   settings, plugins and maps in one click.
3. A **gamemode framework** so users can create new modes themselves. Most modes are just settings, plugins and maps.
   A few (the lineup trainer) need logic, so the framework has a second tier for behaviour.

## 2. Making the Server section easy to find

Problem: it is a small button that opens a modal over the playbook.

- Top-level tabs in the header: **Playbook | Server | Gamemodes**. Server is a full page, not a modal.
- A status pill in the header on every tab: `● Running · de_dust2 · Surf  [Connect]  [Stop]`. Connect is always one click away.
- Server page, top to bottom:
  1. State card: big Start/Stop, **Connect in CS2**, copy command, address.
  2. **Presets** as cards (mode icon, name, last used). Click selects, **Launch** starts, the running one is highlighted.
  3. Settings for the selected preset: a form generated from the mode's schema, grouped, searchable, with badges
     "applies live / after map change / needs restart".
  4. Maps and playlist, Plugins.
  5. Console dock at the bottom (log + command box), collapsible.
  6. "Server files" (install, update, SteamCMD, paths) as a section, not the main screen.
- First run wizard when nothing is installed: Install, pick a preset, Start, Connect.

## 3. Concepts

| Term | Meaning | Example |
|---|---|---|
| Server profile | Machine level, rarely changes: install folder, port, address, game server token, Steam Web API key, LAN, launch wrapper, SteamCMD path | what `server.json` holds today |
| Gamemode | A reusable package: settings schema, cvars, plugins, maps, launch options, optional behaviour | `surf`, `lineup-trainer` |
| Preset | A gamemode plus chosen values, saved under a name | "Surf, skill", "Surf, fun" |
| Active preset | What the server is running or will run next | |

Layering, last wins: profile, gamemode defaults, preset values, one-off overrides (extra arguments, console).

## 4. Gamemode package

A folder (zip when shared): `mode.toml`, optional `cfg/` files, optional `README.md`. Example:

```toml
id = "surf"
name = "Surf"
version = "1.0"
description = "High air acceleration, workshop surf maps, optional timer."

[requires]
plugins = []                        # e.g. a timer, only when the preset turns it on (see "timer" below)

[settings.difficulty]
label = "Difficulty"
type = "enum"
options = [ { label = "Fun", value = 800 }, { label = "Easy", value = 400 },
            { label = "Skill (classic)", value = 150 }, { label = "Hard", value = 100 } ]
default = 150
apply = "live"

[settings.autobhop]
label = "Auto bunnyhop"
type = "bool"
default = false
apply = "live"

[settings.timer]
label = "Run timer"
type = "bool"
default = false
apply = "restart"
plugins_when_true = ["run-timer"]   # catalog id; a per-run timer only (decided: no ranks or leaderboards)

[settings.maps]
label = "Maps"
type = "maplist"                    # stock maps, workshop map ids, or a workshop collection
workshop = true

[cvars]                             # {name} is replaced by the setting's value
sv_airaccelerate = "{difficulty}"
sv_autobunnyhopping = "{autobhop}"
sv_enablebunnyhopping = "1"
sv_maxvelocity = "3500"
sv_staminajumpcost = "0"
sv_staminalandcost = "0"
sv_falldamage_scale = "0"
mp_freezetime = "0"
mp_roundtime = "60"

[launch]
game_alias = "casual"
playlist = "{maps}"
rotation = "sequential"
```

Setting types: `bool`, `int` and `float` (with min and max), `enum`, `string`, `maplist`, `workshop-collection`,
`player-count`, and for the trainer `lineup-set`. The UI builds the form from the schema, so authors never write UI code.
Each setting says when it applies: `live` (sent as a console command), `map` (next map load), or `restart`.

Surf values come from community guides: [airaccelerate 150 is the classic skill setting, 400 to 800 is
forgiving, `sv_maxvelocity 3500`, zero stamina costs, `mp_freezetime 0`; the default of about 12 makes surfing
impractical. Workshop surf maps are loaded with workshop ids.]

## 5. Applying a preset

1. Resolve values, validate every one (types, ranges). Cvar values may not contain `;`, newlines or stray quotes.
2. Write `cfg/cs2m/active.cfg` from the cvar templates and keep a managed block in `server.cfg`
   (`exec cs2m/active.cfg`) instead of overwriting the user's file. CS2 also reads per-mode override files such as
   `gamemode_competitive_server.cfg` [CS2 docker image docs], which is a second hook.
3. Plugins: install what the preset needs, disable the rest (move to a disabled folder). Needs Metamod and
   CounterStrikeSharp, including repairing `gameinfo.gi` after game updates.
4. Build launch arguments: map or workshop collection, game alias, token, Steam Web API key, extras.
5. Diff against what is running. Cvar-only differences: apply live or at the next map change. Plugin or
   launch differences: restart. The UI says which, before the user clicks.

## 6. Maps and playlists

- Sources: stock map, workshop map id, workshop collection id.
- Workshop commands on a dedicated server: `+host_workshop_map <id>`, `+host_workshop_collection <id>`,
  `ds_workshop_listmaps`, `ds_workshop_changelevel <name>` [hosting guides]. `mp_match_end_changelevel 1` moves on at
  the end of a match.
- A Steam Web API key is passed as `-authkey`. Sources disagree on whether collections need it, so it is an optional
  profile setting. **Unverified.**
- Playlist entry: `{ source, name, per-map cvar overrides }`. Rotation: sequential, random, or handled by the mode
  (the trainer decides). Per-map overrides matter for surf, because maps expect their own speed and gravity.

## 7. Behaviour tier

cvars, plugins and maps cover surf, bhop, casual, deathmatch, retakes. The lineup trainer needs logic:
teleport the player, hand out a grenade, judge where it landed, count, advance, change map.

| Option | Good | Bad |
|---|---|---|
| One C# plugin per mode | full power | authors must write and build C#; every mode is its own plugin |
| **Bridge plugin + behaviour in the manager** (recommended) | one generic plugin; modes are written in the manager, no C# per mode | needs a live connection between server and manager |
| Rules only (event, then actions, in `mode.toml`) | trivial to author | cannot express a trainer |

Recommendation: a **bridge plugin** (the successor to CaptureThrows) connects out to the manager over a local WebSocket.

- Events plugin to manager: `player_connect`, `player_spawn`, `round_start`, `map_start`, `grenade_thrown`,
  `grenade_detonate {type, x, y, z}`, `chat {text}`.
- Actions manager to plugin: `teleport {pos, angles, velocity}`, `give {item}`, `strip`, `say` and `center` messages,
  `cvar {name, value}`, `changelevel`, `respawn`.
- Checked in CounterStrikeSharp source: `Teleport(position, angles, velocity)`, `GiveNamedItem`, `RemoveWeapons`,
  `PrintToChat` and `PrintToCenter`, `Server.ExecuteCommand`, the spawn, round start and connect events, and the
  `OnMapStart` listener all exist. Throw detonation events with coordinates were already used by CaptureThrows.
- Behaviours are first built in (Rust, inside the manager). Simple behaviours can then be written as rules in
  `mode.toml`. Embedded scripting (Lua or Rhai) is a later option, once the event and action set has settled.

## 8. Lineup trainer (first behaviour)

Settings:

- **Lineup set**: pick maps, then lineups by play, step, tag, or one by one. Order: as listed, shuffled, or by step.
- **Repeats (X)**: hits in a row required per lineup.
- **Hit radius** (configurable, decided): how close to the lineup's landing point counts. Default 80 units, the size
  CS2's own guide files use; per-lineup override for lineups that need more precision.
- **Miss policy** (configurable, decided): reset the streak to zero, keep the streak (a miss just does not count), or
  move on after N misses in a row. Default: reset.
- Options: auto refill grenade, auto return to the throw spot after each throw, show lineup name on screen.

Flow per player: connect, load the first map, teleport to the stand position with the recorded view angles, give the
grenade, wait for the throw, read the detonation point on `grenade_detonate`. Hit: streak up; at X, move to the next
lineup. Miss: apply the policy. Return and re-arm. After the last lineup of a map, change to the next selected map.
After the last map, show a summary.

Needs: lineups with real world data (position, view angles, landing point). Lineups captured by the plugin have it;
hand-placed ones on the 2D map do not (no height or angles). Each lineup also stores the game build it was recorded on,
so the trainer can warn about lineups from an older map version.

Results (attempts, hits, streaks, time) are saved per lineup and shown back in the playbook.

Multiple players (wanted if possible): each player gets their own session keyed by SteamID: own position in the list,
own streak, own results. Throws are matched to the thrower through the detonate event's player. The one shared thing is
the map, so the map changes only when everyone on the server has finished that map's lineups (players who finish early
see "waiting for others" and can free-throw). Single player is the same code with one session.

## 9. Creating a gamemode

- **Gamemodes** tab: New gamemode starts from a template (blank, practice, cvars only, workshop playlist, behaviour).
- Form editor: name and description, settings (add a field, pick a type), cvar table with `{placeholders}`, plugins from
  the catalog, maps, launch options. A live preview shows the generated config. "Test run" starts a server with it.
- Raw editor for the file, for power users.
- Built-in modes are read-only; duplicate to edit. Import and export as one file, or from a git URL.
- **Plugin catalog**: a curated list in the repo (id, name, source, pinned version, sha256, requirements). Installing from
  the catalog is verified; a custom URL needs an explicit confirmation.

## 10. Phases

1. **Preset engine and the new Server page.** Data model, cfg generation, preset cards, generated settings forms,
   status pill. Built-in modes: Practice (today's behaviour), Casual, Competitive, a cvar-only Surf (map id typed by hand).
2. **Plugin manager and workshop playlists.** Metamod and CounterStrikeSharp install with `gameinfo.gi` repair, catalog,
   workshop map and collection support. Surf becomes complete. Timer: only a per-run timer, as an option. SharpTimer
   (bundled by several modded-server projects) is the candidate if it can run without its ranking and stats features;
   otherwise a small per-run timer in the bridge plugin. **Unverified.**
3. **Bridge plugin, behaviour API, lineup trainer.**
4. **Gamemode creator, import and export, catalog tooling.**

Each phase ends with something runnable and is tested like the server module: a fake server, golden tests for the
generated config, schema validation tests, and a fake plugin client for the bridge.

## 11. Risks

- Console commands on stdin are unverified; live cvar changes should move to RCON (`-usercon` plus a password).
- A CS2 update can break plugins or `gameinfo.gi`; the manager has to detect and repair.
- Workshop download behaviour and the key requirement vary by source; test with a real collection.
- SharpTimer needs start and end triggers in the map; not every surf map has them, so the timer must stay optional.
- Bridge latency is fine on one machine; over a network it needs authentication (the token already exists).
