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
/// would do where they stand (and where it comes from), and arrows on the floor show it everywhere (BombArrows.cs): the
/// way the pressure wave goes, coloured red where it kills from full health (100 or more), then by the health needed to
/// live through it (orange 76-100, yellow 51-75, green 26-50, blue 25 or less), none where it does nothing. The floor under
/// the damage grid's 10 x 10 unit cells is traced first (the grid's points are 3-20 units over it, heights rounded to 10).
/// The numbers
/// are CS2's own: the manager reads the map's baked bomb damage (GET /api/bombdamage/{map}, bombdamage.rs: a grid of
/// points 10 units apart with the damage of each site, the game's formula). Like the game, the damage where you stand is
/// that of the grid point nearest to the middle of the body (36 over the feet; measured with bots: within 2 of the real
/// blast). Maps without baked damage (most Workshop maps) get no display.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private const float BodyMiddle = 36f;
  private const float AreaCell = 10f, AreaReach = 2000f;
  private const int AreaTracesPerTick = 400;

  /// <summary>Colour bands by damage: 0 none, 1 under 25 ... 5 kills from full health.</summary>
  private static int Band(int dmg) => dmg <= 0 ? 0 : dmg >= 100 ? 5 : dmg >= 75 ? 4 : dmg >= 50 ? 3 : dmg >= 25 ? 2 : 1;
  private static readonly Color[] BandColors =
  {
    Color.Empty, Color.FromArgb(70, 160, 255), Color.FromArgb(80, 220, 80), Color.FromArgb(255, 220, 40),
    Color.FromArgb(255, 140, 20), Color.FromArgb(255, 40, 40),
  };
  private static readonly string[] BandHtml = { "#aaaaaa", "#46a0ff", "#50dc50", "#ffdc28", "#ff8c14", "#ff2828" };

  /// <summary>A grid cell the blast hurts, with the floor under its middle (Floor NaN: none found).</summary>
  private sealed class AreaCellData
  {
    public required int Gx, Gy, Band, I;   // I: the grid point
    public required short Z;
    public float Floor = float.NaN, SlopeY;
  }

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
    [JsonPropertyName("dirs")] public List<string> Dirs { get; set; } = [];
  }

  /// <summary>The map's damage grid: points by 10-unit column, the damage of each point per site.</summary>
  private sealed class DamageGrid
  {
    public required string Map;
    public required List<BombSiteData> Sites;
    public required short[] Points;   // x y z per point
    public required byte[][] Damage;   // per site, per point
    public byte[][] Dirs = [];   // per site, the wave's yaw and pitch byte per point
    public readonly Dictionary<(int, int), List<int>> Cols = new();

    /// <summary>The grid point nearest to the middle of a body (up over the feet), in 3D at any distance, as the game takes it
    /// (measured on a player held in the air over de_dust2 A: up to 350 units from the point the game used, 11 of 11 exact);
    /// searched in rings of columns until no column further out can hold a nearer one; -1 with none within NearestReach.</summary>
    public int Nearest(Vector feet, float up)
    {
      const int NearestReach = 150;   // columns: 1500 units
      var (x, y, z) = (feet.X, feet.Y, feet.Z + up);
      var (cx, cy) = ((int)Math.Floor(x / 10), (int)Math.Floor(y / 10));
      var best = -1;
      var bestD = float.MaxValue;
      for (var r = 0; r <= NearestReach; r++)
      {
        // A point in ring r is at least (r - 1) * 10 away across the floor.
        if (best >= 0 && r > 0 && bestD <= (r - 1) * 10f * ((r - 1) * 10f)) break;
        // The ring's edge only: its top and bottom rows, then the sides between them.
        for (var k = -r; k <= r; k++)
        {
          Column(cx + k, cy - r);
          if (r > 0) Column(cx + k, cy + r);
          if (k > -r && k < r) { Column(cx - r, cy + k); Column(cx + r, cy + k); }
        }
      }
      return best;

      void Column(int gx, int gy)
      {
        if (!Cols.TryGetValue((gx, gy), out var list)) return;
        foreach (var i in list)
        {
          float px = Points[i * 3] - x, py = Points[i * 3 + 1] - y, pz = Points[i * 3 + 2] - z;
          var d = px * px + py * py + pz * pz;
          if (d < bestD) (bestD, best) = (d, i);
        }
      }
    }

    /// <summary>The damage a body standing side-on to the wave takes (what the floor shows); null off the grid.</summary>
    public int? At(int site, Vector feet) => Nearest(feet, BodyMiddle) is var i and >= 0 ? Damage[site][i] : null;

    /// <summary>The damage this player takes as they stand: the game's own turn of the baked value (libserver.so; the form from
    /// cs2-c4-damage's notes, Apache-2.0, with angles / 255 as this build reads them): under 100, crouched = Scale(d, 0.45),
    /// then Scale(d, 0.53 - 0.06 t), t = 0 facing into the wave .. 1 with the back to it; each step cut to a whole number.
    /// The body's middle is 36 over the feet standing, 27 crouched (half the hull). Checked against 32 blasts on a player
    /// standing (4 spots, 8 ways each): all exact.</summary>
    public int? Felt(int site, Vector feet, QAngle eyes, bool crouched)
    {
      var i = Nearest(feet, crouched ? BodyMiddle * 0.75f : BodyMiddle);
      if (i < 0) return null;
      int d = Damage[site][i];
      if (d >= 100 || Dirs.Length <= site || Dirs[site].Length < i * 2 + 2) return d;
      if (crouched) d = Scale(d, 0.45);
      double wy = Dirs[site][i * 2] / 255.0 * 2 * Math.PI, wp = Dirs[site][i * 2 + 1] / 255.0 * 2 * Math.PI;
      double ey = eyes.Y * Math.PI / 180, ep = eyes.X * Math.PI / 180;
      var dot = Math.Cos(wp) * Math.Cos(wy) * Math.Cos(ep) * Math.Cos(ey) + Math.Cos(wp) * Math.Sin(wy) * Math.Cos(ep) * Math.Sin(ey) + Math.Sin(wp) * Math.Sin(ep);
      var t = Math.Clamp((dot + 1) / 2, 0, 1);
      return Scale(d, 0.53 - 0.06 * t);
    }

    private static int Scale(int d, double b)
    {
      var x = d / 100.0;
      return (int)Math.Clamp(Math.Truncate(100 * x / ((1 / b - 2) * (1 - x) + 1)), 0, 255);
    }
  }

  private DamageGrid? _grid;
  private string? _gridMissing;   // the map whose damage the manager does not have
  private bool _gridFetching;
  private List<AreaCellData>? _areaCells;   // the cells being traced, AreaTracesPerTick a tick
  private int _areaTraced;
  private uint? _areaFor;   // entity index of the bomb the display is for (OurBomb() is a new wrapper every call)
  private int _bombViewTicks;

  private void LoadBombView()
  {
    RegisterListener<Listeners.OnMapStart>(_ => { _grid = null; _gridMissing = null; _areaCells = null; _areaFor = null; });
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
    var g = new DamageGrid
    {
      Map = d.Map, Sites = d.Sites, Points = points, Damage = d.Damage.Select(Convert.FromBase64String).ToArray(),
      Dirs = d.Dirs.Select(Convert.FromBase64String).ToArray(),
    };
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

  /// <summary>Every tick: the arrows while the bomb is there (floor traced, then made, over a few seconds), the numbers 8 times a second.</summary>
  private void BombViewTick()
  {
    var bomb = OurBomb() is { HasExploded: false } b ? b : null;
    if (bomb == null || _grid == null || _grid.Map != Server.MapName || bomb.AbsOrigin is not { } at)
    {
      if (_areaFor != null) ClearArea();
      return;
    }
    var site = SiteOf(_grid, at);
    if (_areaFor != bomb.Index || _arrows.Count > 0 && _arrows[0].Ent.Value is not { IsValid: true })   // a round restart removes them all
    {
      ClearArea();
      _areaFor = bomb.Index;
      _areaCells = AreaCells(_grid, site);
    }
    if (_areaCells != null)
    {
      // First the floor under every cell, a few hundred a tick; then the arrows.
      for (var k = 0; k < AreaTracesPerTick && _areaTraced < _areaCells.Count; k++) TraceFloor(_areaCells[_areaTraced++]);
      if (_areaTraced == _areaCells.Count)
      {
        Console.WriteLine($"[CaptureThrows] bomb damage area: {_areaCells.Count} cells ({_areaCells.Count(c => float.IsNaN(c.Floor))} without a floor) on {_grid.Map} site {site}");
        // Off the game thread: planning ten thousand arrows took 40-50 ms (a long frame).
        var (g, cells, style) = (_grid, _areaCells, _arrowStyle);
        _arrowPlanning = System.Threading.Tasks.Task.Run(() => PlanArrows(g, site, cells, style));
        _areaCells = null;
      }
    }
    else BombArrowsTick();
    if (++_bombViewTicks % 8 != 0) return;
    var name = site == 0 ? "A" : site == 1 ? "B" : (site + 1).ToString();
    foreach (var p in Humans())
    {
      if (State(p) is { } s && (s.Train != null || s.Jump != null)) continue;   // the trainer's status has the middle of the screen
      if (AlivePawn(p) is not { AbsOrigin: { } feet } pawn) continue;
      var dmg = _grid.Felt(site, feet, pawn.EyeAngles, IsDucked(pawn));
      string html;
      if (dmg is not { } dm) html = $"Bomb on {name}: <font color='#aaa'>no damage data here</font>";
      else
      {
        var hp = pawn.Health;
        var what = dm == 0 ? "safe here" : dm >= hp ? "kills you" : $"{hp - dm} health left";
        html = $"Bomb on {name}: <font color='{BandHtml[Band(dm)]}'>{dm} damage</font> <font color='#aaa'>({what})</font>" + FacingHint(site, feet, pawn, dm);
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
        cells.Add(new AreaCellData { Gx = (int)Math.Floor(g.Points[i * 3] / 10.0), Gy = (int)Math.Floor(g.Points[i * 3 + 1] / 10.0), Z = g.Points[i * 3 + 2], Band = band, I = i });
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

  /// <summary>Where the blast comes from on screen (an arrow: ahead, behind, left ...) and what the back to it, and crouched too,
  /// would take; only where the facing changes the damage.</summary>
  private string FacingHint(int site, Vector feet, CCSPlayerPawn pawn, int dm)
  {
    if (_grid == null || dm <= 0 || _grid.Damage[site].Length == 0) return "";
    var i = _grid.Nearest(feet, BodyMiddle);
    if (i < 0 || _grid.Damage[site][i] >= 100 || _grid.Dirs.Length <= site) return "";
    var travel = _grid.Dirs[site][i * 2] / 255f * 360f;
    var from = travel + 180 - pawn.EyeAngles.Y;   // the bomb's side, turned to the view: 0 ahead, 90 left
    var arrow = "\u2191\u2196\u2190\u2199\u2193\u2198\u2192\u2197"[((int)Math.Round(from / 45) % 8 + 8) % 8];
    var back = _grid.Felt(site, feet, new QAngle(0, travel, 0), false);
    var low = _grid.Felt(site, feet, new QAngle(0, travel, 0), true);
    return $" <font color='#aaa'>· blast {arrow} · back to it {back} · crouched {low}</font>";
  }

  private void ClearArea()
  {
    ClearArrows();
    _areaCells = null;
    _areaTraced = 0;
    _areaFor = null;
  }

  /// <summary>What /bomb says about the display once it knows whether the map has the damage.</summary>
  private string BombViewNote() => _grid?.Map == Server.MapName
    ? $"Arrows on the floor show the way the blast goes. {ChatColors.Red}Red{ChatColors.Default} kills from full health; to live through it you need {ChatColors.Orange}76-100{ChatColors.Default}, "
      + $"{ChatColors.Yellow}51-75{ChatColors.Default}, {ChatColors.Green}26-50{ChatColors.Default} or {ChatColors.Blue}25 or less{ChatColors.Default} health; no colour, no damage."
    : "This map has no bomb damage data, so there are no numbers or colours.";
}
