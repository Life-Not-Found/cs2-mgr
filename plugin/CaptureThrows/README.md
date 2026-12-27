# CaptureThrows (CounterStrikeSharp plugin)

Records lineups for CS2 Manager. Each throw by a player who may record is kept in the plugin; `/s` after it lands
posts where they stood, eye position and view angles, the technique, the real projectile path (sampled each couple of
ticks, with bounces) and the detonation point to `POST /api/throw`. A missed throw is simply not saved. It also reports
who is connected (`POST /api/server/players`).

## Commands (type `/x` in chat: others do not see it; `!x` works too but shows in chat; console `css_x`)

| Command | What it does |
|---|---|
| `/help [command]`, `/menu [command]` | every command this player may use here, one line each (admins see `(admins)` after commands only they may use in this gamemode, plus `-f` and `/rcon`); `/menu bot` shows one command (usage, detail, bind line); `/menu practice` lists a group (groups: general, practice, bots, lineups, trainer, maps, admin; the full list prints them as headings, 0.81.1). Admin parts (SaverMore: /undo, /adjust, /flashbot, /s replacing; AdminMore and `-f`: full admins) only show to those admins; `css_help` typed in the console answers in the console without colours (CommandInfo.CallingContext, 0.81.3). While training it shows only the trainer's commands (next, reset, hint, difficulty, other grenades, `/flashbot` on a flash, `/adjust` + `/undo` on wallbangs, `/s` + `/undo` on jumps and boosts; `/menu all`: every one). Each /train mode has its own line (`/menu train smokes`), with "on" after the one running. Told once per visit after joining a team | Lists show what is of use right now (0.81, Help.cs Applies): /next, /hint, /adjust only in the trainer's menu; /noclip, /god, /spawns, /walls not while training (/walls stays for wallbangs); /undo only with something to undo; /lineups, /l, the /train modes, /jumps, /boosts only on maps that have them. `/help <command>` adds the commands that go with it (Help.cs Related). css_help is taken from SharpTimer like css_noclip. |
| `/s`, `/save [name]` | stop and keep: the `/rec` recording, else your last throw that landed or the last jump or boost you made in the trainer (it replaces the recording), whichever is newer, else it stops the lineup trainer |
| `/c`, `/cancel` | cancel: a `/rec round` countdown (anyone's), your `/map` vote (or any, for admins), your recording, the trainer |
| `/rec [name]` | record: throw within 1200 units of the start (a run-up; further than long doors to long corner on Dust II) = a lineup per spot (the last throw from it), walk without throwing = a route, go further and throw = the route and every throw (`/rec round`: from 150 units on), stand still, get on a teammate or the `/boost` bot and go on from there = a boost (and the throws; it starts where you last stood 150 units or more from them, ends where you stand at `/s`, a walk after the last landing included; the trainer puts a bot where your teammate stood), stand still and jump without throwing = a skill jump (a failed try is replaced by the next) when it ends within 400 units of where the last jump landed and stayed within 2000 units, else a route, spray through a wall into someone (a `/bot` behind it) = a wallbang (the last spray from each spot: the gun, crouched or scoped, where each bullet that hit went through the wall, and the body hit most = the target, with its facing and crouch; only hits count: a bullet hits when it passes through where someone stood as it was fired, so bots that take no damage count; a spray that hit nobody is not kept, chat says so): `/s jump` / `/s route` (while recording or after it was saved) or the button in Captures changes that; `/s`, death or (round recordings) the round end keeps it, one chat line says what was recorded |
| `/rec round [-f] [name]` | the same from the next round start, with round times: the round restarts in 10 s (`/c` stops the countdown, `/rec round` again proposes it again) with a 3 s freeze; `-f` (full admins) restarts now |
| `/name <name>` | rename your last saved lineup while it waits in Captures |
| `/god` | god mode for you, on/off; it wins over the gamemode's `cs2m_godmode` for you |
| `/last` | teleport back to where you threw your last grenade, with that grenade in hand |
| `/rethrow` | throw the last grenade again (`sv_rethrow_last_grenade`, needs cheats) |
| `/shots` | bullet impact boxes on/off, for you only (`sv_showimpacts 1` and `sv_showimpacts_penetration 1` sent to your client with ReplicateConVar, again on each spawn; the server's values stay) |
| `/lineups [page]` | this map's playbook lineups, numbered (8 a page) |
| `/l <number>`, `/l3` | go to a lineup from `/lineups` (`css_l1` to `css_l99` are registered): teleport there with that grenade in hand |
| `/hint` | in the trainer: what the next easier difficulty would show, for this one only (lineups on hard: how to throw, then the spot, then the aim; medium: the aim; jumps and boosts: the end circle, then the trail) |
| `/train [reset/easy/medium/hard]` | grenade lineup trainer on/off (wallbangs: `/train wall`); `reset` back to the exact spot and aim, `easy/medium/hard` difficulty for you (see Trainer below) |
| `/train smokes`, `/train flashes`, `/train mollies`, `/train he` (or `/train grenades`) | lineup trainer on/off for one grenade only (Training.Only; also smoke, flash, molly/molotov/inc, hes): the same trainer, difficulty and map moves as `/train`, going through only that grenade's lineups and only maps that have one; another one running is swapped for it, the same word again stops it |
| `/train wall`, `/train wallbangs` | wallbang trainer on/off (plain `/train` trains the grenade lineups only; one or the other, like jumps and boosts); `/train wall easy/medium/hard` its own difficulty (gamemode default `cs2m_train_mode_wallbangs`). Each wallbang puts its gun in your hand; each spray (no shot for 0.6 s) is judged: a hit when it killed the bot through the wall (player_death of the trainee's target bot with `penetrated`); a bot that lived gets its health back. Chat also says how many bullets went through the circle (the outline of the recorded hits on that wall, plus 6 units). A bot (unarmed, frozen; it can die, except while you `/adjust`, and comes back after `cs2m_bot_respawn`) stands where the target stood. `easy` puts you on the spot, aimed, draws the outline (green, the "circle") on the wall and shows players through walls (`/walls`), `medium` the spot and the outline, `hard` starts you near the spot and draws nothing; after the map's last one it moves on to the next map with wallbangs |
| `/flashbot [off]` | lineup trainer on a flash, admins who may record: a bot to blind (POST /api/trainer/lineup/bot; the playbook's "Add bot to blind" places one on the radar). The trainer puts a bot of the other team there (frozen, cannot die) and the flash counts when it blinds the bot (player_blind, attacker = trainee) for `cs2m_train_flash_blind` seconds (default 1.5), wherever it pops; flashes without a bot keep the hit radius. `/flashbot` = where you stand, facing where you look, crouched if you are (0.79; it was where you aim, `here` = where you stand); `off` = none. A bot placed on the radar has no height: the floor is looked up near the throw and burst heights. Any bot a player's flash blinds gets a chat line to the thrower ("Blinded: Bot 2.3 s", one line per flash), except the trainer's own bot while it judges |
| `/adjust` | wallbang trainer, admins who may record: walls on, nothing judged, the trainer leaves you where you go; spray the bot from wherever you like, `/s` keeps the last spray since `/adjust` that went through the wall into it as the wallbang's recording (POST /api/trainer/lineup; the manager keeps the old one in `prev`, `/undo` swaps them: POST /api/trainer/lineup/swap); `/adjust` again or `/c` stops without changes |
| `/next`, `/n` | trainer: the next lineup, jump or boost (`/n` votes no while a map vote runs) |
| `/train jumps [number]`, `/jumps` | skill jump trainer on/off (or from that jump), `/train reset` and `/n` work here too, back to the start after every try; after the map's last one it moves to the next map with skill jumps, like the lineup trainer (boosts the same); `/jumps` lists them |
| `/train boosts [number]`, `/boosts` | the same for this map's boosts, with a bot in your teammate's place; numbered on their own. For both: `easy` draws the recorded path and a green circle where it ends (only the trainee sees them), `medium` only the circle, `hard` nothing; `/hint` shows a step more for this one |
| `/s` while training | jumps and boosts, admins: the last try you made replaces the recording (POST /api/trainer/jump; the manager keeps the one before) |
| `/undo` | admins: the jump, boost or wallbang you train (else the last one your `/s` replaced) goes back to the recording it replaced; again swaps the newer one back (POST /api/trainer/jump/swap, the manager's "Earlier recording") |
| | A boost that ends crouched (0.5 s or more, typing `/s` may stand you up) only counts crouched; "Ends crouched" in the manager changes that for any jump or boost |
| `/train [lineups/jumps/boosts] easy/medium/hard`, `/train mode` | difficulty for you, kept for each of the three, over server restarts too (`difficulty.json` beside the plugin's config) (without a name: the one you are training); `mode` shows them. The gamemode's defaults: `cs2m_train_mode`, `cs2m_train_mode_jumps`, `cs2m_train_mode_boosts` |
| `/waypoint`, `/w` | remember where you stand and look (one spot, until the map changes), and go back to it (`/w` with none set sets it there). During a `/rec`, `/w` starts the try again: a skill jump or boost then starts exactly at the waypoint (so does a `/rec` started on it), and a finished try still counts when no other jump follows |
| `/spawns [all]` | a solid blue circle on the floor (a flat `point_worldtext` "●" in CS2's own Noto Sans, one entity per spawn, no addon) at every spawn a round can start a team on (each team's lowest `priority`: CS2 fills those first; de_dust2: 5 CT, 15 T); `all`: every spawn point, also the ones used only when more players join. Press E standing in one or looking at one (up to 2000 units) and you stand exactly on that spawn (its own height, dropping to the floor as at a round start), facing its way, for lineups thrown right from spawn. Only players who turned it on see them; the same command again hides them (Spawns.cs). Test: `css_cs2m_spawns` (server console) lists them and draws them for 5 s |
| `/walls` | everyone else (players and bots) glows through walls, for you only: a copy of each body's model follows it and glows (orange T, blue CT), sent only to players who see through walls (CheckTransmit); also on in the wallbang trainer on easy and while adjusting |
| `/noclip`, `/nc` | fly through walls, toggle (no `sv_cheats` needed) |
| `/bot` | an enemy bot where you stand with the weapon you hold (a knife for the bomb) that takes no damage; with `cs2m_bot_killable 1` it can be killed, god mode or not, and is back on its spot after `cs2m_bot_respawn` seconds (Bots.cs). It cannot fire (its next attack is pushed ten minutes ahead, renewed every half second), frozen, back on that spot at every respawn. Players can walk through it until nobody is inside it (debris collision group, then its own again) |
| `/kickbot`, `/k [all]` | kick the bot you aim at (any bot, within about 12 degrees); `all`: every bot placed with `/bot` |
| `/crouch [all]` | crouch or stand the placed bot you aim at (within about 12 degrees); `all`: every placed bot |
| `/boost [stand/crouch]` | an enemy bot with its side's rifle (AK or M4; killable like a `/bot` one) where you look: crouched. Get on its head and jump: once your feet are above its standing height it stands up under you; it crouches again 1.5 s after you left. Looking down, it stands right under you (full boost). On its head, `/boost` again: it crouches or stands. `stand`: it stands where you look (or under you) and stays standing; `crouch`: it crouches there (or under you, you on its head) and stays crouched |
| `/clear` | remove all smokes and fires (and molotovs in the air) |
| `/map [number/name/next] [-f]` | no argument: the gamemode's playlist, numbered. `/map 2`, `/map mirage` (a name or part of one in the playlist: de_mirage, `kitsune` = surf_kitsune; GET /api/server/map/find, several matches are listed) or `/map next` starts a vote: `!yes` / `!no` (`!y` / `!n`), 20 s, 5-seconds-left line; passes with more yes than no, at once when more than half of the players said yes (the proposer counts as yes), fails at once when it no longer can. Alone on the server the map just changes. `-f` (full admins) changes now. Not while the end-of-match vote runs |
| `/ready [bot]` | Versus gamemode (`cs2m_draft` 1, set by the manager from the map list; Versus.cs, rules in Series.cs): ready for a best of 1, 3 or 5 (`cs2m_best_of`, default 3) between teams of `cs2m_team_size` (1 to 5, default 1), again: not ready. 1v1: the first two ready players; more: the first ones ready on each side are its team. The teams pick one map more than the best of (3: four) in turns from the list, by their Workshop picture (A / D to look, USE to pick) or by number (`!3`): one, two, one, `cs2m_vote_seconds` each. Teammates vote, each looking on their own: most votes win, a tie is drawn between the tied maps, settled as soon as the missing votes cannot change it; when the time is up the votes so far count, without any it is a random map. A draw decides the order; the last map is only played when an earlier one counted for nobody. The manager loads each map (stock or Workshop); the plugin waits for everyone (5 minutes at most), puts them on their sides (which team starts as CT is drawn for each map), runs cfg/cs2m/active.cfg again because Workshop maps set their own rules, and starts. `!0` is a random map; with `cs2m_random_maps` 1 all of them are drawn. Someone who leaves has `cs2m_wait_minutes` (1 to 15, default 3) to come back (the match pauses); then the players of the match vote for 30 seconds: `!1` wait as long again, `!2` play on without them, `!3` give up (only the short team can choose that; when nobody of it is here the others choose between `!1` and taking the win). Without a vote the match goes on, or is lost when nobody of the team is there. Everyone else is put on spectator. While it runs `/ready` shows the teams, the maps and the score; an admin's `/c` stops it. `/ready bot` (alone, or an admin) fills the empty places with bots, a team of bots picks at random; `/skip win` / `/skip lose` (admins) skips a map with bots in the match, and on maps without a navigation mesh, where no bot can join, that is the way on (with no admin on, the map counts for nobody). Test without players (server console): `css_cs2m_series bots` (`bots vote`: then `vote <player> <n>`), `pick <n>`, `win 1|2|0`, `stop`; `gone <n>` / `here <n>` make bot n count as a player who left / is there, `answer <n> <1-3>` is their vote, `wait <s>` the waiting time, `real` ends that |
| `/join [team]`, `/team <name>`, `/leave` | tournament (`cs2m_tournament` 1, Tournament.cs; the manager holds the bracket, tournament.rs): sign up, join a team (number or part of its name), make one, take it back. It starts 15 seconds after everyone on the server is in and every team is full (`/c` stops that). `/ready` is `/join` here |
| `/bracket` | tournament: who plays now and next, who has no loss, one, or is out |
| `/start [bots]` | tournament, admins (or alone): start now: everyone on a side plays, spectators who did not sign up stay out, the last team may be short; `bots`: bots make it four teams. After `/c` stopped a match: play it again from the beginning. A match between two teams of bots is played too, everyone on the server watches; an admin's `/skip` draws its winner, and so is a map bots cannot join. A match starts once the tournament's other players who were on before the map change are in too (`cs2m_wait_minutes`, 3 minutes at least; an admin's `/start` does not wait). Test (server console): `css_cs2m_tournament bots <teams> [play]` |
| `/round [-f]` | a round with the competitive round time (1:55) after the same 3 s freeze as `/rec round` (Round.cs) to time things against the round clock; restarts in 10 s for everyone (anyone's `/c` stops the countdown), at once when alone on the server or with `-f` (full admins). Without Endless round the round ends at 0:00 and the gamemode's times come back for the next; with it (server setting `cs2m_endless_round`) it is restarted into the endless round when the time is up, or by `/c` from who started it or an admin. Switch `maps` |
| `/bomb a\|b\|off` | a planted bomb at the centre of bomb site A or B (Bomb.cs: player resource m_bombsiteCenterA/B or the func_bomb_target box, dropped to the floor; planted_c4 made like retake plugins, game rules BombPlanted, bomb_planted event) that waits for /explode (C4Blow kept an hour ahead). While it is there everyone sees the damage where they stand in the middle of the screen, and a see-through coloured area on the floor shows it everywhere (BombView.cs, below). `/bomb off` (or `/bomb` with one planted) removes it. No cheats needed. Switch `rethrow` |
| (display) | BombView.cs: GET /api/bombdamage/{map} (the manager reads maps/<map>/baked_bomb_damage.vdata_c out of the map's vpk, bombdamage.rs: the game's own formula on the grid of points 10 units apart, with the wave's direction per point). The damage is the game's: the baked value, then under 100 crouched x0.45 and facing (0.53 - 0.06 t, t from the wave's direction against the view) through the server's scale function; armor plays no part. The game takes the grid point nearest to the body's middle (36 over the feet, 27 crouched) at any distance, in the air too (11 of 11 exact, jumping heights up to 400 units; noclip takes no blast damage). The centre text also gives the blast's way (an arrow relative to your view) and the damage turned away and crouched. BombArrows.cs: one of CS2's ground arrows (the map guides' ping particle) every 20 units on each floor, pointing the way the wave goes there, coloured red 100+, orange 75-99, yellow 50-74, green 25-49, blue 1-24, none at 0 (de_dust2 A: ~9200). The floor under each cell is traced; planned off the game thread, made 24 a tick, each player sent those within 2000 units. Moving arrows were tried and dropped. Maps without the file (most Workshop maps) show none. |
| `/explode` | sets the /bomb bomb off (C4Blow = now; the game's own explosion, so the damage is CS2's baked per-site damage). The god mode of whoever typed it is off for 5 s (Rules.cs GodFor: BlastingFor), then back as it was, with full health; everyone else keeps theirs (from the console: nobody's). Each player it hurt gets "The bomb did N damage to you". Only listed while a bomb is planted. Switch `rethrow`. Needs a running (not hibernating) server, which it is with a player on. Verified with bots; untested with a player |
| `/rcon <command>` | run a server console command (full admins, `@css/root`) |
| `css_cs2m_reload_admins` | server console only: reload the admins CS2 Manager wrote |
| `css_cs2m_goto` | server console only: CS2 Manager's "Go to in CS2" (puts admins in the game on the waiting lineup) |

Not `/goto`: SharpTimer (always loaded) owns `css_goto`. Its `css_help` is taken out when the plugin loads.

Recording: nothing is sent without `/s` (or `/rec`). The plugin keeps only each player's last throw that landed (cleared
on a map change), so throw, look where it went, and `/s` it or throw again. After the first throw on a map that could be
saved, the player gets a one-line tip (not from the spot of a lineup the playbook already has).

`cs2m_instant_defuse` 1 = with every Terrorist dead a defuse that would be done in time is done at once (Defuse.cs): 5 s with a kit,
10 without, as CS2 works it out; held back while a fire burns at the bomb or an HE or fire grenade is in the air.

`cs2m_godmode` 1 = nobody takes damage (the pawn's `TakesDamage`, put back twice a second and at each spawn; 0 puts it
back on), `cs2m_spawn_health` = health and max health at spawn (100 leaves CS2's own). Untested with players.

Who may use which commands (plugin 0.35, server settings group "Player commands", per gamemode): `cs2m_cmd_<group>`
0 = nobody (admins too: "switched off in this gamemode"), 1 = everyone on the server, 2 = admins only (anyone on the
manager's list with Lineups or Full admin: "for admins in this gamemode"). /menu leaves out what the player may not use, and /next, /hint, /adjust outside the trainer's own /menu (0.80; /menu next still explains them).
Groups: `noclip` (/noclip, /nc, /waypoint, /w, /spawns), `clear`, `rethrow` (/rethrow, /last, /shots, /bomb, /explode), `bots` (/bot, /kickbot, /k, /crouch, /boost, /flashbot: since 0.80; it also needs an admin who may record),
`god`, `lineups` (/lineups, /l, /l1-/l99), `trainer` (/train), `record` (/rec, /s's keeping of a throw, /save, /name), `maps`
(/map, /round). All default to 1; the starter Competitive and Casual gamemodes set all but `maps` to 2. `record` at 1 still
means admins only when the manager's "Who can record lineups" is "Only admins" (`RequireAdmin`). `/menu`, `/s`, `/c`
have no switch. Older saves with true/false read as 1/0. Untested in game.

## Recording and admins

Every command above (recording, lineups, trainer, maps) is admins-only unless `RequireAdmin` is false (the manager's "Everyone can record" switch). Admins come from
the manager's Players and admins list, written into CounterStrikeSharp's `configs/admins.json` as `cs2m:<steamid>`
entries: Lineups = `@cs2m/lineups`, Full admin = `@css/root` + `@cs2m/lineups`.

Technique, sent as `how` (a label) and `game.technique`: the click from the grenade's `ThrowStrength` on the last tick
the pin was pulled (1 left, 0 right, 0.5 left+right), jump from the grenade's `JumpThrow` or the player being off the
ground, movement from horizontal speed (under 5 standing, up to 150 walking, else running) and crouch.

## Build

    nix develop .#plugin -c dotnet build -c Release plugin/CaptureThrows   # from the repo root; any .NET 10 SDK works

Then use **Install lineup capture** in the manager's Server panel: it installs Metamod, CounterStrikeSharp and this
build (looked up in CS2M_CAPTURE_PLUGIN, `<data dir>/plugins/`, `plugins/` next to the manager binary, then this
folder's `bin/Release/net10.0/`). CounterStrikeSharp v1.0.381 targets net10.0; keep `<TargetFramework>` in step.

## Config

`game/csgo/addons/counterstrikesharp/configs/plugins/CaptureThrows/CaptureThrows.json` (created on first load):

    { "ManagerUrl": "http://127.0.0.1:7878", "Token": "", "Enabled": true, "RequireAdmin": true, "IncludeBots": false,
      "PathEveryTicks": 2, "MaxFlightSeconds": 25 }

## Surf overlay

Surf's timer, speed and keys overlay is SharpTimer's (installed by the manager and always loaded; presets without it get settings that hide it and turn off its gameplay changes); 0.6
removed this plugin's own overlay, run timer and `!r`. `cs2m_train_trail` = seconds a grenade's flight path stays while anyone trains lineups
(Movement.cs). `cs2m_normal_movement 1` (Practice sets it) puts movement
and grenades (flight, molotov spread, HE radius) back to CS2's own values while anyone records or trains (Movement.cs), then the gamemode's again. `cs2m_no_warmup 1` ends every warmup so the trainer status and
the center menu keep the middle of the screen.

## Go to in CS2

The manager's **Go to in CS2** button on a lineup (or a skill jump or boost: its start, with a boost bot in your teammate's place; a wallbang or a flash with a bot to blind: a /bot-style bot on its spot, unless one stands there already) keeps it waiting at `GET /api/server/goto` and starts the
server on its map (or changes to it). When an admin spawns on that map (or is already in: `css_cs2m_goto`), the plugin
teleports them there with the grenade in hand and clears it (`DELETE`). With no admins in CS2 Manager, anyone counts.

The manager writes `ManagerUrl` and `Token` on install and on every server start; other settings are kept.

## Payload

See "Capture format" in [docs/api.md](../../docs/api.md). The extra fields (`eye`, `path`, `bounces`, `release`, `launch`, `ducked`, `build`)
feed the flight path on the map and the copied setpos line.
