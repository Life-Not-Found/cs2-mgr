using System.Drawing;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>
/// What the jump and boost trainers draw in the world, for the trainee only: the recorded path to follow (easy) and a
/// green circle where it ends (easy and medium). Hard draws nothing; /hint makes it one step easier for this jump.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private const float CircleRadius = 24f;
  private const int CircleSides = 20, TrailLines = 80;
  private static readonly Color TrailColor = Color.FromArgb(255, 255, 200, 60), CircleColor = Color.FromArgb(255, 60, 255, 110);

  private sealed record Drawn(SkillJump Jump, string Mode, List<CHandle<CBeam>> Beams, List<int> Indexes);
  private readonly Dictionary<ulong, Drawn> _drawn = new();   // by the trainee's SteamID

  private const ulong TestTrail = 1;
  private float _testUntil;

  private void LoadTrail()
  {
    // Server console only, for testing: draws every jump and boost of the map in turn, nobody is sent it; it goes after 5 s.
    AddCommand("css_cs2m_trail", "", (p, i) =>
    {
      if (p != null) return;
      Fetch(() =>
      {
        foreach (var j in JumpsHere(false).Concat(JumpsHere(true)))
        {
          var since = System.Diagnostics.Stopwatch.StartNew();
          var d = Draw(j, "easy");
          Console.WriteLine($"[CaptureThrows] trail {j.Name}: {j.Path.Count} points, {d.Beams.Count} lines, {d.Beams.Count(b => b.Value is { IsValid: true })} there, {since.Elapsed.TotalMilliseconds:0.0} ms");
          if (_drawn.Remove(TestTrail, out var old)) foreach (var b in old.Beams) b.Value?.Remove();
          _drawn[TestTrail] = d; _testUntil = Server.CurrentTime + 5;
        }
        AddTimer(6f, () => Console.WriteLine($"[CaptureThrows] trail gone: {!_drawn.ContainsKey(TestTrail)}, beams left {Utilities.FindAllEntitiesByDesignerName<CBeam>("beam").Count()}"));
      });
    });
    RegisterListener<Listeners.OnMapStart>(_ => _drawn.Clear());   // the lines went with the map
    RegisterListener<Listeners.CheckTransmit>(infos =>
    {
      if (_drawn.Count == 0) return;
      foreach (var (info, player) in infos)
      {
        var id = player is { IsValid: true } ? player.SteamID : 0;
        foreach (var (owner, d) in _drawn)
          if (owner != id) foreach (var i in d.Indexes) info.TransmitEntities.Remove(i);
      }
    });
  }

  /// <summary>The difficulty for this jump: the player's own or the gamemode's, a step easier for every hint.</summary>
  private string JumpMode(CCSPlayerController p, JumpTraining t) => Modes[Math.Max(0, Array.IndexOf(Modes, OwnMode(p, t.Boosts ? Kind.Boosts : Kind.Jumps)) - t.Hints)];

  /// <summary>Every tick: draws what a trainee should see and takes away what nobody trains any more.</summary>
  private void TrailTick()
  {
    foreach (var (id, d) in _drawn.ToList())
    {
      // A round restart removes them: forget them at once, their numbers may go to something else.
      var gone = d.Beams.Any(b => b.Value is not { IsValid: true });
      if (!gone && id == TestTrail && Server.CurrentTime < _testUntil) continue;
      if (!gone && Utilities.GetPlayerFromSteamId(id) is { IsValid: true } p && _players.TryGetValue(id, out var s) && s.Jump is { } t
        && ReferenceEquals(JumpsHere(t.Boosts).ElementAtOrDefault(t.Index), d.Jump) && JumpMode(p, t) == d.Mode) continue;
      foreach (var b in d.Beams) if (b.Value is { IsValid: true } beam) beam.Remove();
      _drawn.Remove(id);
    }
    foreach (var (id, s) in _players)
    {
      if (s.Jump is not { } t || _drawn.ContainsKey(id) || Utilities.GetPlayerFromSteamId(id) is not { IsValid: true } p) continue;
      var mode = JumpMode(p, t);
      if (mode == "hard" || JumpsHere(t.Boosts).ElementAtOrDefault(t.Index) is not { } saved) continue;
      _drawn[id] = Draw(saved, mode);
    }
  }

  private static Drawn Draw(SkillJump saved, string mode)
  {
    var d = new Drawn(saved, mode, new(), new());
    var j = WithStart(saved);
    if (mode == "easy")
    {
      var path = Trail.Simplify(j.Path, TrailLines);
      for (var i = 1; i < path.Count; i++) Line(d, path[i - 1], path[i], TrailColor, 1.5f);
    }
    var ring = Trail.Ring(j.Land, CircleRadius, CircleSides);
    for (var i = 0; i < ring.Count; i++) Line(d, ring[i], ring[(i + 1) % ring.Count], CircleColor, 2f);
    return d;
  }

  /// <summary>A line just above the floor.</summary>
  private static void Line(Drawn d, float[] a, float[] b, Color color, float width, float? endWidth = null)
  {
    if (Utilities.CreateEntityByName<CBeam>("beam") is not { IsValid: true } beam) return;
    beam.Render = color;
    beam.Width = width;
    beam.EndWidth = endWidth ?? width;
    beam.Teleport(new Vector(a[0], a[1], a[2] + 2), new QAngle(0, 0, 0), new Vector(0, 0, 0));
    (beam.EndPos.X, beam.EndPos.Y, beam.EndPos.Z) = (b[0], b[1], b[2] + 2);
    beam.DispatchSpawn();
    d.Beams.Add(new CHandle<CBeam>(beam.EntityHandle.Raw));
    d.Indexes.Add((int)beam.Index);
  }
}
