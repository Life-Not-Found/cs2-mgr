using System.Globalization;
using System.Net.Http.Headers;
using System.Text.Json;
using System.Text.Json.Serialization;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Cvars;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>A lineup from CS2 Manager's playbook (GET /api/trainer).</summary>
public sealed class Lineup
{
    [JsonPropertyName("id")] public string Id { get; set; } = "";
    [JsonPropertyName("name")] public string Name { get; set; } = "";
    [JsonPropertyName("type")] public string Type { get; set; } = "";
    [JsonPropertyName("how")] public string How { get; set; } = "";
    [JsonPropertyName("pos")] public float[] Pos { get; set; } = new float[3];
    [JsonPropertyName("ang")] public float[] Ang { get; set; } = new float[3];
    [JsonPropertyName("land")] public float[] Land { get; set; } = new float[3];
    [JsonPropertyName("radius")] public float? Radius { get; set; }
    // Wallbangs: the gun, the recorded spray's wall points, the wall's normal and the player hit behind it.
    [JsonPropertyName("weapon")] public string Weapon { get; set; } = "";
    [JsonPropertyName("spray")] public List<float[]> Spray { get; set; } = new();
    [JsonPropertyName("normal")] public float[]? Normal { get; set; }
    [JsonPropertyName("target")] public float[]? Target { get; set; }
    [JsonPropertyName("targetYaw")] public float TargetYaw { get; set; }
    [JsonPropertyName("targetCrouch")] public bool TargetCrouch { get; set; }
}

public sealed class MapLineups
{
    [JsonPropertyName("map")] public string Map { get; set; } = "";
    [JsonPropertyName("lineups")] public List<Lineup> Lineups { get; set; } = new();
}

public sealed class TrainerData
{
    [JsonPropertyName("maps")] public List<MapLineups> Maps { get; set; } = new();
    [JsonPropertyName("jumps")] public List<MapJumps> Jumps { get; set; } = new();
}

/// <summary>
/// The lineup trainer (/train): for every lineup on the map, the player is put on the spot with the grenade in hand
/// and throws until it lands within the hit radius cs2m_train_hits times; then the next lineup; when every player
/// training has finished the map, the server changes to the next map that has lineups and the trainer carries on there
/// (not while someone who isn't training is on the server).
/// </summary>
public partial class CaptureThrowsPlugin
{
    // Set by CS2 Manager's Practice preset (cfg/cs2m/active.cfg); these are the defaults without it.
    // Strings on purpose: CounterStrikeSharp strips the quotes around a value only for string cvars, and the cfg quotes
    // every value (an int cvar refused "5" on a real server).
    public FakeConVar<string> TrainHitsCvar = new("cs2m_train_hits", "Lineup trainer: hits needed per lineup", "5");
    public FakeConVar<string> TrainRadiusCvar = new("cs2m_train_radius", "Lineup trainer: hit radius in game units", "80");
    public FakeConVar<string> TrainMissResetsCvar = new("cs2m_train_miss_resets", "Lineup trainer: 1 = a miss resets the hit count", "1");
    public FakeConVar<string> TrainModeCvar = new("cs2m_train_mode", "Lineup trainer: easy (spot and aim), medium (spot), hard (near the spot)", "easy");
    public FakeConVar<string> TrainModeJumpsCvar = new("cs2m_train_mode_jumps", "Skill jump trainer: easy (trail and end circle), medium (end circle), hard (nothing)", "easy");
    public FakeConVar<string> TrainModeBoostsCvar = new("cs2m_train_mode_boosts", "Boost trainer: easy (trail and end circle), medium (end circle), hard (nothing)", "easy");
    public FakeConVar<string> TrainModeWallbangsCvar = new("cs2m_train_mode_wallbangs", "Wallbang trainer: easy (spot, aim, circle, walls), medium (spot, circle), hard (near the spot, nothing)", "easy");

    private static readonly string[] Modes = Levels.Modes;

    /// <summary>
    /// The player's difficulty for the current lineup: every /hint makes it one step easier. The first one on hard
    /// only says how it is thrown (HowFor), so the spot comes with the second.
    /// </summary>
    private string ModeFor(CCSPlayerController p)
    {
        var (own, hints) = (OwnMode(p, Trainee(p)?.Bangs == true ? Kind.Wallbangs : Kind.Lineups), Trainee(p)?.Hints ?? 0);
        if (own == "hard" && hints > 0) hints--;
        return Modes[Math.Max(0, Array.IndexOf(Modes, own) - hints)];
    }

    /// <summary>Difficulties the players picked, kept over server restarts.</summary>
    private Levels _levels = null!;

    /// <summary>The player's own difficulty for this kind, else the gamemode's.</summary>
    private string OwnMode(CCSPlayerController p, Kind kind = Kind.Lineups)
    {
        if (_levels.Get(p.SteamID, kind) is { } mine) return mine;
        var c = kind switch { Kind.Jumps => TrainModeJumpsCvar, Kind.Boosts => TrainModeBoostsCvar, Kind.Wallbangs => TrainModeWallbangsCvar, _ => TrainModeCvar };
        var m = c.Value.Trim().Trim('"').ToLowerInvariant();
        return Modes.Contains(m) ? m : "easy";
    }

    private static int CvarInt(FakeConVar<string> c, int fallback) =>
        int.TryParse(c.Value.Trim().Trim('"'), NumberStyles.Integer, CultureInfo.InvariantCulture, out var v) ? v : fallback;
    private int TrainRadius => Math.Clamp(CvarInt(TrainRadiusCvar, 80), 1, 2000);
    private bool TrainMissResets => CvarInt(TrainMissResetsCvar, 1) != 0;

    private const float MapChangeDelay = 10f;

    private sealed class Training
    {
        public string Map = "";
        public int Index, Hits, Throws, Misses;
        public bool MapDone;
        public bool Bangs;     // /train wall: the wallbangs; else the grenade lineups
        public string? Only;   // /train smokes, flashes, mollies, he: only that grenade (smoke, flash, molly, he); null = all of them
        public bool Announce;  // the current lineup is still to be said (map just changed, not spawned yet)
        public CsTeam Team;    // to rejoin after a map change
        public int Hints;      // /hint, for the current lineup
        public string Last = "";  // the map's last lineup and its hits, shown once the map is done
        public readonly HashSet<string> DoneMaps = new();
    }

