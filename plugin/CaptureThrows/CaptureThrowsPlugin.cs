using System.Globalization;
using System.Net.Http.Headers;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Core.Attributes;
using CounterStrikeSharp.API.Modules.Admin;
using CounterStrikeSharp.API.Modules.Commands;
using CounterStrikeSharp.API.Modules.Cvars;
using CounterStrikeSharp.API.Modules.Entities;
using CounterStrikeSharp.API.Modules.Menu;
using CounterStrikeSharp.API.Modules.Timers;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

public class CaptureThrowsConfig : BasePluginConfig
{
    [JsonPropertyName("ManagerUrl")] public string ManagerUrl { get; set; } = "http://127.0.0.1:7878";
    [JsonPropertyName("Token")] public string Token { get; set; } = "";
    [JsonPropertyName("Enabled")] public bool Enabled { get; set; } = true;
    /// <summary>Only admins (CS2 Manager's admin list) may record lineups. The manager writes this from its settings.</summary>
    [JsonPropertyName("RequireAdmin")] public bool RequireAdmin { get; set; } = true;
    [JsonPropertyName("IncludeBots")] public bool IncludeBots { get; set; } = false;
    /// <summary>Sample the projectile every N ticks (2 gives about 32 points per second at 64 tick).</summary>
    [JsonPropertyName("PathEveryTicks")] public int PathEveryTicks { get; set; } = 2;
    /// <summary>Give up on a grenade that has not detonated after this many seconds.</summary>
    [JsonPropertyName("MaxFlightSeconds")] public float MaxFlightSeconds { get; set; } = 25f;
}

/// <summary>
/// Records grenades for CS2 Manager's playbook. Each throw by a player who may record is kept in the plugin (where they
/// stood, where they aimed, how they threw, the real path with bounces, the detonation point) and only sent to
/// POST /api/throw when they type /save after it landed, so a missed throw never reaches the playbook. /rec asks for
/// /save after each throw until one is kept. Also reports connected players (POST /api/server/players) and
/// reloads CS2 Manager's admins on `css_cs2m_reload_admins` from the server console.
/// </summary>
[MinimumApiVersion(200)]
public partial class CaptureThrowsPlugin : BasePlugin, IPluginConfig<CaptureThrowsConfig>
{
    public override string ModuleName => "CaptureThrows";
    public override string ModuleVersion => "0.96.4";
    public override string ModuleAuthor => "cs2-manager";
    public override string ModuleDescription => "Records lineups for CS2 Manager";

    public CaptureThrowsConfig Config { get; set; } = new();
    public void OnConfigParsed(CaptureThrowsConfig config) => Config = config;

    // Valve's projectile classnames. Incendiary grenades also spawn as molotov_projectile.
    private static readonly Dictionary<string, string> Types = new()
    {
        ["smokegrenade_projectile"] = "smoke",
        ["flashbang_projectile"] = "flash",
        ["hegrenade_projectile"] = "he",
        ["molotov_projectile"] = "molly",
    };
    private static readonly Dictionary<string, string> Labels = new() { ["smoke"] = "Smoke", ["flash"] = "Flash", ["he"] = "HE", ["molly"] = "Molly", ["wallbang"] = "Wallbang" };

    // Eye height fallbacks, used only if the pawn's view offset looks wrong.
    private const float EyeStanding = 64.093811f, EyeCrouched = 46.044968f;
    // Movement thresholds in units per second: with a grenade out, running is about 245 and shift-walking about 127.
    private const float StillSpeed = 5f, WalkMax = 150f;
    private const string LineupFlag = "@cs2m/lineups", RootFlag = "@css/root";
    private const string Tag = " \u0004[MGR]\u0001 ";

    private static readonly HttpClient Http = new() { Timeout = TimeSpan.FromSeconds(5) };

    // Nothing is sent without /save. Once = /rec: remind the player to /save after each throw until they keep one.
    private enum Arm { Off, Once }

    private sealed class PlayerState
    {
        public int NoclipTick = -1;
        public Arm Arm;
        public string? Name;                    // name for the throw they keep (/rec <name>)
        public Flight? Landed;                  // their last throw that landed, waiting for /save
        public RunUp? Run;                      // the movement since they last stood still, while a grenade is out
        public Hold? LastHold;                  // the grenade in hand, sampled every tick while the pin is pulled
        public float[]? LastPos, LastAng;       // where the last throw was made, for /last
        public string? LastType;                // and which grenade it was
        public Training? Train;                 // the lineup trainer, when on (/train)
        public JumpTraining? Jump;              // the skill jump trainer, when on (/train jumps, /train boosts)
        public (SkillJump Jump, MadeTry Try)? Made;   // the last jump or boost made in the trainer, for /s
        public bool Shots;                      // /shots: bullet impact boxes for this player
        public bool Walls;                      // /walls: players and bots glow through walls (Walls.cs)
        public (string Id, float From)? Adjust; // /adjust: changing this wallbang's recording, shots from then on (Wallbang.cs)
        public bool ReplacedBang;               // Replaced is a wallbang (lineup), not a jump
        public readonly List<Shot> Fired = new();   // shots while recording or training a wallbang (Wallbang.cs)
        public float BangJudged;                // the trainer judged the spray up to this shot
        public (float At, float Seconds)? Blinded;   // this player's flash blinded their trainer bot: when, how long (Flashbot.cs)
        public (float At, bool Through)? BangKill;   // the wallbang trainer's bot killed by this player: when, through a wall
        public (string Id, string Title)? Replaced;   // the last jump or boost this player's /s replaced, for /undo
        public (float[] Pos, float[] Ang)? Way;  // /waypoint, for /w
        public bool CanSwap;                    // the last /rec could be a jump or a route: /s jump, /s route swap it
        public BackToSpot? Back;                // the trainer is about to put them back after a moving throw
        public RouteRec? Route;                 // /rec, while recording
        public bool? God;                       // /god: this player's own god mode; null = the gamemode's (cs2m_godmode)
    }

