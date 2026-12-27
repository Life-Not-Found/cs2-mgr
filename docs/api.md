# API and capture format

The same binary serves the page and this API on `http://127.0.0.1:7878`.

## API

| Route | Purpose |
|---|---|
| `GET /` | the UI |
| `GET /api/health` | `{ok, version, auth}` (never needs a token) |
| `POST /api/quit` | body `{}`: closes the manager (`cs2-mgr --stop`) |
| `POST /api/show` | body `{token?}`: brings the manager's own window to the front; `{shown}` is false when it has none. `token` is a Wayland activation token |
| `GET /api/update` | `{current, latest, url, newer}`: the newest GitHub release of `repository` in `Cargo.toml` (asked at most every 6 hours), and `canInstall` (Windows, when the release has the exe with a checksum), then also `stopsServer` and `players` |
| `POST /api/update` | body `{}`: downloads that release's exe, checks it (SHA-256 from GitHub, starts, right version), puts it in the place of this one and restarts the manager; `{version}`, or 409 `{error}` with nothing changed |
| `GET/PUT /api/db` | the playbook database (`db.json`, with a `.bak` refreshed every 10 minutes) |
| `POST /api/throw` | a captured throw, see below |
| `GET /api/inbox`, `DELETE /api/inbox/{id}` | pending captures |
| `GET /api/events` | server-sent events: `throw`, `discard`, `rename`, `change`, `jump`, `lineup`, `tournament` |

Auth, when a token is set: `Authorization: Bearer TOKEN` or `?token=TOKEN`.

## Capture format

    {
      "type": "smoke",                 // smoke | flash | molly | he   (required)
      "map": "de_dust2",
      "name": "Long corner smoke",
      "game": { "pos": [x, y, z], "land": [x, y, z], "ang": [pitch, yaw] },   // world units
      "t": { "throw": 12.4, "land": 14.1 }                                     // seconds, optional
    }

Test without a game:

    curl -X POST localhost:7878/api/throw -H 'Content-Type: application/json' \
      -d '{"type":"smoke","map":"de_dust2","name":"test","game":{"pos":[-480,2000,0],"land":[-100,1500,0]}}'

The UI converts world units to the radar using each map's `pos_x`, `pos_y`, `scale` (assumes a 1024px radar), then
Import adds it as a lineup in the selected step, with throw and land times if `t` is present.

## Game server, gamemodes and plugin

The API says "preset" for what the page calls a gamemode, and "mode" for the starting point it is based on.
A preset stores only what differs from its mode (`overrides`, by cvar; `values` for the few settings only Prophunt has).

| Route | Purpose |
|---|---|
| `GET /api/server` | status: installed, installing (percent), running, config, connect link, warnings, platform |
| `PUT /api/server/config` | change settings, also the server's own name, password, slots shown and sleep (`serverName`, `password`, `visibleSlots`, `sleep`; validated; wrapper and SteamCMD path only from loopback unless allowed) |
| `POST /api/server/install` | install or update (SteamCMD app 730, anonymous login) |
| `POST /api/server/start`, `/stop` | start the active preset (or, with none, the profile's map and mode); stop with `quit`, then SIGTERM, then a kill of the whole process group |
| `GET /api/modes` | the starting points (built in and from `<data dir>/modes`), the settings every gamemode has (`catalog`), and load errors |
| `GET/POST /api/presets`, `PUT/DELETE /api/presets/{id}` | presets; a PUT on the running preset sends live settings at once and reports what waits for a map change or restart |
| `POST /api/presets/{id}/launch` | make it active and start it; a server running another preset switches live (cvars it no longer sets go back to their defaults from `differences`, `game_alias` + `game_type` + `game_mode`, map change, a second load if the wrong gamemode cfg ran (happens leaving a Workshop map); players stay) unless it needs more player slots; the running preset restarts. The answer has `launch`: start, switch or restart |
| `POST /api/server/capture/install` | install Metamod, CounterStrikeSharp and CaptureThrows |
| `PUT/DELETE /api/server/admins/{steamid}`, `POST /api/server/players` | admin list; the plugin reports who is connected |
| `GET /api/trainer` | the playbook's in-game lineups by map (stand spot, angles, landing spot, optional radius), for the plugin's trainer and `!lineups` |
| `GET /api/server/playlist`, `POST /api/server/map` | the running preset's playlist (a map's `gameAlias` = a game type of its own; `stale` = the map that is on plays as another type than its entry says now); change map: `{}` next, `{index}`, or `{map}` (name or Workshop ID) |
| `GET /api/tournament`, `POST /api/tournament` | the tournament of the running Versus gamemode: `{on, state: signup/running/done, settings, teams, solo, complete, matches, current, then, live, champion}`; one action `{do}`: `enter`/`leave` `{steamid, name, team?}`, `team`, `rename {team, name}`, `seed {order}`, `shuffle`, `draw`, `start`, `live`, `result {match, winner: 0/1, maps?}`, `end`. Answers `{message, tournament}`, 409 `{error}` when it cannot be done. The plugin adds `game: true` |
| `POST /api/server/match-end` | the plugin reports a match end (next map when the playlist says so) |
| `POST /api/server/goto`, `GET`, `DELETE` | Go to in CS2: `{lineup}` starts the server on the lineup's map, changes to it, or (same map) asks the plugin now; the plugin reads the waiting lineup and clears it |
| `POST /api/workshop/resolve` | `{text}`: map names, Workshop IDs, links, collections -> `{maps:[{map,title}], notes}` (Steam Web API, no key) |
| `GET /api/workshop/search?q=&page=&sort=&days=&tag=` | CS2 maps on the Workshop with the text in their title: `sort` relevance, trend (over `days`), popular, new, updated; `tag` a game mode. `{items: [{map, title, author, authorId, preview, subs, desc, updated}], total, page, pages}`; `filtered` = some that Steam counted in `total` were left out, their titles do not have the text. `author=<SteamID>` instead of `q`: that person's maps |
| `GET /api/workshop/authors?q=` | who made CS2 maps under that name on Steam, or behind that profile link: `{authors: [{id, name, maps}]}` |
| `POST /api/server/command` | send one console command |
| `GET /api/server/log?since=N` | log lines (manager, install and server output) |
| `GET /api/viewmodel`, `GET /api/viewmodel/{weapon}?side=t\|ct` | the Tools tab's viewmodel preview: `{ready, weapons}`, and one weapon in CS2's own hands as triangles and textures, read from the installed server (404 with the reason when it is not there) |
