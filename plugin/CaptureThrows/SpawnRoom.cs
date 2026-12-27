using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>
/// Spawn points for teams larger than the map has room for. A Wingman map has 4 a side, and CS2 may take no more than 4 on any
/// map: it puts a fifth player on the other team, and a fifth bot joins and is kicked again without end. In Versus each side gets as many as its teams have players:
/// the new ones stand beside the map's own, on the same floor, facing the same way.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private int _roomFor;   // the team size this map has been looked at for

  private void RoomForTeams(int size)
  {
    if (!Rules()) return;
    var made = 0;
    foreach (var (name, ct) in new[] { ("info_player_counterterrorist", true), ("info_player_terrorist", false) })
    {
      var own = Utilities.FindAllEntitiesByDesignerName<SpawnPoint>(name).Where(e => e.IsValid && e.Enabled && e.AbsOrigin != null).ToList();
      if (own.Count == 0) continue;
      var first = own.Min(e => e.Priority);
      var at = own.Select(e => Xyz(e.AbsOrigin!)).ToList();
      var from = own.Where(e => e.Priority == first).Select(e => (Pos: Xyz(e.AbsOrigin!), Yaw: e.AbsRotation?.Y ?? 0)).ToList();
      for (var n = own.Count; n < size && Beside(from, at) is { } s; n++, made++)
      {
        if (Utilities.CreateEntityByName<SpawnPoint>(name) is not { } e) break;
        e.Priority = first;
        e.Enabled = true;
        e.Teleport(new Vector(s.Pos[0], s.Pos[1], s.Pos[2]), new QAngle(0, s.Yaw, 0));
        e.DispatchSpawn();
        at.Add(s.Pos);
      }
      // A team is full at the smaller of these two (read in the server's code); CS2 sets both as the map loads.
      if (ct) (_rules!.SpawnPointCount_CT, _rules.MaxNumCTs) = (Math.Max(_rules.SpawnPointCount_CT, at.Count), Math.Max(_rules.MaxNumCTs, Math.Min(size, at.Count)));
      else (_rules!.SpawnPointCount_Terrorist, _rules.MaxNumTerrorists) = (Math.Max(_rules.SpawnPointCount_Terrorist, at.Count), Math.Max(_rules.MaxNumTerrorists, Math.Min(size, at.Count)));
      if (at.Count < size) Console.WriteLine($"[CaptureThrows] versus: room for {at.Count} of {size} on {(ct ? "CT" : "T")}");
    }
    if (made == 0) return;
    _spawns = null;
    Console.WriteLine($"[CaptureThrows] versus: {made} more spawn points, for {size} a side");
  }

  /// <summary>A free spot 48 to 144 units from one of the spawns: nothing in between, the same floor, 40 units from every other spawn.</summary>
  private static (float[] Pos, float Yaw)? Beside(List<(float[] Pos, float Yaw)> from, List<float[]> taken)
  {
    foreach (var away in new[] { 48f, 72f, 96f, 144f })
      foreach (var turn in new[] { 90f, -90f, 180f, 135f, -135f, 0f })
        foreach (var (pos, yaw) in from)
        {
          var a = (yaw + turn) * MathF.PI / 180;
          float x = pos[0] + MathF.Cos(a) * away, y = pos[1] + MathF.Sin(a) * away, z = pos[2] + 8;
          if (taken.Any(t => MathF.Abs(t[2] - pos[2]) < 72 && MathF.Sqrt((t[0] - x) * (t[0] - x) + (t[1] - y) * (t[1] - y)) < 40)) continue;
          var way = Trace.TraceHullShape(new Vector(pos[0], pos[1], z), new Vector(x, y, z), new Vector(-16, -16, 0), new Vector(16, 16, 72), null!, WorldOnly());
          if (way.IsAllSolid || way.DidHit()) continue;
          if (GroundAt(x, y, z, 72) is { } floor) return ([x, y, floor[2] + 2], yaw);
        }
    return null;
  }
}