    /// <summary>What the grenade and the player looked like on the last tick before release.</summary>
    private sealed class Hold
    {
        public float Strength = 1f;
        public bool JumpThrow, OnGround = true, Ducked;
        public float[] Vel = new float[3];
        public float At;
    }

    private sealed class Flight
    {
        public uint Index;
        public string Type = "";
        public int? UserId;
        public string Player = "";
        public ulong SteamId;
        public string? Name;
        public Dictionary<string, object?> Technique = new();
        public string How = "";
        public string Changed = "";             // settings that were not CS2's own when it was thrown (ChangedForThrows)
        public float[] Pos = new float[3];      // where to stand (feet): the start of the run-up, or the spot itself
        public float[] From = new float[3];     // thrower origin (feet) at release
        public List<float[]>? Run;              // the run-up, when there was one: x, y, z, seconds since its start
        public float[] Eye = new float[3];      // thrower eye position
        public float[] Ang = new float[3];      // thrower view angles: pitch, yaw, roll (pitch positive = looking down)
        public float[] Vel = new float[3];      // thrower velocity
        public float[] Release = new float[3];  // projectile start position
        public float[] Launch = new float[3];   // projectile start velocity
        public bool Ducked;
        public bool Record;                     // the player may record: keep it for /save
        public float[]? Land;                   // detonation point
        public float Seconds;                   // flight time
        public string? TrainLineup;             // the trainer lineup this throw counts for
        public float Start;                     // Server.CurrentTime at release
        public int LastSampleTick;
        public int LastBounces;
        public List<float[]> Path = new();      // x, y, z, seconds since release
        public List<int> Bounces = new();       // indexes into Path
    }

    private readonly Dictionary<uint, Flight> _flights = new();
    private readonly Dictionary<ulong, PlayerState> _players = new();
    private HashSet<ulong> _managedAdmins = new();
    /// <summary>Set at the first round start (or a hot reload on a running map): entity calls are safe from then on.</summary>
    private bool _entitiesReady;
    private string _build = "";