    private TrainerData _data = new();
    private bool _changingMap;
    private string _changeTo = "";
    private float _changeAt;
    private CounterStrikeSharp.API.Modules.Timers.Timer? _changeTimer;
    private int _hudTick;
    private static readonly Random Rng = new();

    /// <summary>The status stays on screen outside warmup (redrawn); in warmup it only shows on new lineup, hit, miss.</summary>
    private void TrainerHud()
    {
        if (++_hudTick % 16 != 0) return;
        OneGrenadeTick();
        if (InWarmup()) return;
        foreach (var p in Utilities.GetPlayers())
            if (p.IsValid && !p.IsBot && Trainee(p) != null) TrainerStatus(p);
    }

    private void LoadTrainer()
    {
        _levels = new Levels(Path.Combine(Path.GetDirectoryName(AccessPath)!, "difficulty.json"));
        Console.WriteLine($"[CaptureThrows] trainer difficulties of {_levels.Players} player(s)");
        // Server console only, for testing hard's start: five places near x y z.
        AddCommand("css_cs2m_near", "", (p, i) =>
        {
            if (p != null || i.ArgCount < 4) return;
            float F(int n) => float.Parse(i.GetArg(n), CultureInfo.InvariantCulture);
            var at = new[] { F(1), F(2), F(3) };
            for (var k = 0; k < 5; k++)
            {
                var sw = System.Diagnostics.Stopwatch.StartNew();
                var g = NearSpot(at, null);
                Console.WriteLine("[CaptureThrows] near: " + (g != null ? $"{g[0]:0} {g[1]:0} {g[2]:0} ({MathF.Sqrt(Sq(g[0] - at[0]) + Sq(g[1] - at[1])):0} units, {g[2] - at[2]:0} up)" : "none") + $" {sw.Elapsed.TotalMilliseconds:0.0} ms");
            }
        });
        AddCommand("css_train", "Lineup trainer on/off; /train smokes|flashes|mollies|he: only those; /train wall: the wallbangs; /train jumps, /train boosts [number]: the skill jump and boost trainers; /train reset (back to the spot), /train easy|medium|hard", (p, i) => Cmd(p, i, () =>
        {
            var a = Arg(i).ToLowerInvariant();
            var s = State(p!);
            var words = a.Split(' ', 2, StringSplitOptions.RemoveEmptyEntries);
            var what = words.Length > 0 ? words[0] : "";
            var level = words.Length > 1 ? words[1].Trim() : what;   // /train hard: of the trainer that runs; /train jumps hard
            var walls = what is "wall" or "walls" or "wallbang" or "wallbangs";
            var only = NadeOf(what);
            Kind? kind = what switch { "jumps" or "jump" => Kind.Jumps, "boosts" or "boost" => Kind.Boosts, "lineups" or "lineup" => Kind.Lineups, _ when walls => Kind.Wallbangs, _ when only != null => Kind.Lineups,
                _ => s.Jump != null ? (s.Jump.Boosts ? Kind.Boosts : Kind.Jumps) : s.Train != null ? (s.Train.Bangs ? Kind.Wallbangs : Kind.Lineups) : null };
            if (level == "mode" || Modes.Contains(level)) SetMode(p!, s, kind, level);
            else if (what is "jumps" or "jump" or "boosts" or "boost") TrainJumps(p!, what[0] == 'b', words.Length > 1 ? words[1].Trim() : "");
            else if (a == "" && s.Jump != null) StopJumps(p!, s);
            else if (a == "") ToggleTraining(p!, s.Train?.Bangs ?? false, s.Train?.Only);
            else if (walls) { if (s.Jump != null) StopJumps(p!, s); ToggleTraining(p!, true); }
            else if (only != null) { if (s.Jump != null) StopJumps(p!, s); ToggleTraining(p!, false, only); }
            else if (a is "lineups" or "lineup") { if (s.Jump != null) StopJumps(p!, s); if (s.Train is not { Bangs: false, Only: null }) ToggleTraining(p!, false); }
            else if (a == "reset" && s.Jump != null) JumpReset(p!);   // whichever trainer runs
            else if (a == "reset") ResetSpot(p!);
            else p!.PrintToChat(Tag + "\u0004/train\u0001 on/off, \u0004/train smokes|flashes|mollies|he\u0001, \u0004/train wall\u0001, \u0004/train jumps\u0001, \u0004/train boosts\u0001, \u0004/train reset\u0001, \u0004/n\u0001 (next one), \u0004/hint\u0001, \u0004/train [lineups|wall|jumps|boosts] easy|medium|hard\u0001.");
        }));
        AddCommand("css_lineups", "This map's lineups (/l <number> takes you to one)", (p, i) => Cmd(p, i, () => Fetch(() => { if (p!.IsValid) ListLineups(p, Arg(i)); })));
        AddCommand("css_l", "Go to a lineup from /lineups, e.g. /l 3 (or /l3)", (p, i) => Cmd(p, i, () => GoNumber(p!, Arg(i))));
        AddCommand("css_hint", "Trainer: what the next easier difficulty shows", (p, i) => Cmd(p, i, () => { if (State(p!).Jump is { } j) JumpHint(p!, j); else Hint(p!); }));
        // /l1 to /l99: the number in the command itself, one less space to type.
        for (var n = 1; n <= MaxLineupCommands; n++)
        {
            var number = n.ToString(CultureInfo.InvariantCulture);
            AddCommand($"css_l{number}", $"Go to lineup {number} from /lineups", (p, i) => Cmd(p, i, () => GoNumber(p!, number)));
        }
        RegisterListener<Listeners.OnMapStart>(map =>
        {
            _changingMap = false; _changeTimer = null;
            StopTrainersOnMap(map);
            AddTimer(2f, () => Fetch(ResumeAll));
        });
        // After the trainer changed the map, a trainee who has to pick a team again goes back to the one they had.
        RegisterEventHandler<EventPlayerConnectFull>((e, _) =>
        {
            if (e.Userid is { IsValid: true, IsBot: false } p && Trains(p)) AddTimer(1.5f, () => Rejoin(p));
            if (e.Userid is { IsValid: true, IsBot: false } q && _mapStopped.Remove(q.SteamID))
                AddTimer(3f, () => { if (q.IsValid) q.PrintToChat(Tag + "The trainer stopped: the map changed." + (MayTrain(q) ? " \u0004/train\u0001 starts it again." : "")); });
            return HookResult.Continue;
        });
        RegisterEventHandler<EventPlayerSpawn>((e, _) =>
        {
            // A respawn puts the trainee back the way a new lineup does (their difficulty).
            if (e.Userid is { IsValid: true } p && Trainee(p) != null && State(p).Adjust == null) AddTimer(0.3f, () => { if (p.IsValid) PutOnLineup(p, false); });
            return HookResult.Continue;
        });
        Fetch(null);
    }

