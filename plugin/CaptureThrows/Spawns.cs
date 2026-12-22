using System.Drawing;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>
/// /spawns shows a blue circle on the floor at every spawn a round can start a team on (each team's spawns of the
/// lowest priority: CS2 fills those first, so a 5v5 starts there; de_dust2 has 5 for CT, 15 for T), with a short line the
/// way the spawn faces. /spawns all shows every spawn point (the others are used only when more players join). Press E
/// (use) standing in a circle or looking at one: you are put exactly on that spawn, facing its way, as a round puts you
/// there (at the spawn's own height, dropping to the floor), for lineups thrown right from spawn. Only players who turned
/// it on are sent the lines (one set for the map). /spawns again turns it off.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private const float SpawnRadius = 16f, SpawnReach = 2000f, SpawnAimSlack = 24f;
  private const int SpawnSides = 12;
  private static readonly Color SpawnColor = Color.FromArgb(255, 60, 140, 255);

  /// <summary>A spawn point: numbered per team, Match = a round can start someone there.</summary>
  private sealed record Spawn(int Number, string Team, float[] Pos, float Yaw, float[] Floor, int Priority, bool Match);

  private readonly Dictionary<ulong, bool> _spawnsOn = new();   // SteamID -> all spawns (true) or the match ones
  private readonly HashSet<ulong> _usePressed = new();
  private readonly Dictionary<ulong, float> _spawnUsed = new();
  private List<Spawn>? _spawns;
  private Drawn? _spawnBeams, _extraBeams;   // the match spawns' lines, and the others'

  private void LoadSpawns()
  {
    AddCommand("css_spawns", "Circles on the spawns (all: every spawn point): E in one, or looking at one, puts you exactly on it",
      (p, i) => Cmd(p, i, () => ToggleSpawns(p!, i.ArgCount > 1 && i.GetArg(1).Equals("all", StringComparison.OrdinalIgnoreCase))));
    // Server console only, for testing: lists the spawns and draws them all for 5 s (nobody is sent them).
    AddCommand("css_cs2m_spawns", "", (p, i) =>
    {
      if (p != null) return;
      _spawns = null;
      foreach (var s in Spawns())
        Console.WriteLine($"[CaptureThrows] spawn {s.Team} {s.Number} at {string.Join(" ", s.Pos.Select(v => v.ToString("0.0")))} yaw {s.Yaw:0} floor {s.Floor[2]:0.0} priority {s.Priority}{(s.Match ? " match" : "")}");
      DrawSpawns(true);
      Console.WriteLine($"[CaptureThrows] spawns: {Spawns().Count} ({Spawns().Count(s => s.Match)} match), lines {(_spawnBeams?.Beams.Count ?? 0) + (_extraBeams?.Beams.Count ?? 0)}");
      AddTimer(5f, () => { RemoveSpawnBeams(); RedrawSpawns(); Console.WriteLine($"[CaptureThrows] lines left {Utilities.FindAllEntitiesByDesignerName<CBeam>("beam").Count()}"); });
    });
    RegisterListener<Listeners.OnMapStart>(_ => { _spawns = null; _spawnBeams = _extraBeams = null; _spawnsOn.Clear(); });
    RegisterEventHandler<EventPlayerDisconnect>((e, _) =>
    {
      if (e.Userid is { IsValid: true } p && _spawnsOn.Remove(p.SteamID)) RedrawSpawns();
      return HookResult.Continue;
    });
    RegisterListener<Listeners.CheckTransmit>(infos =>
    {
      if (_spawnBeams == null && _extraBeams == null) return;
      foreach (var (info, player) in infos)
      {
        var all = false;
        var on = player is { IsValid: true } && _spawnsOn.TryGetValue(player.SteamID, out all);
        if (!on && _spawnBeams is { } m) foreach (var i in m.Indexes) info.TransmitEntities.Remove(i);
        if (!all && _extraBeams is { } x) foreach (var i in x.Indexes) info.TransmitEntities.Remove(i);
      }
    });
  }

  private void ToggleSpawns(CCSPlayerController p, bool all)
  {
    if (_spawnsOn.TryGetValue(p.SteamID, out var had) && had == all)
    {
      _spawnsOn.Remove(p.SteamID);
      RedrawSpawns();
      p.PrintToChat(Tag + "Spawn circles off.");
      return;
    }
    var shown = Spawns().Where(s => all || s.Match).ToList();
    if (shown.Count == 0) { p.PrintToChat(Tag + "This map has no spawn points to show."); return; }
    _spawnsOn[p.SteamID] = all;
    RedrawSpawns();
    var count = string.Join(", ", shown.GroupBy(s => s.Team).Select(g => $"{g.Count()} {g.Key}"));
    p.PrintToChat(Tag + $"{(all ? "Every spawn point" : "Round spawns")} shown ({count}): press \u0004E\u0001 in a circle, or looking at one, to stand exactly on it. "
      + (all ? "\u0004/spawns\u0001: only where a round starts you." : "\u0004/spawns all\u0001: every spawn point.") + $" \u0004/spawns{(all ? " all" : "")}\u0001 again hides them.");
  }

  /// <summary>The map's spawn points that are switched on, CT first, numbered per team.</summary>
  private List<Spawn> Spawns()
  {
    if (_spawns != null) return _spawns;
    var list = new List<Spawn>();
    void Add(string designer, string team)
    {
      var found = Utilities.FindAllEntitiesByDesignerName<SpawnPoint>(designer).Where(e => e.IsValid && e.Enabled && e.AbsOrigin != null).ToList();
      if (found.Count == 0) return;
      var best = found.Min(e => e.Priority);
      var n = 0;
      foreach (var e in found.OrderBy(e => e.Priority != best))
      {
        var o = e.AbsOrigin!;
        list.Add(new Spawn(++n, team, Xyz(o), e.AbsRotation?.Y ?? 0, GroundAt(o.X, o.Y, o.Z + 8, 64) ?? Xyz(o), e.Priority, e.Priority == best));
      }
    }
    Add("info_player_counterterrorist", "CT");
    Add("info_player_terrorist", "T");
    return _spawns = list;
  }

  /// <summary>Draws what the players who turned it on want: the match spawns, and the others when someone asked for all.</summary>
  private void RedrawSpawns()
  {
    var want = _spawnsOn.Count > 0;
    var wantAll = _spawnsOn.ContainsValue(true);
    if (want != (_spawnBeams != null) || wantAll != (_extraBeams != null)) DrawSpawns(wantAll, want);
  }

  private void DrawSpawns(bool all, bool match = true)
  {
    RemoveSpawnBeams();
    if (match) _spawnBeams = Circles(Spawns().Where(s => s.Match));
    if (all) _extraBeams = Circles(Spawns().Where(s => !s.Match));
  }

  private static Drawn Circles(IEnumerable<Spawn> spawns)
  {
    var d = new Drawn(null!, "spawns", new(), new());
    foreach (var s in spawns)
    {
      var ring = Trail.Ring(s.Floor, SpawnRadius, SpawnSides);
      for (var i = 0; i < ring.Count; i++) Line(d, ring[i], ring[(i + 1) % ring.Count], SpawnColor, 1.5f);
      var yaw = s.Yaw * MathF.PI / 180f;
      Line(d, s.Floor, new[] { s.Floor[0] + MathF.Cos(yaw) * SpawnRadius * 2, s.Floor[1] + MathF.Sin(yaw) * SpawnRadius * 2, s.Floor[2] }, SpawnColor, 1.5f);
    }
    return d;
  }

  private void RemoveSpawnBeams()
  {
    foreach (var d in new[] { _spawnBeams, _extraBeams })
      if (d != null) foreach (var b in d.Beams) if (b.Value is { IsValid: true } beam) beam.Remove();
    _spawnBeams = _extraBeams = null;
  }

  /// <summary>Every tick: puts the lines back after a round restart took them, and answers E.</summary>
  private void SpawnsTick()
  {
    if (_spawnsOn.Count == 0) return;
    if (new[] { _spawnBeams, _extraBeams }.Any(d => d != null && d.Beams.Any(b => b.Value is not { IsValid: true })))
    {
      RemoveSpawnBeams();
      RedrawSpawns();
    }
    foreach (var (id, all) in _spawnsOn)
    {
      if (Utilities.GetPlayerFromSteamId(id) is not { IsValid: true } p) continue;
      // once per press, not while it is held
      if ((p.Buttons & PlayerButtons.Use) == 0) { _usePressed.Remove(id); continue; }
      if (!_usePressed.Add(id) || AlivePawn(p) is not { } pawn) continue;
      if (_spawnUsed.TryGetValue(id, out var at) && Server.CurrentTime - at < 0.3f) continue;
      if (SpawnFor(pawn, all) is not { } s) continue;
      _spawnUsed[id] = Server.CurrentTime;
      if (pawn.MoveType == MoveType_t.MOVETYPE_NOCLIP) SetMove(pawn, MoveType_t.MOVETYPE_WALK);
      TeleportLooking(pawn, new Vector(s.Pos[0], s.Pos[1], s.Pos[2]), 0, s.Yaw);
      p.PrintToChat(Tag + $"{s.Team} spawn {s.Number}" + (s.Match ? "." : " (used only when more players join)."));
    }
  }

  /// <summary>The shown spawn the player stands in, or else the one they look at (within reach).</summary>
  private Spawn? SpawnFor(CCSPlayerPawn pawn, bool all)
  {
    var shown = Spawns().Where(s => all || s.Match).ToList();
    var o = Xyz(pawn.AbsOrigin!);
    var standing = shown.Where(s => JumpTrack.Flat(o, s.Floor) <= SpawnRadius + 8 && MathF.Abs(o[2] - s.Floor[2]) <= 40)
      .OrderBy(s => JumpTrack.Flat(o, s.Floor)).FirstOrDefault();
    if (standing != null) return standing;
    var eye = new Vector(o[0], o[1], o[2] + pawn.ViewOffset.Z);
    var ray = Trace.TraceShape(eye, pawn.EyeAngles, pawn, WorldOnly());
    if (!ray.DidHit()) return null;
    var hit = Xyz(ray.EndPos);
    if (JumpTrack.Flat(o, hit) > SpawnReach) return null;
    return shown.Where(s => JumpTrack.Flat(hit, s.Floor) <= SpawnAimSlack && MathF.Abs(hit[2] - s.Floor[2]) <= 48)
      .OrderBy(s => JumpTrack.Flat(hit, s.Floor)).FirstOrDefault();
  }
}