    public override void Load(bool hotReload)
    {
        _build = ReadBuild();
        _entitiesReady = hotReload;
        RegisterEventHandler<EventRoundStart>((_, _) => { _entitiesReady = true; return HookResult.Continue; });
        RegisterEventHandler<EventPlayerSpawn>((e, _) =>
        {
            _entitiesReady = true;
            if (e.Userid is { IsValid: true, IsBot: false } p) State(p);   // OnTick samples the grenade in hand for known players
            return HookResult.Continue;
        });
        RegisterListener<Listeners.OnEntitySpawned>(OnSpawned);
        RegisterListener<Listeners.OnTick>(OnTick);
        RegisterListener<Listeners.OnMapStart>(_ => AddTimer(3f, PostPlayers));
        RegisterListener<Listeners.OnMapEnd>(() =>
        {
            _flights.Clear();
            foreach (var st in _players.Values) { st.Landed = null; st.LastHold = null; }   // their map is gone, and its clock
            _saveTipShown.Clear();
        });
        RegisterEventHandler<EventSmokegrenadeDetonate>((e, _) => Detonated("smoke", e.Userid, e.X, e.Y, e.Z));
        RegisterEventHandler<EventFlashbangDetonate>((e, _) => Detonated("flash", e.Userid, e.X, e.Y, e.Z));
        RegisterEventHandler<EventHegrenadeDetonate>((e, _) => Detonated("he", e.Userid, e.X, e.Y, e.Z));
        RegisterEventHandler<EventMolotovDetonate>((e, _) => Detonated("molly", e.Userid, e.X, e.Y, e.Z));
        RegisterEventHandler<EventPlayerConnectFull>((_, _) => { AddTimer(1f, PostPlayers); return HookResult.Continue; });
        RegisterEventHandler<EventPlayerDisconnect>((e, _) =>
        {
            if (e.Userid is { IsValid: true } p)
            {
                // Keep a trainee's progress (lineups, jumps or boosts): they may be back, and a map change is reported this way.
                if (_players.TryGetValue(p.SteamID, out var st) && (st.Train != null || st.Jump != null)) { st.Arm = Arm.Off; st.LastHold = null; }
                else _players.Remove(p.SteamID);
            }
            if (e.Userid is { IsValid: true } left) _greeted.Remove(left.SteamID);
            var gone = e.Userid?.UserId;
            Server.NextFrame(() => PostPlayers(gone));
            return HookResult.Continue;
        });
        AddTimer(30f, () => PostPlayers(), TimerFlags.REPEAT);   // heartbeat, so the manager's list never goes stale

        AddCommand("css_rec", "Record a lineup, a route, a boost or a skill jump: /rec [name], do it, /s keeps it. /rec round [-f] [name] starts with the round", (p, i) => Cmd(p, i, () => RecCommand(p!, Arg(i))));
        AddCommand("css_save", "Same as /s: stop and keep (optional name, e.g. /save A site smoke)", (p, i) => Cmd(p, i, () => StopAny(p!, Arg(i))));
        AddCommand("css_name", "Rename your last saved lineup, e.g. /name A site smoke", (p, i) => Cmd(p, i, () => NameLast(p!, Arg(i))));
        AddCommand("css_cancel", "Same as /c: cancel what you started", (p, i) => Cmd(p, i, () => CancelAny(p!)));
        AddCommand("css_c", "Cancel what is running: a round restart countdown, your route, the /rec reminder, the trainer", (p, i) => Cmd(p, i, () => CancelAny(p!)));
        AddCommand("css_s", "Stop and keep: your recording, your last throw, the trainer (optional name, e.g. /s A site smoke)", (p, i) => Cmd(p, i, () => StopAny(p!, Arg(i))));
        AddCommand("css_menu", "The commands this gamemode allows; /menu <group or command> for more", (p, i) => Cmd(p, i, () => Menu(p!, Arg(i), MenuOut(p!, i))));
        AddCommand("css_help", "Same as /menu; /help <command>: how to use it and the commands that go with it", (p, i) => Cmd(p, i, () => Menu(p!, Arg(i), MenuOut(p!, i))));
        RegisterEventHandler<EventPlayerTeam>((e, _) =>
        {
            // Once per visit, after joining a side: where the commands are.
            if (e.Userid is { IsValid: true, IsBot: false } p && !e.Disconnect && e.Team is 2 or 3 && Config.Enabled && _greeted.Add(p.SteamID))
                AddTimer(2f, () => { if (p.IsValid) p.PrintToChat(Tag + "Type \u0004/menu\u0001 for this server's commands."); });
            return HookResult.Continue;
        });
        AddCommand("css_last", "Go back to where you threw your last grenade", (p, i) => Cmd(p, i, () => BackToLast(p!)));
        AddCommand("css_rethrow", "Throw your last grenade again", (p, i) => Cmd(p, i, () =>
        {
            // sv_rethrow_last_grenade is a cheat command: only mention cheats when they are off and it cannot work.
            if (ConVar.Find("sv_cheats")?.GetPrimitiveValue<bool>() != true) { p!.PrintToChat(Tag + "Rethrow works in the Practice gamemode."); return; }
            // After the command, like /clear: work inside it counts against the client's time budget.
            Server.NextFrame(() => Server.ExecuteCommand("sv_rethrow_last_grenade"));
            p!.PrintToChat(Tag + "Rethrowing your last grenade.");
        }));
        AddCommand("css_rcon", "Run a server command (full admins)", OnRcon);
        AddCommand("css_cs2m_reload_admins", "Reload CS2 Manager's admins (server console only)", OnReloadAdmins);

        LoadTrainer();
        LoadLeftovers();
        LoadJumps();
        LoadMaps();
        LoadGoto();
        LoadRound();
        LoadBomb();
        LoadDefuse();
        LoadBombView();
        LoadBombArrows();
        LoadHud();
        LoadMovement();
        LoadOneGrenade();
        LoadRules();
        LoadPractice();
        LoadWarmup();
        LoadAccess();
        LoadProphunt();
        LoadVote();
        LoadVersus();
        LoadSpawns();
        LoadShots();
        LoadWallbang();
        LoadWalls();
        LoadFlashbot();
        _managedAdmins = ReadManagedAdmins();
        Console.WriteLine($"[CaptureThrows] sending lineups to {Config.ManagerUrl}; recording is {(Config.RequireAdmin ? "for admins" : "open to everyone")}");
        if (hotReload) PostPlayers();
    }

    // ------------------------------------------------------------------ commands and menu

    private PlayerState State(CCSPlayerController p)
    {
        if (!_players.TryGetValue(p.SteamID, out var s)) _players[p.SteamID] = s = new PlayerState();
        return s;
    }

    /// <summary>May record lineups and routes (the gamemode's switch and the manager's "only admins record").</summary>
    private bool Allowed(CCSPlayerController p) => CanUse(p, "rec");

    private void Cmd(CCSPlayerController? p, CommandInfo info, Action run)
    {
        if (p == null || !p.IsValid) { info.ReplyToCommand("[MGR] this command is for players in the game"); return; }
        if (!Config.Enabled) { p.PrintToChat(Tag + "Lineup recording is switched off."); return; }
        var name = CmdName(info.GetArg(0));
        if (!CanUse(p, name))
        {
            p.PrintToChat(Tag + $"\u0004/{name}\u0001 " + (CmdLevel(name) == 2 ? "is for admins in this gamemode." : "is switched off in this gamemode."));
            return;
        }
        var sw = System.Diagnostics.Stopwatch.StartNew();
        run();
        if (sw.ElapsedMilliseconds >= 10) Console.WriteLine($"[CaptureThrows] {info.GetArg(0)} took {sw.ElapsedMilliseconds} ms");
    }