    private Training? Trainee(CCSPlayerController p) => _players.TryGetValue(p.SteamID, out var s) ? s.Train : null;

    /// <summary>Training anything: lineups, skill jumps or boosts, in a gamemode that has the trainer. The map changes when all of them are done with it.</summary>
    private bool Trains(CCSPlayerController p) => _players.TryGetValue(p.SteamID, out var s) && (s.Train != null || s.Jump != null) && MayTrain(p);

    private bool MapDoneFor(CCSPlayerController p) => Trainee(p)?.MapDone ?? State(p).Jump?.MapDone ?? true;

    private HashSet<string> DoneMapsOf(CCSPlayerController p) => Trainee(p)?.DoneMaps ?? State(p).Jump?.DoneMaps ?? new();

    /// <summary>Whether a map has something for what the player trains.</summary>
    private bool Has(CCSPlayerController p, string map) => State(p).Jump is { } j
        ? _data.Jumps.Any(m => m.Map == map && m.Jumps.Any(x => x.Bases.Count > 0 == j.Boosts))
        : _data.Maps.Any(m => m.Map == map && m.Lineups.Any(l => Trains(Trainee(p), l)));

    /// <summary>...and they have not done it yet.</summary>
    private bool WorkOn(CCSPlayerController p, string map) => !DoneMapsOf(p).Contains(map) && Has(p, map);

    /// <summary>What a player trains, for chat: "lineup", "skill jump" or "boost".</summary>
    private string WhatOf(CCSPlayerController p) => State(p).Jump is { } j ? Things(j.Boosts, 1) : Trainee(p)?.Bangs == true ? "wallbang" : NadeName(Trainee(p)?.Only);

    private List<Lineup> LineupsHere() => _data.Maps.FirstOrDefault(m => m.Map == Server.MapName)?.Lineups ?? new();

    private static bool IsBang(Lineup l) => l.Type == "wallbang";

    /// <summary>Whether a lineup is one the trainer goes through: a wallbang (/train wall), that grenade (/train smokes) or any grenade (/train).</summary>
    private static bool Trains(Training? t, Lineup l) => t?.Bangs == true ? IsBang(l) : !IsBang(l) && (t?.Only == null || l.Type == t.Only);

    private static bool Trains(bool bangs, string? only, Lineup l) => bangs ? IsBang(l) : !IsBang(l) && (only == null || l.Type == only);

    /// <summary>The grenade a /train word names: smokes, flashes, mollies (molotovs, incs), he; null for anything else.</summary>
    private static string? NadeOf(string w) => w switch
    {
        "smoke" or "smokes" => "smoke",
        "flash" or "flashes" or "flashbang" or "flashbangs" => "flash",
        "molly" or "mollies" or "mollys" or "molotov" or "molotovs" or "inc" or "incs" or "incendiary" or "incendiaries" or "fire" or "fires" => "molly",
        "he" or "hes" or "hegrenade" or "hegrenades" or "grenade" or "grenades" => "he",
        _ => null,
    };

    /// <summary>A lineup of that grenade, for chat (plural with an s; "molly" -> "mollies").</summary>
    private static string NadeName(string? only, bool many = false) => (only, many) switch
    {
        ("smoke", _) => many ? "smokes" : "smoke",
        ("flash", _) => many ? "flashes" : "flash",
        ("molly", _) => many ? "mollies" : "molly",
        ("he", _) => many ? "HE grenades" : "HE grenade",
        _ => many ? "lineups" : "lineup",
    };

    private static string TrainWord(string? only) => only switch { "smoke" => "smokes", "flash" => "flashes", "molly" => "mollies", "he" => "he", _ => "" };

    /// <summary>What a trainee goes through on this map: the wallbangs (/train wall), one grenade (/train smokes) or the grenade lineups (/train).</summary>
    private List<Lineup> TrainList(Training? t) => LineupsHere().Where(l => Trains(t, l)).ToList();

    /// <summary>Get the playbook's lineups from the manager, then run <paramref name="then"/> on the game thread.</summary>
    private void Fetch(Action? then)
    {
        var url = Config.ManagerUrl.TrimEnd('/') + "/api/trainer";
        var token = Config.Token;
        _ = Task.Run(async () =>
        {
            TrainerData? data = null;
            try
            {
                using var req = new HttpRequestMessage(HttpMethod.Get, url);
                if (!string.IsNullOrEmpty(token)) req.Headers.Authorization = new AuthenticationHeaderValue("Bearer", token);
                using var res = await Http.SendAsync(req);
                if (res.IsSuccessStatusCode) data = JsonSerializer.Deserialize<TrainerData>(await res.Content.ReadAsStringAsync());
                else Console.WriteLine($"[CaptureThrows] /api/trainer: manager answered {(int)res.StatusCode}");
            }
            catch (Exception e) { Console.WriteLine($"[CaptureThrows] could not reach {url}: {e.Message}"); }
            Server.NextFrame(() =>
            {
                if (data != null) _data = data;
                then?.Invoke();
            });
        });
    }

    // ------------------------------------------------------------------ /lineups and /l

    private const int ListPage = 8, MaxLineupCommands = 99;

