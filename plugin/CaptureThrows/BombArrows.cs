using System.Drawing;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Memory;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>
/// The bomb damage on the floor as arrows: one every ArrowSpacing units wherever the blast hurts, coloured by the damage
/// (BombView.cs Band), pointing the way the pressure wave goes there (the baked data's yaw byte; it bends round corners;
/// facing away from it takes less). One arrow per ArrowSpacing square per floor (floors within ArrowSameFloor are one),
/// on the square's first cell, so they make a regular grid. They stand still: arrows that flowed along (parented to movers
/// teleported every tick) were tried and dropped (gaps where flows part, colours that would not change on the client,
/// 2-3 ms a tick). Styles (css_cs2m_bomb arrows, server console): "ping" = CS2's own ground arrow of map guides and pings
/// (particles/ui/annotation/ui_annotation_ground_direction: between control points 0 and 1, pointing at point 1 (seen in
/// game), its colour from point 16 (Tint, sent to the client in server control point 2), its alpha from point 11's x (DataCP:
/// without it the arrows are invisible)), "line" = the guides' line with an
/// arrowhead (ui_annotation_line_segment_arrow: from point 0 to point 1, colour from 16), "text" = a "→" lying on the floor
/// (point_worldtext). Both particles are stock (pak01), precached at each map load.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private const string PingArrow = "particles/ui/annotation/ui_annotation_ground_direction.vpcf";
  private const string LineArrow = "particles/ui/annotation/ui_annotation_line_segment_arrow.vpcf";
  private const float ArrowSpacing = 20f, ArrowHalf = 9f, ArrowLift = 3f, ArrowSameFloor = 40f;
  private const int ArrowsPerTick = 24;   // more made a long frame (20-65 ms at 96)

  private sealed record ArrowPlan(Vector Tail, Vector Tip, float Yaw, int Band);
  private sealed record ArrowEnt(CHandle<CBaseEntity> Ent, int Index, Vector At);

  private readonly List<ArrowEnt> _arrows = new();
  private readonly Queue<ArrowPlan> _arrowsToMake = new();
  private System.Threading.Tasks.Task<List<ArrowPlan>>? _arrowPlanning;
  private readonly Dictionary<int, HashSet<int>> _arrowsHidden = new();   // by player slot: too far to send
  private string _arrowStyle = "ping";
  private bool _arrowsWhite;   // white, or the colour of the damage
  private float _arrowsHiddenAt;

  private void LoadBombArrows()
  {
    RegisterListener<Listeners.OnServerPrecacheResources>(m => { m.AddResource(PingArrow); m.AddResource(LineArrow); });
    RegisterListener<Listeners.OnMapStart>(_ => { _arrows.Clear(); _arrowsToMake.Clear(); _arrowPlanning = null; _arrowsHidden.Clear(); });
    RegisterListener<Listeners.CheckTransmit>(infos =>
    {
      if (_arrowsHidden.Count == 0) return;
      foreach (var (info, player) in infos)
        if (player is { IsValid: true } && _arrowsHidden.TryGetValue(player.Slot, out var hide))
          foreach (var i in hide) info.TransmitEntities.Remove(i);
    });
  }

  /// <summary>Where the arrows go: in every ArrowSpacing square, per floor, the hurt cell nearest its first (south-west) cell.</summary>
  private static List<ArrowPlan> PlanArrows(DamageGrid g, int site, List<AreaCellData> cells, string style)
  {
    var plans = new List<ArrowPlan>();
    if (g.Dirs.Length <= site) return plans;
    var per = (int)(ArrowSpacing / AreaCell);
    var squares = new Dictionary<(int, int), List<(AreaCellData C, float D)>>();
    foreach (var c in cells)
    {
      if (float.IsNaN(c.Floor)) continue;
      var key = (FloorDiv(c.Gx, per), FloorDiv(c.Gy, per));
      float mx = key.Item1 * per - c.Gx, my = key.Item2 * per - c.Gy;
      var d = mx * mx + my * my;
      if (!squares.TryGetValue(key, out var floors)) squares[key] = floors = new();
      var k = floors.FindIndex(f => Math.Abs(f.C.Floor - c.Floor) < ArrowSameFloor);   // the same floor: grid points over each other, a slope
      if (k < 0) floors.Add((c, d));
      else if (d < floors[k].D) floors[k] = (c, d);
    }
    foreach (var (c, _) in squares.Values.SelectMany(f => f))
    {
      var yaw = g.Dirs[site][c.I * 2] / 255f * 360f;
      double r = yaw * Math.PI / 180;
      float dx = (float)Math.Cos(r) * ArrowHalf, dy = (float)Math.Sin(r) * ArrowHalf;
      float x = c.Gx * AreaCell + AreaCell / 2, y = c.Gy * AreaCell + AreaCell / 2, z = c.Floor + ArrowLift;
      // On a north slope the ends follow it (the floor was traced under the middle only).
      plans.Add(new ArrowPlan(new Vector(x - dx, y - dy, z - c.SlopeY * dy), new Vector(x + dx, y + dy, z + c.SlopeY * dy), yaw, c.Band));
    }
    Console.WriteLine($"[CaptureThrows] bomb arrows: {plans.Count} ({style}) on {g.Map} site {site}");
    return plans;
  }

  private static int FloorDiv(int a, int b) => (int)Math.Floor(a / (double)b);

  /// <summary>Every tick while the bomb is there: makes the planned arrows, twice a second who is sent which.</summary>
  private void BombArrowsTick()
  {
    if (_arrowPlanning is { IsCompleted: true } done)
    {
      _arrowPlanning = null;
      if (done.IsCompletedSuccessfully) foreach (var a in done.Result) _arrowsToMake.Enqueue(a);
      else Console.WriteLine($"[CaptureThrows] bomb arrows: planning failed: {done.Exception?.InnerException?.Message}");
    }
    for (var k = 0; k < ArrowsPerTick && _arrowsToMake.Count > 0; k++) MakeArrow(_arrowsToMake.Dequeue());
    if (_arrows.Count == 0) return;
    if (Server.CurrentTime - _arrowsHiddenAt < 0.5f) return;
    _arrowsHiddenAt = Server.CurrentTime;
    HideArrows();
  }

  private void MakeArrow(ArrowPlan a)
  {
    var color = _arrowsWhite ? Color.FromArgb(255, 255, 255, 255) : Color.FromArgb(255, BandColors[a.Band].R, BandColors[a.Band].G, BandColors[a.Band].B);
    CBaseEntity? e;
    if (_arrowStyle == "text")
    {
      if (Utilities.CreateEntityByName<CPointWorldText>("point_worldtext") is not { IsValid: true } t) return;
      t.MessageText = "\u2192";
      t.FontName = "Noto Sans";
      t.FontSize = 100;
      t.WorldUnitsPerPx = ArrowHalf * 2 / 100f;
      t.Color = color;
      t.Fullbright = true;
      t.Enabled = true;
      t.DrawBackground = false;
      t.JustifyHorizontal = PointWorldTextJustifyHorizontal_t.POINT_WORLD_TEXT_JUSTIFY_HORIZONTAL_CENTER;
      t.JustifyVertical = PointWorldTextJustifyVertical_t.POINT_WORLD_TEXT_JUSTIFY_VERTICAL_CENTER;
      t.ReorientMode = PointWorldTextReorientMode_t.POINT_WORLD_TEXT_REORIENT_NONE;
      t.DispatchSpawn();
      var mid = new Vector((a.Tail.X + a.Tip.X) / 2, (a.Tail.Y + a.Tip.Y) / 2, (a.Tail.Z + a.Tip.Z) / 2);
      t.Teleport(mid, new QAngle(0, a.Yaw, 0), new Vector(0, 0, 0));
      e = t;
    }
    else
    {
      if (Utilities.CreateEntityByName<CParticleSystem>("info_particle_system") is not { IsValid: true } p) return;
      var ping = _arrowStyle != "line";
      p.EffectName = ping ? PingArrow : LineArrow;
      // Both point from control point 0 to point 1.
      var (at, other) = (a.Tail, a.Tip);
      p.Teleport(at, new QAngle(0, a.Yaw, 0), new Vector(0, 0, 0));
      // ServerControlPoints is a Span<Vector> CounterStrikeSharp cannot make (Vector is a class): the floats go in directly.
      var cps = p.Handle + Schema.GetSchemaOffset("CParticleSystem", "m_vServerControlPoints");
      System.Runtime.InteropServices.Marshal.Copy(new[] { other.X, other.Y, other.Z }, 0, cps, 3);
      p.ServerControlPointAssignments[0] = 1;
      p.TintCP = 16;
      p.Tint = color;
      p.DataCP = 11;
      p.DataCPValue.X = 1;   // its alpha: left out, the arrow is invisible
      p.StartActive = true;
      p.DispatchSpawn();
      p.AcceptInput("SetControlPoint", value: $"1: {other.X} {other.Y} {other.Z}");
      p.AcceptInput("Start");
      e = p;
    }
    _arrows.Add(new ArrowEnt(new CHandle<CBaseEntity>(e.EntityHandle.Raw), (int)e.Index, a.Tip));
  }

  /// <summary>Which arrows each player is not sent: those more than AreaReach away.</summary>
  private void HideArrows()
  {
    _arrowsHidden.Clear();
    foreach (var p in Utilities.GetPlayers())
    {
      if (!p.IsValid || p.IsBot) continue;
      var eye = p.PlayerPawn.Value?.AbsOrigin ?? p.Pawn.Value?.AbsOrigin;
      if (eye == null) continue;
      var hide = new HashSet<int>();
      foreach (var a in _arrows)
      {
        float dx = a.At.X - eye.X, dy = a.At.Y - eye.Y, dz = a.At.Z - eye.Z;
        if (dx * dx + dy * dy + dz * dz > AreaReach * AreaReach) hide.Add(a.Index);
      }
      _arrowsHidden[p.Slot] = hide;
    }
  }

  private void ClearArrows()
  {
    foreach (var a in _arrows) if (a.Ent.Value is { IsValid: true } e) e.Remove();
    _arrows.Clear();
    _arrowsToMake.Clear();
    _arrowPlanning = null;
    _arrowsHidden.Clear();
  }

  /// <summary>css_cs2m_bomb arrows [ping|line|text] [white|band]: the style, redrawn on the planted bomb.</summary>
  private void ArrowsTest(string[] args)
  {
    foreach (var a in args)
    {
      if (a is "ping" or "line" or "text") _arrowStyle = a;
      else if (a is "white" or "band") _arrowsWhite = a == "white";
    }
    if (args.Any(a => a is "ping" or "line" or "text" or "white" or "band")) _areaFor = null;   // the arrows are made again
    Console.WriteLine($"[CaptureThrows] bomb arrows: {_arrowStyle}, {(_arrowsWhite ? "white" : "damage colours")}");
  }
}