    private static string Arg(CommandInfo i) => i.ArgString.Trim().Trim('"').Trim();

    private static string Short(string? name) => string.IsNullOrWhiteSpace(name) ? "" : name.Length > 80 ? name[..80] : name;

    private void ArmPlayer(CCSPlayerController p, Arm arm, string? name)
    {
        var s = State(p);
        s.Arm = arm;
        s.Name = arm == Arm.Off ? null : Short(name) is { Length: > 0 } n ? n : null;
        p.PrintToChat(Tag + (arm == Arm.Off ? "Recording stopped."
            : $"Recording{(s.Name == null ? "" : $" \u0004{s.Name}\u0001")}: throw it, then \u0004/s\u0001 to keep it, or throw again. \u0004/c\u0001 stops."));
        PostPlayers();
    }

    /// <summary>/save: send the player's last throw that landed. Nothing reaches the manager without it.</summary>
    private void SaveLanded(CCSPlayerController p, string name)
    {
        var s = State(p);
        var f = s.Landed;
        if (f?.Land == null) { p.PrintToChat(Tag + "Nothing to save: throw a grenade first, then \u0004/s\u0001 once it has landed."); return; }
        if (Short(name) is { Length: > 0 } n) f.Name = n;
        else if (s.Name != null) f.Name = s.Name;
        s.Landed = null;
        var wasArmed = s.Arm != Arm.Off;
        s.Arm = Arm.Off; s.Name = null;
        var label = Named(f);
        var steamId = p.SteamID;
        Send(f, f.Land, f.Seconds, status => Server.NextFrame(() =>
        {
            var pl = Utilities.GetPlayerFromSteamId(steamId);
            if (pl is not { IsValid: true }) return;
            pl.PrintToChat(Tag + (status is >= 200 and < 300
                ? $"Saved {label} to CS2 Manager ({f.How}). " + (f.Name == null ? "Name it: \u0004/name A site smoke" : "Rename: \u0004/name <new name>")
                : "Could not reach CS2 Manager: the throw was not saved."));
            if (f.Changed.Length > 0) pl.PrintToChat(Tag + $"It was thrown with {f.Changed}, so it may not land there in a match. \u0004/rec\u0001 first records with CS2's own settings.");
        }));
        if (wasArmed) PostPlayers();
    }

    private readonly HashSet<ulong> _greeted = new();

    /// <summary>
    /// Teleport with angles puts the pitch into the body's rotation too (checked on a real server with a bot: abs rotation
    /// -45 after a teleport looking 45 up, still there a second later), which tilts the player model. The view keeps
    /// its own angles (v_angle), so the body goes back upright: pitch and roll 0, same yaw.
    /// </summary>
    private static void Upright(CCSPlayerPawn pawn)
    {
        var node = pawn.CBodyComponent?.SceneNode;
        if (node == null) return;
        foreach (var q in new[] { node.Rotation, node.AbsRotation })
            if (q != null) { q.X = 0; q.Z = 0; }
        Utilities.SetStateChanged(pawn, "CBaseEntity", "m_CBodyComponent");
    }

    /// <summary>Teleport looking at (pitch, yaw), body upright (see Upright).</summary>
    private void TeleportLooking(CCSPlayerPawn pawn, Vector pos, float pitch, float yaw, Vector? vel = null)
    {
        pawn.Teleport(pos, new QAngle(pitch, yaw, 0), vel ?? new Vector(0, 0, 0));
        Upright(pawn);
        Server.NextFrame(() => { if (pawn.IsValid) Upright(pawn); });
    }

    private void BackToLast(CCSPlayerController p)
    {
        var s = State(p);
        var pawn = p.PlayerPawn.Value;
        if (s.LastPos == null || s.LastAng == null || pawn == null || !pawn.IsValid) { p.PrintToChat(Tag + "No throw yet."); return; }
        TeleportLooking(pawn, new Vector(s.LastPos[0], s.LastPos[1], s.LastPos[2]), s.LastAng[0], s.LastAng[1]);
        if (s.LastType != null) GiveGrenade(p, s.LastType);
        p.PrintToChat(Tag + "Back at your last throw spot.");
    }

    private void OnRcon(CCSPlayerController? p, CommandInfo info)
    {
        var cmd = info.ArgString.Trim();
        if (p != null && !AdminManager.PlayerHasPermissions(p, RootFlag)) { p.PrintToChat(Tag + "Only full admins can run server commands."); return; }
        if (cmd.Length == 0 || cmd.Length > 300) { info.ReplyToCommand("[MGR] usage: /rcon <console command>"); return; }
        Console.WriteLine($"[CaptureThrows] {(p == null ? "console" : $"{p.PlayerName} ({p.SteamID})")} ran: {cmd}");
        Server.ExecuteCommand(cmd);
        info.ReplyToCommand($"[MGR] ran: {cmd}");
    }

    // ------------------------------------------------------------------ admins

