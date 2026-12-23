using System.Drawing;
using System.Net.Http.Headers;
using System.Text.Json;
using System.Text.Json.Serialization;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>
/// The bomb damage display while /bomb's bomb is planted: everyone sees in the middle of the screen how much the blast
/// would do where they stand, and a see-through coloured area on the floor shows it everywhere: red where it kills from
/// full health (100 or more), then by the health needed to live through it (orange 76-100, yellow 51-75, green 26-50,
/// blue 25 or less), nothing where it does nothing. The area is made of the damage grid's 10 x 10 unit cells: the floor
/// under each one is traced (the grid's points are 3-20 units over it, their heights rounded to 10), a row of cells of one
/// colour on one plane (bumps up to AreaFit) is one point_worldtext of "█" (Noto Sans: the block fills its advance, so they
/// join) laid on that plane, tilted with it, AreaLift over it; each player is sent the rows within AreaReach. The numbers
/// are CS2's own: the manager reads the map's baked bomb damage (GET /api/bombdamage/{map}, bombdamage.rs: a grid of
/// points 10 units apart with the damage of each site, the game's formula). Like the game, the damage where you stand is
/// that of the grid point nearest to the middle of the body (36 over the feet; measured with bots: within 2 of the real
/// blast). Maps without baked damage (most Workshop maps) get no display.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private const float BodyMiddle = 36f;
  // "█" in notosans-regular.ttf (2048 units to the em): 1450 wide (its advance), 2485 high (-492 to 1993), centred 0.366 em
  // over the baseline; a centred line's middle is 0.388 em ((ascent 2189 - descent 600) / 2).
  private const float BlockWideEm = 1450f / 2048, BlockHighEm = 2485f / 2048, BlockLowEm = 0.388f - 0.366f;
  private const float AreaCell = 10f, AreaReach = 2000f, AreaFit = 3f, AreaLift = 1.5f, AreaFontPx = 100f;
  private const int AreaMaxCells = 75;   // "█" is 3 bytes, the text at most 511: 75 cells = 129 blocks, 157 on the steepest slope
  private const int AreaAlpha = 110, AreaTracesPerTick = 400, AreaRowsPerTick = 32;

  /// <summary>Colour bands by damage: 0 none, 1 under 25 ... 5 kills from full health.</summary>
  private static int Band(int dmg) => dmg <= 0 ? 0 : dmg >= 100 ? 5 : dmg >= 75 ? 4 : dmg >= 50 ? 3 : dmg >= 25 ? 2 : 1;
  private static readonly Color[] BandColors =
  {
    Color.Empty, Color.FromArgb(AreaAlpha, 70, 160, 255), Color.FromArgb(AreaAlpha, 80, 220, 80), Color.FromArgb(AreaAlpha, 255, 220, 40),
    Color.FromArgb(AreaAlpha, 255, 140, 20), Color.FromArgb(AreaAlpha, 255, 40, 40),
  };
  private static readonly string[] BandHtml = { "#aaaaaa", "#46a0ff", "#50dc50", "#ffdc28", "#ff8c14", "#ff2828" };

  /// <summary>A grid cell the blast hurts, with the floor under its middle (Floor NaN: none found).</summary>
  private sealed class AreaCellData
  {
    public required int Gx, Gy, Band;
    public required short Z;
    public float Floor = float.NaN, SlopeY;
  }

  /// <summary>Cells of one colour in a row on one plane: from gx0 east, count cells; the floor z0 under the first one's middle, rising
  /// SlopeX per unit east and SlopeY per unit north.</summary>
  private sealed record AreaRun(int Gx0, int Gy, int Count, int Band, float Z0, float SlopeX, float SlopeY);
  private sealed record AreaEnt(CHandle<CPointWorldText> Ent, int Index, float X, float Y, float Z);

  private sealed class BombSiteData
  {
    [JsonPropertyName("mins")] public float[] Mins { get; set; } = [];
    [JsonPropertyName("maxs")] public float[] Maxs { get; set; } = [];
  }

  private sealed class BombDamageData
  {
    [JsonPropertyName("map")] public string Map { get; set; } = "";
    [JsonPropertyName("sites")] public List<BombSiteData> Sites { get; set; } = [];
    [JsonPropertyName("points")] public string Points { get; set; } = "";
    [JsonPropertyName("damage")] public List<string> Damage { get; set; } = [];
  }

  /// <summary>The map's damage grid: points by 10-unit column, the damage of each point per site.</summary>
  private sealed class DamageGrid
  {
    public required string Map;
    public required List<BombSiteData> Sites;
    public required short[] Points;   // x y z per point
    public required byte[][] Damage;   // per site, per point
    public readonly Dictionary<(int, int), List<int>> Cols = new();

    /// <summary>The damage at the grid point nearest to the middle of a body standing at feet; null off the grid.</summary>
    public int? At(int site, Vector feet)
    {
      var (x, y, z) = (feet.X, feet.Y, feet.Z + BodyMiddle);
      var (cx, cy) = ((int)Math.Floor(x / 10), (int)Math.Floor(y / 10));
      for (var reach = 1; reach <= 3; reach += 2)
      {
        var best = -1;
        var bestD = float.MaxValue;
        for (var dx = -reach; dx <= reach; dx++)
          for (var dy = -reach; dy <= reach; dy++)
            if (Cols.TryGetValue((cx + dx, cy + dy), out var list))
              foreach (var i in list)
              {
                float px = Points[i * 3] - x, py = Points[i * 3 + 1] - y, pz = Points[i * 3 + 2] - z;
                var d = px * px + py * py + pz * pz;
                if (d < bestD) (bestD, best) = (d, i);
              }
        if (best >= 0 && bestD < 64 * 64) return Damage[site][best];
      }
      return null;
    }
  }

  private DamageGrid? _grid;
  private string? _gridMissing;   // the map whose damage the manager does not have
  private bool _gridFetching;
  private readonly List<AreaEnt> _area = new();
  private List<AreaCellData>? _areaCells;   // the cells being traced, AreaTracesPerTick a tick
  private int _areaTraced;
  private readonly Queue<AreaRun> _areaToMake = new();
  private uint? _areaFor;   // entity index of the bomb the area is for (OurBomb() is a new wrapper every call)
  private readonly Dictionary<int, HashSet<int>> _areaHidden = new();   // by player slot: rows too far to send
  private int _bombViewTicks;

  private void LoadBombView()
  {
    RegisterListener<Listeners.OnMapStart>(_ => { _grid = null; _gridMissing = null; _area.Clear(); _areaCells = null; _areaToMake.Clear(); _areaFor = null; _areaHidden.Clear(); });
    RegisterListener<Listeners.CheckTransmit>(infos =>
    {
      if (_areaHidden.Count == 0) return;
      foreach (var (info, player) in infos)
        if (player is { IsValid: true } && _areaHidden.TryGetValue(player.Slot, out var hide))
          foreach (var i in hide) info.TransmitEntities.Remove(i);
    });
  }

  /// <summary>Gets the map's damage grid from the manager (once per map), then runs then on the game thread.</summary>
  private void FetchGrid(Action? then = null)
  {
    var map = Server.MapName;
    if (_grid?.Map == map || _gridMissing == map || _gridFetching) { then?.Invoke(); return; }
    _gridFetching = true;
    var url = Config.ManagerUrl.TrimEnd('/') + "/api/bombdamage/" + Uri.EscapeDataString(map);
    var token = Config.Token;
    _ = Task.Run(async () =>
    {
      DamageGrid? grid = null;
      var missing = false;
      try
      {
        using var req = new HttpRequestMessage(HttpMethod.Get, url);
        if (!string.IsNullOrEmpty(token)) req.Headers.Authorization = new AuthenticationHeaderValue("Bearer", token);
        using var res = await Http.SendAsync(req);
        if (res.IsSuccessStatusCode && JsonSerializer.Deserialize<BombDamageData>(await res.Content.ReadAsStringAsync()) is { } d) grid = Grid(d);
        else missing = (int)res.StatusCode == 404;
        if (!res.IsSuccessStatusCode) Console.WriteLine($"[CaptureThrows] /api/bombdamage/{map}: manager answered {(int)res.StatusCode}");
      }
      catch (Exception e) { Console.WriteLine($"[CaptureThrows] could not reach {url}: {e.Message}"); }
      Server.NextFrame(() =>
      {
        _gridFetching = false;
        if (Server.MapName == map)
        {
          if (grid != null) _grid = grid;
          else if (missing) _gridMissing = map;
        }
        then?.Invoke();
      });
    });
  }

  private static DamageGrid Grid(BombDamageData d)
  {
    var raw = Convert.FromBase64String(d.Points);
    var points = new short[raw.Length / 2];
    Buffer.BlockCopy(raw, 0, points, 0, points.Length * 2);
    var g = new DamageGrid { Map = d.Map, Sites = d.Sites, Points = points, Damage = d.Damage.Select(Convert.FromBase64String).ToArray() };
    for (var i = 0; i < points.Length / 3; i++)
    {
      var key = ((int)Math.Floor(points[i * 3] / 10.0), (int)Math.Floor(points[i * 3 + 1] / 10.0));
      if (!g.Cols.TryGetValue(key, out var list)) g.Cols[key] = list = new List<int>();
      list.Add(i);
    }
    return g;
  }

  /// <summary>Which site's damage a bomb here does: the site box it is in (64 units to spare: the bomb lies a little above some boxes).</summary>
  private static int SiteOf(DamageGrid g, Vector at)
  {
    var best = 0;
    var bestD = float.MaxValue;
    for (var s = 0; s < g.Sites.Count; s++)
    {
      var (mn, mx) = (g.Sites[s].Mins, g.Sites[s].Maxs);
      if (mn.Length < 3 || mx.Length < 3) continue;
      float Out(int k, float v) => Math.Max(0, Math.Max(mn[k] - 64 - v, v - mx[k] - 64));
      var d = Out(0, at.X) + Out(1, at.Y) + Out(2, at.Z);
      if (d < bestD) (bestD, best) = (d, s);
    }
    return best;
  }

  /// <summary>Every tick: the area while the bomb is there (traced and made over about 4 s), the numbers 8 times a second.</summary>
  private void BombViewTick()
  {
    var bomb = OurBomb() is { HasExploded: false } b ? b : null;
    if (bomb == null || _grid == null || _grid.Map != Server.MapName || bomb.AbsOrigin is not { } at)
    {
      if (_areaFor != null) ClearArea();
      return;
    }
    var site = SiteOf(_grid, at);
    if (_areaFor != bomb.Index || _area.Count > 0 && _area[0].Ent.Value is not { IsValid: true })   // a round restart removes them all
    {
      ClearArea();
      _areaFor = bomb.Index;
      _areaCells = AreaCells(_grid, site);
    }
    if (_areaCells != null)
    {
      // First the floor under every cell, a few hundred a tick; then the rows, AreaRowsPerTick a tick.
      for (var k = 0; k < AreaTracesPerTick && _areaTraced < _areaCells.Count; k++) TraceFloor(_areaCells[_areaTraced++]);
      if (_areaTraced == _areaCells.Count)
      {
        var watch = System.Diagnostics.Stopwatch.StartNew();
        foreach (var r in AreaRuns(_areaCells)) _areaToMake.Enqueue(r);
        Console.WriteLine($"[CaptureThrows] bomb damage area: {_areaCells.Count} cells ({_areaCells.Count(c => float.IsNaN(c.Floor))} without a floor), {_areaToMake.Count} rows on {_grid.Map} site {site} (joined in {watch.ElapsedMilliseconds} ms)");
        _areaCells = null;
      }
    }
    else if (_areaToMake.Count > 0)
      for (var k = 0; k < AreaRowsPerTick && _areaToMake.Count > 0; k++) MakeArea(_areaToMake.Dequeue());
    if (++_bombViewTicks % 8 != 0) return;
    if (_bombViewTicks % 32 == 0) HideFarArea();
    var name = site == 0 ? "A" : site == 1 ? "B" : (site + 1).ToString();
    foreach (var p in Humans())
    {
      if (State(p) is { } s && (s.Train != null || s.Jump != null)) continue;   // the trainer's status has the middle of the screen
      if (AlivePawn(p) is not { AbsOrigin: { } feet } pawn) continue;
      var dmg = _grid.At(site, feet);
      string html;
      if (dmg is not { } dm) html = $"Bomb on {name}: <font color='#aaa'>no damage data here</font>";
      else
      {
        var hp = pawn.Health;
        var what = dm == 0 ? "safe here" : dm >= hp ? "kills you" : $"{hp - dm} health left";
        html = $"Bomb on {name}: <font color='{BandHtml[Band(dm)]}'>{dm} damage</font> <font color='#aaa'>({what}, no armor)</font>";
      }
      p.PrintToCenterHtml(html, 1);
    }
  }

  /// <summary>The cells of a site the blast hurts, west to east, south to north, ready to have their floor traced.</summary>
  private static List<AreaCellData> AreaCells(DamageGrid g, int site)
  {
    var cells = new List<AreaCellData>();
    for (var i = 0; i < g.Points.Length / 3; i++)
    {
      var band = Band(g.Damage[site][i]);
      if (band > 0)
        cells.Add(new AreaCellData { Gx = (int)Math.Floor(g.Points[i * 3] / 10.0), Gy = (int)Math.Floor(g.Points[i * 3 + 1] / 10.0), Z = g.Points[i * 3 + 2], Band = band });
    }
    cells.Sort((a, b) => a.Gy != b.Gy ? a.Gy.CompareTo(b.Gy) : a.Gx != b.Gx ? a.Gx.CompareTo(b.Gx) : a.Z.CompareTo(b.Z));
    return cells;
  }

  /// <summary>The visible floor under a cell's middle (shots' world: no player clips; else players': grates), and how it slopes to the north.</summary>
  private static void TraceFloor(AreaCellData c)
  {
    float x = c.Gx * 10 + 5, y = c.Gy * 10 + 5;
    // From just over the grid point; again from higher when that starts inside something; then what players stand on (grates).
    foreach (var (up, opts) in new[] { (2f, ShotWorld()), (24f, ShotWorld()), (2f, WorldOnly()) })
    {
      var t = Trace.TraceEndShape(new Vector(x, y, c.Z + up), new Vector(x, y, c.Z - 48), null!, opts);
      if (!t.DidHit() || t.Fraction <= 0 || t.IsAllSolid || t.Normal.Z < 0.6f) continue;
      c.Floor = t.EndPos.Z;
      c.SlopeY = -t.Normal.Y / t.Normal.Z;
      return;
    }
  }

  /// <summary>Joins traced cells into rows: next to each other, the same colour, on one plane: the floors within AreaFit of the
  /// best line through them (bumpy ground), north slopes within 0.3, at most AreaMaxCells. The row lies on that line raised to the highest floor, so
  /// it never dips into the ground (at most AreaFit over a hollow). A cell whose floor was not found (a step's edge, a steep
  /// face) takes its neighbour's.</summary>
  private static List<AreaRun> AreaRuns(List<AreaCellData> cells)
  {
    var at = new Dictionary<(int, int, int), AreaCellData>();
    foreach (var c in cells) at.TryAdd((c.Gx, c.Gy, c.Z), c);
    for (var pass = 0; pass < 2; pass++)
      foreach (var c in cells.Where(c => float.IsNaN(c.Floor)).ToList())
        foreach (var (dx, dy) in new[] { (-1, 0), (1, 0), (0, -1), (0, 1) })
          if (new[] { 0, -10, 10 }.Select(dz => at.GetValueOrDefault((c.Gx + dx, c.Gy + dy, c.Z + dz))).FirstOrDefault(n => n != null && !float.IsNaN(n.Floor)) is { } n)
          {
            (c.Floor, c.SlopeY) = (n.Floor, n.SlopeY);
            break;
          }

    var runs = new List<AreaRun>();
    var open = new List<OpenRun>();
    void Close(OpenRun o)
    {
      var (a, b, lo, hi) = Fit(o.Floors);
      runs.Add(new AreaRun(o.Gx0, o.Gy, o.Floors.Count, o.Band, a + hi, b / AreaCell, o.SumSlopeY / o.Floors.Count));
    }
    var row = int.MinValue;
    foreach (var c in cells)
    {
      if (float.IsNaN(c.Floor)) continue;
      if (c.Gy != row) { open.ForEach(Close); open.Clear(); row = c.Gy; }
      var join = open.Find(o =>
      {
        if (o.Gx0 + o.Floors.Count != c.Gx || o.Floors.Count >= AreaMaxCells || o.Band != c.Band || Math.Abs(o.SumSlopeY / o.Floors.Count - c.SlopeY) > 0.3f) return false;
        o.Floors.Add(c.Floor);
        var (_, b, lo, hi) = Fit(o.Floors);
        o.Floors.RemoveAt(o.Floors.Count - 1);
        return Math.Abs(b) <= 7 && hi - lo <= AreaFit;
      });
      if (join != null) { join.Floors.Add(c.Floor); join.SumSlopeY += c.SlopeY; }
      else open.Add(new OpenRun { Gx0 = c.Gx, Gy = c.Gy, Band = c.Band, Floors = [c.Floor], SumSlopeY = c.SlopeY });
    }
    open.ForEach(Close);
    return runs;
  }

  private sealed class OpenRun
  {
    public required int Gx0, Gy, Band;
    public required List<float> Floors;
    public float SumSlopeY;
  }

  /// <summary>Least squares line through floors one cell apart: z = a + b * cell, and the lowest and highest floor off it.</summary>
  private static (float A, float B, float Lo, float Hi) Fit(List<float> f)
  {
    var n = f.Count;
    if (n == 1) return (f[0], 0, 0, 0);
    float xm = (n - 1) / 2f, ym = f.Average(), sxx = 0, sxy = 0;
    for (var i = 0; i < n; i++) { sxx += (i - xm) * (i - xm); sxy += (i - xm) * (f[i] - ym); }
    var b = sxy / sxx;
    var a = ym - b * xm;
    float lo = 0, hi = 0;
    for (var i = 0; i < n; i++) { var r = f[i] - (a + b * i); lo = Math.Min(lo, r); hi = Math.Max(hi, r); }
    return (a, b, lo, hi);
  }

  /// <summary>One row: "█" repeated on the row's plane, AreaLift over it. Angles 0 0 0 lay text flat facing up, reading east with
  /// its top to the north; pitch tilts it east-west, roll north-south.</summary>
  private void MakeArea(AreaRun r)
  {
    if (Utilities.CreateEntityByName<CPointWorldText>("point_worldtext") is not { IsValid: true } t) return;
    var pitch = -Math.Atan(r.SlopeX);
    var roll = Math.Atan(r.SlopeY / Math.Cos(pitch));
    double sp = Math.Sin(pitch), cp = Math.Cos(pitch), sr = Math.Sin(roll), cr = Math.Cos(roll);
    // The text's east (forward), north (left) and up, in the world.
    (double X, double Y, double Z) f = (cp, 0, -sp), l = (sr * sp, cr, sr * cp);
    var u = (X: f.Y * l.Z - f.Z * l.Y, Y: f.Z * l.X - f.X * l.Z, Z: f.X * l.Y - f.Y * l.X);
    // A cell high (north-south) on the floor; as long along the slope as the row is east-west.
    var unitsPerPx = (float)(AreaCell / cr / (BlockHighEm * AreaFontPx));
    var wide = BlockWideEm * AreaFontPx * unitsPerPx;
    var count = Math.Max(1, (int)Math.Round(r.Count * AreaCell / cp / wide));
    float x0 = r.Gx0 * AreaCell, y = r.Gy * AreaCell + AreaCell / 2, z0 = r.Z0 - r.SlopeX * AreaCell / 2;   // the row's west end, middle
    var low = BlockLowEm * AreaFontPx * unitsPerPx;   // the block's middle is this far under the line's
    var o = new Vector((float)(x0 + u.X * AreaLift + l.X * low), (float)(y + u.Y * AreaLift + l.Y * low), (float)(z0 + u.Z * AreaLift + l.Z * low));
    t.MessageText = new string('\u2588', count);
    t.FontName = "Noto Sans";
    t.FontSize = AreaFontPx;
    t.WorldUnitsPerPx = unitsPerPx;
    t.Color = BandColors[r.Band];
    t.Fullbright = true;
    t.Enabled = true;
    t.DrawBackground = false;
    t.JustifyHorizontal = PointWorldTextJustifyHorizontal_t.POINT_WORLD_TEXT_JUSTIFY_HORIZONTAL_LEFT;
    t.JustifyVertical = PointWorldTextJustifyVertical_t.POINT_WORLD_TEXT_JUSTIFY_VERTICAL_CENTER;
    t.ReorientMode = PointWorldTextReorientMode_t.POINT_WORLD_TEXT_REORIENT_NONE;
    t.DispatchSpawn();
    t.Teleport(o, new QAngle((float)(pitch * 180 / Math.PI), 0, (float)(roll * 180 / Math.PI)), new Vector(0, 0, 0));
    var mid = r.Count * AreaCell / 2;
    _area.Add(new AreaEnt(new CHandle<CPointWorldText>(t.EntityHandle.Raw), (int)t.Index, x0 + mid, y, z0 + r.SlopeX * mid));
  }

  /// <summary>Which rows each player is not sent: those whose middle is more than AreaReach away.</summary>
  private void HideFarArea()
  {
    _areaHidden.Clear();
    if (_area.Count == 0) return;
    foreach (var p in Utilities.GetPlayers())
    {
      if (!p.IsValid || p.IsBot) continue;
      var eye = p.PlayerPawn.Value?.AbsOrigin ?? p.Pawn.Value?.AbsOrigin;
      if (eye == null) continue;
      var hide = new HashSet<int>();
      foreach (var d in _area)
      {
        float dx = d.X - eye.X, dy = d.Y - eye.Y, dz = d.Z - eye.Z;
        if (dx * dx + dy * dy + dz * dz > AreaReach * AreaReach) hide.Add(d.Index);
      }
      _areaHidden[p.Slot] = hide;
    }
  }

  private void ClearArea()
  {
    foreach (var d in _area) if (d.Ent.Value is { IsValid: true } e) e.Remove();
    _area.Clear();
    _areaCells = null;
    _areaTraced = 0;
    _areaToMake.Clear();
    _areaHidden.Clear();
    _areaFor = null;
  }

  /// <summary>What /bomb says about the display once it knows whether the map has the damage.</summary>
  private string BombViewNote() => _grid?.Map == Server.MapName
    ? $"On the floor: {ChatColors.Red}red{ChatColors.Default} kills from full health; to live through it you need {ChatColors.Orange}76-100{ChatColors.Default}, "
      + $"{ChatColors.Yellow}51-75{ChatColors.Default}, {ChatColors.Green}26-50{ChatColors.Default} or {ChatColors.Blue}25 or less{ChatColors.Default} health; no colour, no damage."
    : "This map has no bomb damage data, so there are no numbers or colours.";
}