    private void ListLineups(CCSPlayerController p, string arg)
    {
        var here = LineupsHere();
        if (here.Count == 0) { p.PrintToChat(Tag + "No lineups for this map yet: throw one, \u0004/rec\u0001 it and import it in CS2 Manager, Captures."); return; }
        var pages = (here.Count + ListPage - 1) / ListPage;
        var page = int.TryParse(arg, out var n) ? Math.Clamp(n, 1, pages) : 1;
        p.PrintToChat(Tag + $"Lineups on {Server.MapName}" + (pages > 1 ? $" (page {page} of {pages})" : "") + ": \u0004/l <number>\u0001 or \u0004/l3\u0001");
        for (var i = (page - 1) * ListPage; i < Math.Min(here.Count, page * ListPage); i++)
            p.PrintToChat($" \u0004{i + 1}\u0001 {Labels.GetValueOrDefault(here[i].Type, here[i].Type)}: {Title(here[i])}");
        if (page < pages) p.PrintToChat($" More: \u0004/lineups {page + 1}");
    }

    /// <summary>/l N or /lN: the Nth lineup in /lineups (same order; fetched again only if nothing is loaded yet).</summary>
    private void GoNumber(CCSPlayerController p, string arg)
    {
        if (!int.TryParse(arg, out var n)) { p.PrintToChat(Tag + "Which one? \u0004/lineups\u0001 lists them, then e.g. \u0004/l 3\u0001 or \u0004/l3"); return; }
        void Go()
        {
            if (!p.IsValid) return;
            var here = LineupsHere();
            if (n < 1 || n > here.Count) { p.PrintToChat(Tag + $"There {(here.Count == 1 ? "is 1 lineup" : $"are {here.Count} lineups")} on this map: \u0004/lineups"); return; }
            GoTo(p, here[n - 1], true);
        }
        if (LineupsHere().Count == 0) Fetch(Go); else Go();
    }

    private static string Title(Lineup l) => string.IsNullOrWhiteSpace(l.Name) ? Labels.GetValueOrDefault(l.Type, l.Type) : l.Name;

    // ------------------------------------------------------------------ going to a lineup

    /// <summary>Put the player on the lineup's spot, looking where it was thrown from, with that grenade in hand.</summary>
    private void GoTo(CCSPlayerController p, Lineup l, bool say)
    {
        var pawn = p.PlayerPawn.Value;
        if (pawn == null || !pawn.IsValid || pawn.LifeState != (byte)LifeState_t.LIFE_ALIVE) { p.PrintToChat(Tag + "Join a team first."); return; }
        TeleportLooking(pawn, new Vector(l.Pos[0], l.Pos[1], l.Pos[2]), l.Ang[0], l.Ang[1]);
        GiveFor(p, l);
        if (say) p.PrintToChat(Tag + $"\u0004{Title(l)}\u0001" + (l.How.Length > 0 ? $": {l.How}" : ""));
    }

    private static string WeaponFor(CCSPlayerController p, string type) => type switch
    {
        "smoke" => "weapon_smokegrenade",
        "flash" => "weapon_flashbang",
        "he" => "weapon_hegrenade",
        "molly" => p.Team == CsTeam.CounterTerrorist ? "weapon_incgrenade" : "weapon_molotov",
        _ => "",
    };

    /// <summary>Give the grenade if the player has none of that type, then switch to it.</summary>
    private static void GiveGrenade(CCSPlayerController p, string type)
    {
        var weapon = WeaponFor(p, type);
        var pawn = p.PlayerPawn.Value;
        if (weapon.Length == 0 || pawn?.WeaponServices == null) return;
        var alt = type == "molly" ? (weapon == "weapon_molotov" ? "weapon_incgrenade" : "weapon_molotov") : weapon;
        var has = pawn.WeaponServices.MyWeapons.Any(w => w.IsValid && w.Value != null && (w.Value.DesignerName == weapon || w.Value.DesignerName == alt));
        if (!has) p.GiveNamedItem(weapon);
        var use = has && type == "molly" && !pawn.WeaponServices.MyWeapons.Any(w => w.Value?.DesignerName == weapon) ? alt : weapon;
        Server.NextFrame(() => { if (p.IsValid) p.ExecuteClientCommandFromServer("use " + use); });
    }

    // ------------------------------------------------------------------ the trainer

    /// <summary>
    /// /train (grenade lineups), /train smokes (one grenade) or /train wall (wallbangs): on, or off when that one runs.
    /// Another one running is swapped for it.
    /// </summary>
    private void ToggleTraining(CCSPlayerController p, bool bangs, string? only = null)
    {
        var s = State(p);
        if (bangs) only = null;
        if (s.Train is { } on && on.Bangs == bangs && on.Only == only)
        {
            s.Train = null;
            p.PrintToChat(Tag + "Trainer stopped.");
            EndStatus(p);
            CheckMapDone();
            return;
        }
        Fetch(() =>
        {
            if (!p.IsValid) return;
            var what = bangs ? "wallbang" : NadeName(only);
            var whats = bangs ? "wallbangs" : NadeName(only, true);
            if (!_data.Maps.Any(m => m.Lineups.Any(l => Trains(bangs, only, l))))
            {
                p.PrintToChat(Tag + $"No {whats} recorded in game yet. Record one with /rec and import it in CS2 Manager first.");
                return;
            }
            s.Jump = null;   // one trainer at a time
            s.Train = new Training { Map = Server.MapName, Bangs = bangs, Only = only };
            var kind = bangs ? Kind.Wallbangs : Kind.Lineups;
            var task = bangs ? $"kill the bot through the wall \u0004{Need}\u0001 times{(TrainMissResets ? " in a row" : "")}"
                : $"land each {what} \u0004{Need}\u0001 times{(TrainMissResets ? " in a row" : "")} (within {TrainRadius} units)";
            var cmd = bangs ? "/train wall" : only != null ? "/train " + TrainWord(only) : "/train";
            p.PrintToChat(Tag + $"{(bangs ? "Wallbang trainer" : only != null ? char.ToUpperInvariant(whats[0]) + whats[1..] + " trainer" : "Trainer")} on ({ModeFor(p)}): {task}. {(OwnMode(p, kind) == "easy" ? "" : "/hint for help, ")}/train reset back to the spot and aim, /n next {what}, {cmd} easy|medium|hard, {cmd} stops.");
            if (TrainList(s.Train).Count == 0) { s.Train.MapDone = true; p.PrintToChat(Tag + $"No {whats} on this map."); CheckMapDone(); return; }
            PutOnLineup(p, true);
        });
    }