    private static string AdminsFile => Path.Combine(Server.GameDirectory, "csgo", "addons", "counterstrikesharp", "configs", "admins.json");

    /// <summary>SteamIDs of the entries CS2 Manager writes into admins.json (their keys start with "cs2m:").</summary>
    private static HashSet<ulong> ReadManagedAdmins()
    {
        var ids = new HashSet<ulong>();
        try
        {
            using var doc = JsonDocument.Parse(File.ReadAllText(AdminsFile));
            foreach (var e in doc.RootElement.EnumerateObject())
                if (e.Name.StartsWith("cs2m:") && e.Value.TryGetProperty("identity", out var id) && ulong.TryParse(id.GetString(), out var v)) ids.Add(v);
        }
        catch { /* no file yet */ }
        return ids;
    }

    private void OnReloadAdmins(CCSPlayerController? p, CommandInfo info)
    {
        if (p != null) return;   // the manager sends this on the server console; players cannot
        // Drop the admins the manager wrote last time (some may have been removed), then load the file again.
        foreach (var id in _managedAdmins) AdminManager.RemovePlayerAdminData(new SteamID(id));
        AdminManager.LoadAdminData(AdminsFile);
        AdminManager.MergeGroupPermsIntoAdmins();
        _managedAdmins = ReadManagedAdmins();
        Console.WriteLine($"[CaptureThrows] admins reloaded: {_managedAdmins.Count} from CS2 Manager");
        PostPlayers();
    }

    // ------------------------------------------------------------------ players

    private void PostPlayers() => PostPlayers(null);

    private void PostPlayers(int? leaving)
    {
        var list = Utilities.GetPlayers()
            .Where(p => p.IsValid && !p.IsBot && !p.IsHLTV && p.UserId != leaving && p.SteamID != 0)
            .Select(p => new Dictionary<string, object?>
            {
                ["name"] = p.PlayerName,
                ["steamid"] = p.SteamID.ToString(CultureInfo.InvariantCulture),
                ["userid"] = p.UserId,
                ["canRecord"] = Allowed(p),
                ["recording"] = _players.TryGetValue(p.SteamID, out var s) ? s.Arm.ToString().ToLowerInvariant() : "off",
            })
            .ToList();
        Post("/api/server/players", JsonSerializer.Serialize(new Dictionary<string, object?> { ["map"] = Server.MapName, ["players"] = list, ["turnedAway"] = _turnedAway }));
    }

    // ------------------------------------------------------------------ tracking

    private static CBaseCSGrenade? HeldGrenade(CCSPlayerPawn pawn)
    {
        var w = pawn.WeaponServices?.ActiveWeapon.Value;
        if (w == null || !w.IsValid) return null;
        var name = w.DesignerName;
        if (name is not ("weapon_smokegrenade" or "weapon_flashbang" or "weapon_hegrenade" or "weapon_molotov" or "weapon_incgrenade" or "weapon_decoy")) return null;
        return new CBaseCSGrenade(w.Handle);
    }

    // The projectile is created before its fields are filled in, so read it on the next frame (same as MatchZy).
    private void OnSpawned(CEntityInstance entity)
    {
        if (!Config.Enabled || entity.Entity == null) return;
        var designer = entity.Entity.DesignerName;
        if (!Types.TryGetValue(designer, out var type)) return;
        var index = entity.Index;
        Server.NextFrame(() =>
        {
            try { Track(index, designer, type); }
            catch (Exception e) { Console.WriteLine($"[CaptureThrows] could not track {designer}: {e.Message}"); }
        });
    }

    private void Track(uint index, string designer, string type)
    {
        var p = Utilities.GetEntityFromIndex<CBaseCSGrenadeProjectile>((int)index);
        if (p == null || !p.IsValid || p.DesignerName != designer) return;
        if (!p.Thrower.IsValid || p.Thrower.Value?.Controller.Value == null) return;

        var player = new CCSPlayerController(p.Thrower.Value.Controller.Value.Handle);
        if (!player.IsValid || !player.PlayerPawn.IsValid || player.PlayerPawn.Value == null) return;
        if (player.IsBot && !Config.IncludeBots) return;
        var st = State(player);
        // Only a grenade that left the hand counts. /rethrow (sv_rethrow_last_grenade) makes one with the same thrower
        // but nothing in hand: read as a throw it took the player's position, aim and movement at that moment and
        // replaced the real throw that /s keeps (and counted as a trainer hit). Each hold makes one projectile.
        var h = st.LastHold != null && Server.CurrentTime - st.LastHold.At < 0.5f ? st.LastHold : null;
        if (h == null) return;
        st.LastHold = null;
        var record = Allowed(player);   // kept for /save (sent only then)...
        var train = TrainingLineup(player, type);   // ...or counted for the trainer
        if (!record && train == null) return;

        var pawn = player.PlayerPawn.Value;
        var origin = pawn.CBodyComponent?.SceneNode?.AbsOrigin;
        if (origin == null) return;

        var ducked = false;
        try { ducked = new CCSPlayer_MovementServices(pawn.MovementServices!.Handle).Ducked; } catch { /* keep false */ }
        var eyeZ = pawn.ViewOffset.Z;
        if (eyeZ < 30f || eyeZ > 80f) eyeZ = ducked ? EyeCrouched : EyeStanding;

        var ang = pawn.EyeAngles;
        var vel = pawn.AbsVelocity;
        // InitialPosition/InitialVelocity hold the release values; fall back to the current ones if they are empty.
        var rel = p.InitialPosition;
        var launch = p.InitialVelocity;
        var pos = (rel.X == 0 && rel.Y == 0 && rel.Z == 0) ? p.AbsOrigin! : rel;
        var v0 = (launch.X == 0 && launch.Y == 0 && launch.Z == 0) ? p.AbsVelocity : launch;

        // Technique: from the last tick the grenade was held.
        var onGround = h.OnGround;
        var hv = h.Vel;
        // W can also be tapped after the click is let go, just before the grenade leaves the hand: the faster one counts.
        if (vel.X * vel.X + vel.Y * vel.Y > hv[0] * hv[0] + hv[1] * hv[1]) hv = new[] { vel.X, vel.Y, vel.Z };
        var tech = Technique(h.Strength, h.JumpThrow, onGround, ducked || h.Ducked, hv, st.Run?.Tap(hv, ang.Y));
        // Tap W and running throws: the lineup is where the run-up started, not where the grenade left the hand.
        var from = new[] { origin.X, origin.Y, origin.Z };
        var run = st.Run is { TooFar: false } ru ? ru : null;
        var stand = run?.Start ?? from;
        var runPath = run != null && MathF.Sqrt((from[0] - stand[0]) * (from[0] - stand[0]) + (from[1] - stand[1]) * (from[1] - stand[1])) >= 4f
            ? run.Path.Append(new[] { from[0], from[1], from[2], Server.CurrentTime - run.StartAt }).ToList() : null;

        var f = new Flight
        {
            Index = index, Type = type, UserId = player.UserId, Player = player.PlayerName, SteamId = player.SteamID,
            Name = st.Name, Technique = tech.Data, How = tech.Label, Record = record, TrainLineup = train,
            Pos = stand, From = from, Run = runPath,
            Eye = new[] { stand[0], stand[1], stand[2] + eyeZ },
            Ang = new[] { ang.X, ang.Y, ang.Z },
            Vel = new[] { vel.X, vel.Y, vel.Z },
            Release = new[] { pos.X, pos.Y, pos.Z },
            Launch = new[] { v0.X, v0.Y, v0.Z },
            Ducked = ducked, Changed = record ? ChangedForThrows() : "", Start = Server.CurrentTime, LastSampleTick = Server.TickCount,
        };
        f.Path.Add(new[] { pos.X, pos.Y, pos.Z, 0f });
        _flights[index] = f;
        if (train != null && (tech.Data["key"] != null || runPath != null || st.Run is { TooFar: true })) BackAfterThrow(player, st, train);
        if (!record) return;
        st.LastPos = f.Pos; st.LastAng = f.Ang; st.LastType = type;
    }

    /// <summary>Click from ThrowStrength (1 left, 0 right, 0.5 both), jump, movement and crouch, plus a readable label.</summary>
    private static (Dictionary<string, object?> Data, string Label) Technique(float? strength, bool jumpThrow, bool onGround, bool ducked, float[] vel, string? tap)
    {
        var s = strength ?? 1f;
        var click = s >= 0.75f ? "left" : s <= 0.25f ? "right" : "both";
        var speed = MathF.Sqrt(vel[0] * vel[0] + vel[1] * vel[1]);
        var move = tap != null ? "tap" : speed < StillSpeed ? "stand" : speed <= WalkMax ? "walk" : "run";
        var jump = jumpThrow || !onGround;
        var clickLabel = click switch { "left" => "left click", "right" => "right click", _ => "left+right click" };
        var baseLabel = (jump, move) switch
        {
            (true, "tap") => $"Tap {tap} + jump throw",
            (false, "tap") => $"Tap {tap} throw",
            (true, "run") => "Run + jump throw",
            (true, "walk") => "Walk + jump throw",
            (true, _) => "Jump throw",
            (false, "run") => "Run throw",
            (false, "walk") => "Walk throw",
            _ => ducked ? "Crouch throw" : "",
        };
        if (jump && ducked) baseLabel += " (crouched)";
        var label = baseLabel.Length == 0 ? char.ToUpperInvariant(clickLabel[0]) + clickLabel[1..] : $"{baseLabel}, {clickLabel}";
        var data = new Dictionary<string, object?>
        {
            ["click"] = click, ["strength"] = strength.HasValue ? Math.Round(s, 2) : null, ["jump"] = jump, ["jumpThrow"] = jumpThrow,
            ["move"] = move, ["key"] = tap, ["speed"] = Math.Round(speed, 1), ["crouch"] = ducked,
        };
        return (data, label);
    }