    private int Need => Math.Clamp(CvarInt(TrainHitsCvar, 5), 1, 100);

    private void Rejoin(CCSPlayerController p)
    {
        if (!p.IsValid) return;
        CsTeam team;
        if (Trainee(p) is { } t) { if (t.Map == Server.MapName && !t.Announce) return; team = t.Team; }
        else if (State(p).Jump is { } j) { team = j.Team; ResumeJumps(p, State(p), j); }
        else return;
        // Their side from before, else T: nobody picks a team after a map change the trainer made.
        JoinSide(p, team is CsTeam.Terrorist or CsTeam.CounterTerrorist ? team : CsTeam.Terrorist, Trains);
    }

    /// <summary>A player still without a side (after a map change the plugin made) joins one and is spawned.</summary>
    private void JoinSide(CCSPlayerController p, CsTeam team, Func<CCSPlayerController, bool> still)
    {
        if (p.Team is CsTeam.None or CsTeam.Spectator) p.ChangeTeam(team);
        SpawnTrainee(p, 6, still);
    }

    /// <summary>
    /// Joining a team from the server in the middle of a round leaves the player dead with nothing to respawn from
    /// (seen on a real server: the red death view after the trainer's map change), so spawn them; their spawn puts them on the lineup.
    /// </summary>
    private void SpawnTrainee(CCSPlayerController p, int tries, Func<CCSPlayerController, bool> still)
    {
        AddTimer(0.5f, () =>
        {
            if (!p.IsValid || !still(p) || Alive(p)) return;
            if (p.Team is CsTeam.Terrorist or CsTeam.CounterTerrorist) p.Respawn();
            if (tries > 1) SpawnTrainee(p, tries - 1, still);
        }, CounterStrikeSharp.API.Modules.Timers.TimerFlags.STOP_ON_MAPCHANGE);
    }

    /// <summary>How it is thrown; hard leaves that for the player to know, until they ask for a hint.</summary>
    private string HowFor(CCSPlayerController p, Lineup l) => ModeFor(p) == "hard" && Trainee(p) is not { Hints: > 0 } ? "" : l.How;

    /// <summary>Put a trainee on their current lineup. A trainee on a different map starts this map from the top.</summary>
    private void PutOnLineup(CCSPlayerController p, bool say)
    {
        var t = Trainee(p);
        if (t == null || _changingMap) return;
        var here = TrainList(Trainee(p));
        if (t.Map != Server.MapName)
        {
            t.Map = Server.MapName; t.Index = 0; t.Hits = 0; t.Throws = 0; t.Misses = 0; t.Hints = 0; t.Last = ""; t.MapDone = here.Count == 0;
            t.Announce = true;
        }
        if (t.MapDone || t.Index >= here.Count) return;
        if (t.Announce)
        {
            if (!Alive(p)) return;   // still loading in or picking a team: their spawn brings them here
            t.Announce = false; say = true;
        }
        t.Team = p.Team;
        var l = here[t.Index];
        Place(p, l, ModeFor(p));
        if (say) p.PrintToChat(Tag + $"{(t.Bangs ? "Wallbang" : "Lineup")} {t.Index + 1}/{here.Count}: \u0004{Title(l)}\u0001" + (HowFor(p, l) is { Length: > 0 } how ? $" ({how})" : ""));
        TrainerStatus(p);
    }

    /// <summary>
    /// easy: on the spot, aimed. medium: on the spot, the player's own view. hard: 500-1000 units from the spot, somewhere
    /// they can walk back from, with their own view: they find both (NearSpot).
    /// </summary>
    private void Place(CCSPlayerController p, Lineup l, string mode)
    {
        var pawn = p.PlayerPawn.Value;
        if (pawn == null || !pawn.IsValid || pawn.LifeState != (byte)LifeState_t.LIFE_ALIVE) { p.PrintToChat(Tag + "Join a team first."); return; }
        var spot = new Vector(l.Pos[0], l.Pos[1], l.Pos[2]);
        if (mode == "easy") TeleportLooking(pawn, spot, l.Ang[0], l.Ang[1]);
        else if (mode == "medium") pawn.Teleport(spot, null, new Vector(0, 0, 0));
        else if (NearSpot(l.Pos, pawn) is { } near) pawn.Teleport(new Vector(near[0], near[1], near[2]), null, new Vector(0, 0, 0));
        else
        {
            // Nowhere found (a tight corner): thrown off the spot in a random direction, a short hop.
            var a = (float)(Rng.NextDouble() * Math.PI * 2);
            pawn.Teleport(spot, null, new Vector(MathF.Cos(a) * 230f, MathF.Sin(a) * 230f, 160f));
        }
        GiveFor(p, l);
    }

    /// <summary>Hard's start: how far from the spot in a straight line (units).</summary>
    private const float NearMin = 500f, NearMax = 1000f;

    /// <summary>
    /// A random place 500-1000 units from the spot (in a straight line) that a player can walk to: a random walk from
    /// the spot in straight hops of 150-400 units along the floor, until it is past a distance picked at random for that
    /// walk (so starts spread over the whole range). Each hop is a body-sized trace lifted over steps and ends on floor
    /// at most 64 below or 18 above where it started, so it never lands on a roof or behind a clip brush. 128 walks of
    /// up to 12 hops; the farthest place in range any of them reached when none got past its distance; null when
    /// none came within 500.
    /// </summary>
    private static float[]? NearSpot(float[] spot, CCSPlayerPawn? pawn)
    {
        var mins = new Vector(-16, -16, 0);
        var maxs = new Vector(16, 16, 54);
        bool Fits(Vector at) => !Trace.TraceHullShape(at, at, mins, maxs, pawn!, WorldOnly()).IsAllSolid;
        // Where a body fits at the spot: as it is, else a few units off a wall it is pressed against (a saved spot can
        // touch a clip brush).
        float[]? start = null;
        foreach (var off in new[] { 0f, 4f, 8f, 16f })
        {
            for (var k = 0; k < (off == 0 ? 1 : 8) && start == null; k++)
            {
                var at = new Vector(spot[0] + off * MathF.Cos(k * MathF.PI / 4), spot[1] + off * MathF.Sin(k * MathF.PI / 4), spot[2] + 2);
                if (Fits(at)) start = new[] { at.X, at.Y, spot[2] };
            }
            if (start != null) break;
        }
        if (start == null) return null;
        float[]? best = null;
        for (var walk = 0; walk < 128; walk++)
        {
            var at = start;
            var want = NearMin + (float)Rng.NextDouble() * (NearMax - NearMin);
            for (var hop = 0; hop < 12; hop++)
            {
                var a = Rng.NextDouble() * Math.PI * 2;
                var d = 150f + (float)Rng.NextDouble() * 250f;
                var (dx, dy) = ((float)Math.Cos(a), (float)Math.Sin(a));
                // Lifted over steps when there is head room for it.
                var from = new Vector(at[0], at[1], at[2] + 18);
                if (!Fits(from)) from = new Vector(at[0], at[1], at[2] + 2);
                var tr = Trace.TraceHullShape(from, new Vector(from.X + dx * d, from.Y + dy * d, from.Z), mins, maxs, pawn!, WorldOnly());
                if (tr.IsAllSolid) continue;
                var got = d * tr.Fraction - 8f;   // a little back from any wall
                if (got < 48f) continue;
                if (GroundAt(from.X + dx * got, from.Y + dy * got, from.Z, from.Z - at[2] + 64) is not { } g) continue;
                at = g;
                var far = JumpTrack.Flat(at, spot);
                if (far > NearMax) break;   // overshot: a new walk
                if (far < NearMin) continue;
                if (far >= want) return at;
                if (best == null || far > JumpTrack.Flat(best, spot)) best = at;
            }
        }
        return best;
    }

    /// <summary>A trainee who moved into the throw (tap W, running) goes back to the spot this long after it.</summary>
    private const float BackDelay = 0.16f, BackHold = 1f;

    private sealed class BackToSpot
    {
        public string Lineup = "";
        public float At;
        public bool Placed;
    }

    /// <summary>easy: spot and aim, medium: the spot. hard leaves them where they are: finding the spot is the point.</summary>
    private void BackAfterThrow(CCSPlayerController p, PlayerState s, string lineup)
    {
        if (ModeFor(p) != "hard") s.Back = new BackToSpot { Lineup = lineup, At = Server.CurrentTime + BackDelay };
    }

    /// <summary>
    /// Every tick: puts them back when it is time. Whoever still holds a movement key would run off again, so they are
    /// kept on the spot until the keys are let go (a second at most). The next grenade comes when this one has landed.
    /// </summary>
    private void BackTick()
    {
        foreach (var (id, s) in _players)
        {
            if (s.Back is not { } b || Server.CurrentTime < b.At) continue;
            var p = Utilities.GetPlayerFromSteamId(id);
            var pawn = p?.PlayerPawn.Value;
            var here = TrainList(s.Train);
            if (p == null || pawn is not { IsValid: true } || pawn.AbsOrigin == null || pawn.LifeState != (byte)LifeState_t.LIFE_ALIVE
                || s.Train is not { MapDone: false } t || t.Index >= here.Count || here[t.Index].Id != b.Lineup || Server.CurrentTime > b.At + BackHold) { s.Back = null; continue; }
            var l = here[t.Index];
            var spot = new Vector(l.Pos[0], l.Pos[1], l.Pos[2]);
            if (!b.Placed)
            {
                b.Placed = true;
                if (ModeFor(p) == "easy") TeleportLooking(pawn, spot, l.Ang[0], l.Ang[1]);
                else pawn.Teleport(spot, null, new Vector(0, 0, 0));
                continue;
            }
            if ((p.Buttons & (PlayerButtons.Forward | PlayerButtons.Back | PlayerButtons.Moveleft | PlayerButtons.Moveright)) == 0) { s.Back = null; continue; }
            if (Sq(pawn.AbsOrigin.X - spot.X) + Sq(pawn.AbsOrigin.Y - spot.Y) > 1f) pawn.Teleport(spot, null, new Vector(0, 0, 0));
        }
    }

    private void ResetSpot(CCSPlayerController p)
    {
        var t = Trainee(p);
        var here = TrainList(Trainee(p));
        if (t == null || t.MapDone || t.Index >= here.Count) { p.PrintToChat(Tag + "The trainer is off. /train (or /train wall) starts it."); return; }
        Place(p, here[t.Index], "easy");
    }

    /// <summary>/train easy|medium|hard for one kind; "mode", or no trainer on and none named, shows all three.</summary>
    private void SetMode(CCSPlayerController p, PlayerState s, Kind? kind, string mode)
    {
        if (kind is not { } k || !Modes.Contains(mode))
        {
            p.PrintToChat(Tag + $"Trainer difficulty: lineups \u0004{OwnMode(p)}\u0001, wallbangs \u0004{OwnMode(p, Kind.Wallbangs)}\u0001, skill jumps \u0004{OwnMode(p, Kind.Jumps)}\u0001, boosts \u0004{OwnMode(p, Kind.Boosts)}\u0001.");
            p.PrintToChat(Tag + "To change it: /train <lineups, wall, jumps or boosts> <easy, medium or hard>");
            return;
        }
        _ = _levels.Set(p.SteamID, k, mode);
        if (k is Kind.Lineups or Kind.Wallbangs)
        {
            var bangs = k == Kind.Wallbangs;
            var mine = s.Train is { } t0 && t0.Bangs == bangs;
            if (mine) s.Train!.Hints = 0;
            p.PrintToChat(Tag + $"{(bangs ? "Wallbangs" : "Lineups")} on \u0004{mode}\u0001: " + (bangs
                    ? mode switch { "easy" => "on the spot, aimed, the circle on the wall, players seen through walls.", "medium" => "on the spot, the circle on the wall.", _ => "near the spot, nothing drawn." }
                    : mode switch { "easy" => "on the spot, aimed.", "medium" => "on the spot, you find the aim.", _ => "near the spot, you find both." })
                + (mine ? $" From the next {(bangs ? "wallbang" : "lineup")}; \u0004/train reset\u0001 puts you on the exact spot." : ""));
            return;
        }
        if (s.Jump is { } t && t.Boosts == (k == Kind.Boosts)) t.Hints = 0;   // drawn at once
        p.PrintToChat(Tag + (k == Kind.Boosts ? "Boosts on " : "Skill jumps on ") + JumpShows(mode));
    }