    private void OnTick()
    {
        HudTick();
        LeftoversTick();
        MovementTick();
        RulesTick();
        PracticeTick();
        TrainerHud();
        BackTick();
        BoostTick();
        JumpTick();
        SpawnsTick();
        BangTick();
        BombViewTick();
        VersusHud();
        DefuseTick();
        WallsTick();
        // Sample the grenade in hand: the weapon may be gone once the projectile exists, and any throw may be saved.
        foreach (var (steamId, st) in _players)
        {
            var player = Utilities.GetPlayerFromSteamId(steamId);
            var pawn = player?.PlayerPawn.Value;
            if (pawn == null || !pawn.IsValid) continue;
            var g = HeldGrenade(pawn);
            var v = pawn.AbsVelocity;
            // The run-up goes on until the projectile is there, when the grenade may already be out of the hand.
            if ((g != null || (st.LastHold != null && Server.CurrentTime - st.LastHold.At < 0.5f)) && pawn.AbsOrigin is { } at)
            {
                var b = player!.Buttons;
                st.Run = RunUp.Next(st.Run, new[] { at.X, at.Y, at.Z }, new[] { v.X, v.Y, v.Z }, ((PlayerFlags)pawn.Flags).HasFlag(PlayerFlags.FL_ONGROUND),
                    pawn.MoveType == MoveType_t.MOVETYPE_NOCLIP,
                    new[] { b.HasFlag(PlayerButtons.Forward), b.HasFlag(PlayerButtons.Moveleft), b.HasFlag(PlayerButtons.Back), b.HasFlag(PlayerButtons.Moveright) }, Server.CurrentTime);
            }
            else st.Run = null;
            if (g == null || !g.PinPulled) continue;
            var ducked = false;
            try { ducked = new CCSPlayer_MovementServices(pawn.MovementServices!.Handle).Ducked; } catch { /* keep false */ }
            st.LastHold = new Hold
            {
                Strength = g.ThrowStrength, JumpThrow = g.JumpThrow, Ducked = ducked,
                OnGround = ((PlayerFlags)pawn.Flags).HasFlag(PlayerFlags.FL_ONGROUND),
                Vel = new[] { v.X, v.Y, v.Z }, At = Server.CurrentTime,
            };
        }

        if (_flights.Count == 0) return;
        var tick = Server.TickCount;
        List<uint>? expired = null;
        foreach (var (index, f) in _flights)
        {
            var t = Server.CurrentTime - f.Start;
            if (t > Config.MaxFlightSeconds) { (expired ??= new()).Add(index); continue; }
            if (tick - f.LastSampleTick < Math.Max(1, Config.PathEveryTicks)) continue;
            var p = Utilities.GetEntityFromIndex<CBaseCSGrenadeProjectile>((int)index);
            if (p == null || !p.IsValid || p.AbsOrigin == null) continue;   // may be removed just before the detonate event
            var o = p.AbsOrigin;
            f.Path.Add(new[] { o.X, o.Y, o.Z, t });
            if (p.Bounces > f.LastBounces) { f.Bounces.Add(f.Path.Count - 1); f.LastBounces = p.Bounces; }
            f.LastSampleTick = tick;
        }
        if (expired != null)
            foreach (var i in expired)
            {
                var f = _flights[i];
                _flights.Remove(i);
                if (f.TrainLineup != null) Judge(Utilities.GetPlayerFromSteamId(f.SteamId), f.TrainLineup, null);
            }
    }

    private HookResult Detonated(string type, CCSPlayerController? thrower, float x, float y, float z)
    {
        if (!Config.Enabled) return HookResult.Continue;
        var uid = thrower?.UserId;
        Flight? best = null;
        var bestDist = float.MaxValue;
        foreach (var f in _flights.Values)
        {
            if (f.Type != type || f.UserId != uid) continue;
            var l = f.Path[^1];
            var d = (l[0] - x) * (l[0] - x) + (l[1] - y) * (l[1] - y) + (l[2] - z) * (l[2] - z);
            if (d < bestDist) { bestDist = d; best = f; }
        }
        // A grenade that is not tracked (a /rethrow) can burst while a tracked one of the same player flies: only the
        // tracked grenade's own burst is near its last point (sampled every 2 ticks, under 40 units apart).
        if (best == null || bestDist > 200f * 200f) return HookResult.Continue;
        _flights.Remove(best.Index);
        var flight = Server.CurrentTime - best.Start;
        best.Path.Add(new[] { x, y, z, flight });
        if (best.Record && thrower is { IsValid: true } && _players.TryGetValue(thrower.SteamID, out var st))
        {
            best.Land = new[] { x, y, z };
            best.Seconds = flight;
            st.Landed = best; st.Made = null;   // /s keeps the newest
            // Asked to record (/rec): say so after every throw. Otherwise a tip once per map, then quiet.
            if (st.Route is { Rec: true, Armed: false } rec)
            {
                rec.Throws.Add(best);
                thrower.PrintToChat(Tag + $"{Labels[type]} landed ({best.How}). \u0004/s\u0001 keeps the recording; a new throw from the same spot replaces it.");
            }
            else if (st.Arm != Arm.Off)
                thrower.PrintToChat(Tag + $"{Labels[type]} landed ({best.How}). \u0004/s\u0001 keeps it, or throw again.");
            else if (st.Train == null && !_saveTipShown.Contains(thrower.SteamID)) SaveTip(thrower, best);
        }
        if (best.TrainLineup != null) Judge(thrower, best.TrainLineup, new[] { x, y, z });
        return HookResult.Continue;
    }

    private static double R(float v) => Math.Round(v, 2);
    private static double[] R3(float[] a) => new[] { R(a[0]), R(a[1]), R(a[2]) };

    private readonly HashSet<ulong> _saveTipShown = new();

    /// <summary>Once per map: a throw can be kept. Not for one thrown from the spot of a lineup the playbook already has.</summary>
    private void SaveTip(CCSPlayerController p, Flight f) => Fetch(() =>
    {
        if (!p.IsValid || LineupsHere().Any(l => l.Type == f.Type && RunUp.Dist(l.Pos, f.Pos) < 64f)) return;
        if (_saveTipShown.Add(p.SteamID))
            p.PrintToChat(Tag + "Want that one in the playbook? \u0004/s [name]\u0001 keeps your last throw. \u0004/menu\u0001 lists all commands.");
    });

    private void Send(Flight f, float[] land, float flightSeconds, Action<int>? done = null)
    {
        var game = new Dictionary<string, object?>
        {
            ["pos"] = R3(f.Pos), ["eye"] = R3(f.Eye), ["ang"] = R3(f.Ang), ["vel"] = R3(f.Vel),
            ["release"] = R3(f.Release), ["launch"] = R3(f.Launch), ["land"] = R3(land),
            ["path"] = f.Path.Select(p => new[] { R(p[0]), R(p[1]), R(p[2]), Math.Round(p[3], 3) }).ToArray(),
            ["thrown"] = R3(f.From), ["run"] = f.Run?.Select(p => new[] { R(p[0]), R(p[1]), R(p[2]), Math.Round(p[3], 3) }).ToArray(),
            ["bounces"] = f.Bounces, ["ducked"] = f.Ducked, ["player"] = f.Player, ["steamid"] = f.SteamId.ToString(CultureInfo.InvariantCulture),
            ["build"] = _build, ["technique"] = f.Technique,
        };
        var body = new Dictionary<string, object?>
        {
            ["type"] = f.Type, ["map"] = Server.MapName,
            ["name"] = f.Name ?? $"{Labels[f.Type]} {DateTime.Now:HH:mm:ss}",
            ["how"] = f.How,
            ["game"] = game,
            ["t"] = new Dictionary<string, object?> { ["throw"] = 0, ["land"] = Math.Round(flightSeconds, 2) },
        };
        Post("/api/throw", JsonSerializer.Serialize(body), done);
    }

    /// <summary>/name: renames this player's newest capture still waiting in the manager's Captures.</summary>
    private void NameLast(CCSPlayerController p, string name)
    {
        if (name.Length == 0) { p.PrintToChat(Tag + "Type the name after it: \u0004/name A site smoke"); return; }
        var body = JsonSerializer.Serialize(new Dictionary<string, string> { ["steamid"] = p.SteamID.ToString(CultureInfo.InvariantCulture), ["name"] = name });
        var steamId = p.SteamID;
        Post("/api/inbox/name", body, status => Server.NextFrame(() =>
        {
            var pl = Utilities.GetPlayerFromSteamId(steamId);
            if (pl is not { IsValid: true }) return;
            pl.PrintToChat(Tag + (status is >= 200 and < 300 ? $"Named it \u0004{name}\u0001." : status == 404
                ? "No lineup of yours is waiting in Captures (already imported or discarded)."
                : "Could not reach CS2 Manager to rename it."));
        }));
    }

    private void Post(string path, string json, Action<int>? done = null) => Post(path, json, done == null ? null : (status, _) => done(status), done != null);

    /// <summary>The same, with the manager's answer (status and body; 0 and "" when it could not be reached).</summary>
    private void Post(string path, string json, Action<int, string>? done, bool quiet = true)
    {
        var url = Config.ManagerUrl.TrimEnd('/') + path;
        var token = Config.Token;
        _ = Task.Run(async () =>
        {
            try
            {
                using var req = new HttpRequestMessage(HttpMethod.Post, url) { Content = new StringContent(json, Encoding.UTF8, "application/json") };
                if (!string.IsNullOrEmpty(token)) req.Headers.Authorization = new AuthenticationHeaderValue("Bearer", token);
                using var res = await Http.SendAsync(req);
                if (!res.IsSuccessStatusCode && !quiet) Console.WriteLine($"[CaptureThrows] {path}: manager answered {(int)res.StatusCode}");
                var body = done == null ? "" : await res.Content.ReadAsStringAsync();
                done?.Invoke((int)res.StatusCode, body);
            }
            catch (Exception e) { Console.WriteLine($"[CaptureThrows] could not reach {url}: {e.Message}"); done?.Invoke(0, ""); }
        });
    }

    /// <summary>Game build from steam.inf, stored with each throw so the UI can flag lineups from an older map version.</summary>
    private static string ReadBuild()
    {
        try
        {
            var file = Path.Combine(Server.GameDirectory, "csgo", "steam.inf");
            if (!File.Exists(file)) file = Path.Combine(Server.GameDirectory, "steam.inf");
            foreach (var line in File.ReadLines(file))
                if (line.StartsWith("PatchVersion=", StringComparison.OrdinalIgnoreCase)) return line[13..].Trim();
        }
        catch { /* optional */ }
        return "";
    }
}