    /// <summary>
    /// /hint: what the next easier difficulty shows, for this lineup only. hard: how it is thrown, then the
    /// spot, then the aim. medium: the aim.
    /// </summary>
    private void Hint(CCSPlayerController p)
    {
        var t = Trainee(p);
        var here = TrainList(Trainee(p));
        if (t == null || t.MapDone || t.Index >= here.Count) { p.PrintToChat(Tag + "Hints are for the trainer. /train starts it."); return; }
        var l = here[t.Index];
        if (ModeFor(p) == "easy") p.PrintToChat(Tag + "That is everything there is: the spot, the aim" + (l.How.Length > 0 ? $" and {l.How}." : "."));
        else
        {
            t.Hints++;
            if (ModeFor(p) == "hard" && l.How.Length == 0) t.Hints++;   // nothing saved about the throw: on to the spot
            p.PrintToChat(Tag + ModeFor(p) switch
            {
                "hard" => $"Hint: \u0004{l.How}\u0001. \u0004/hint\u0001 again for the spot.",
                "medium" => "Hint: this is the spot. \u0004/hint\u0001 again for the aim.",
                _ => "Hint: this is the aim.",
            });
            if (ModeFor(p) == "hard") { TrainerStatus(p); return; }   // they stay where they are
        }
        Place(p, l, ModeFor(p));
        TrainerStatus(p);
    }

    /// <summary>/next, /n: the next lineup, jump or boost, whichever is trained.</summary>
    private void TrainNext(CCSPlayerController? player, CounterStrikeSharp.API.Modules.Commands.CommandInfo info) => Cmd(player, info, () =>
    {
        var p = player!;
        var s = State(p);
        if (s.Jump != null) NextJump(p, s, s.Jump, "Skipped.");
        else if (s.Train != null) Next(p, s.Train, "Skipped.");
        else p.PrintToChat(Tag + "The trainer is off. \u0004/train\u0001 starts it.");
    });

    /// <summary>Takes the status off the screen: an empty one stays there as a thin bar, so a last word for a second.</summary>
    private static void EndStatus(CCSPlayerController p) => p.PrintToCenterHtml("<font color='#aaa'>Trainer stopped</font>", 1);

    private void Next(CCSPlayerController p, Training t, string why)
    {
        var here = TrainList(t);
        t.Last = t.Hits < Need || t.Index >= here.Count ? "" :
            $"{Html(Title(here[t.Index]))} <font color='#aaa'>{t.Index + 1}/{here.Count}</font><br>{(t.Bangs ? "Kills" : "Hits")} <font color='#9f9'>{t.Hits}</font>/{Need}";
        t.Index++; t.Hits = 0; t.Throws = 0; t.Misses = 0; t.Hints = 0;
        ClearForTrainee(p);
        if (t.Index < here.Count) { p.PrintToChat(Tag + why); PutOnLineup(p, true); return; }
        t.MapDone = true;
        t.DoneMaps.Add(Server.MapName);
        p.PrintToChat(Tag + $"{why} That was the last {(t.Bangs ? "wallbang" : NadeName(t.Only))} on {Server.MapName}.");
        CheckMapDone();
        TrainerStatus(p);
    }

    /// <summary>
    /// When nobody training (lineups, skill jumps or boosts) has anything left here, change to the next map in the
    /// playbook that has something for one of them. The trainers carry on there by themselves; any other map change stops them (Leftovers.cs). Not while someone who
    /// isn't training is on: their game would change under them.
    /// </summary>
    private void CheckMapDone()
    {
        var trainees = Utilities.GetPlayers().Where(p => p.IsValid && !p.IsBot && Trains(p)).ToList();
        if (_changingMap)
        {
            if (trainees.Count == 0) StayHere("Trainer stopped: staying on this map.");
            return;
        }
        if (trainees.Count == 0) return;
        var waiting = trainees.Where(p => !MapDoneFor(p)).ToList();
        if (waiting.Count > 0)
        {
            foreach (var p in trainees.Where(MapDoneFor))
                p.PrintToChat(Tag + $"Waiting for {string.Join(", ", waiting.Select(w => w.PlayerName))} to finish this map.");
            return;
        }
        var order = _data.Maps.Select(m => m.Map).Concat(_data.Jumps.Select(m => m.Map)).Distinct().ToList();
        var at = order.IndexOf(Server.MapName);
        string? next = null;
        for (var i = 1; i <= order.Count && next == null; i++)
        {
            var m = order[((at < 0 ? -1 : at) + i + order.Count) % order.Count];
            if (m != Server.MapName && Server.IsMapValid(m) && trainees.Any(p => WorkOn(p, m))) next = m;
        }
        if (next == null)
        {
            foreach (var p in trainees)
            {
                var what = WhatOf(p);
                var only = !order.Any(m => m != Server.MapName && Has(p, m));
                p.PrintToChat(Tag + $"\u0004Every {what} done!\u0001 " + (only ? $"No other map has {what}s yet. " : "") + "Trainer stopped.");
                // Nothing redraws the status once the trainer is off: say it here, or the last "4/5" stays on screen.
                var last = Trainee(p)?.Last ?? State(p).Jump?.Last ?? "";
                p.PrintToCenterHtml($"<font color='#9f9'>Every {what} done!</font>" + (last.Length > 0 ? (last.StartsWith("<br>") ? last : $"<br>{last}") : ""), 6);
                State(p).Train = null;
                State(p).Jump = null;
            }
            return;
        }
        if (OthersOn())
        {
            foreach (var p in trainees)
                p.PrintToChat(Tag + $"Next up is \u0004{next}\u0001, but others are playing here: the trainer stays on this map.");
            return;
        }
        _changingMap = true;
        _changeTo = next;
        // Alone on the server: no one to warn, so at once (a moment for the line to arrive).
        var delay = Humans().Count() <= 1 ? 0.5f : MapChangeDelay;
        _changeAt = Server.CurrentTime + delay;
        var kinds = trainees.Select(WhatOf).Distinct().Select(k => k + "s").ToList();
        Server.PrintToChatAll(Tag + $"Moving to \u0004{next}\u0001 to practice its {string.Join(" and ", kinds)}"
            + (delay < 1 ? "." : $" in {MapChangeDelay:0} seconds. \u0004/c\u0001 stays here."));
        _changeTimer = AddTimer(delay, () =>
        {
            _changeTimer = null;
            if (!_changingMap) return;
            if (OthersOn()) { StayHere("Someone joined: staying on this map. \u0004/map\u0001 starts a vote."); return; }
            if (!Humans().Any()) { _changingMap = false; return; }   // everyone left
            MoveTrainers(next);
        }, CounterStrikeSharp.API.Modules.Timers.TimerFlags.STOP_ON_MAPCHANGE);
    }

    private bool OthersOn() => Humans().Any(p => !Trains(p));

    private void StayHere(string why)
    {
        _changeTimer?.Kill();
        _changeTimer = null;
        _changingMap = false;
        Server.PrintToChatAll(Tag + why);
    }

    private void ResumeAll()
    {
        foreach (var p in Utilities.GetPlayers().Where(p => p.IsValid && !p.IsBot && Trains(p)))
        {
            Rejoin(p);
            if (Trainee(p) != null) PutOnLineup(p, true);
            else if (State(p).Jump is { } j) ResumeJumps(p, State(p), j);
        }
        CheckMapDone();
    }

    /// <summary>A trainee's grenade went off (or vanished): count it, then put them back or move on.</summary>
    private void Judge(CCSPlayerController? p, string lineupId, float[]? land)
    {
        if (p == null || !p.IsValid) return;
        var t = Trainee(p);
        var here = TrainList(Trainee(p));
        if (t == null || t.MapDone || t.Index >= here.Count || here[t.Index].Id != lineupId) return;
        var l = here[t.Index];
        // A flash with a bot to blind counts by the bot (player_blind may come just after the burst).
        if (land != null && l.Type == "flash" && TrainingFlashBot(p) == l) { var at = Server.CurrentTime; AddTimer(0.15f, () => JudgeFlash(p, l, at)); return; }
        var radius = l.Radius ?? TrainRadius;
        t.Throws++;
        if (land != null)
        {
            var d = MathF.Sqrt(Sq(land[0] - l.Land[0]) + Sq(land[1] - l.Land[1]) + Sq(land[2] - l.Land[2]));
            if (d <= radius)
            {
                t.Hits++;
                if (t.Hits >= Need) { Next(p, t, $"\u0004Hit {t.Hits}/{Need}\u0001, lineup done."); return; }
                p.PrintToChat(Tag + $"\u0004Hit\u0001 {t.Hits}/{Need} ({d:0} units off)");
            }
            else
            {
                t.Misses++;
                if (TrainMissResets) t.Hits = 0;
                p.PrintToChat(Tag + $"\u0002Miss\u0001 by {d - radius:0} units. {t.Hits}/{Need}");
            }
        }
        else p.PrintToChat(Tag + "That grenade never went off. Try again.");
        // No teleport here (a moving throw already went back to the spot): the player gets the next grenade; /train reset goes back too.
        TrainerStatus(p);
        AddTimer(0.4f, () => { if (p.IsValid && Trainee(p) != null) GiveFor(p, l); });
    }

    private static float Sq(float v) => v * v;

    /// <summary>
    /// The lineup and progress in the middle of the screen for a few seconds, only when something changes (new lineup,
    /// hit, miss). A message redrawn all the time fought with the warmup display.
    /// </summary>
    private void TrainerStatus(CCSPlayerController p)
    {
        var t = Trainee(p);
        if (t == null) return;
        var here = TrainList(Trainee(p));
        string html;
        if (t.MapDone || t.Index >= here.Count) html = "<font color='#9f9'>Map done</font>" + (t.Last.Length > 0 ? $"<br>{t.Last}" : "")
            + (_changingMap ? $"<br>{Html(_changeTo)} in {Math.Max(0, MathF.Ceiling(_changeAt - Server.CurrentTime)):0} s" : "");
        else
        {
            var l = here[t.Index];
            html = $"<font color='#ffd840'>{Html(Labels.GetValueOrDefault(l.Type, l.Type))}</font> {Html(Title(l))} <font color='#aaa'>{t.Index + 1}/{here.Count}</font><br>"
                + (HowFor(p, l) is { Length: > 0 } how ? $"<font color='#ccc'>{Html(how)}</font><br>" : "")
                + $"{(t.Bangs ? "Kills" : "Hits")} <font color='#9f9'>{t.Hits}</font>/{Need}" + (t.Misses > 0 ? $" <font color='#f99'>misses {t.Misses}</font>" : "");
        }
        p.PrintToCenterHtml(html, 4);
    }

    private static string Html(string s) => s.Replace("&", "&amp;").Replace("<", "&lt;").Replace(">", "&gt;");

    /// <summary>The lineup a trainee is on, if they hold its grenade type.</summary>
    private string? TrainingLineup(CCSPlayerController p, string type)
    {
        var t = Trainee(p);
        var here = TrainList(Trainee(p));
        if (t == null || t.MapDone || t.Index >= here.Count || t.Map != Server.MapName) return null;
        var l = here[t.Index];
        if (l.Type == type) return l.Id;
        p.PrintToChat(Tag + $"That is not a {Labels.GetValueOrDefault(l.Type, l.Type)}; it does not count.");
        return null;
    }
}
