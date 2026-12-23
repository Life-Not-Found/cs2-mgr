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
/// would do where they stand, and dots on the floor (like /spawns': "●" point_worldtext laid flat, a dot every 30 units,
/// each the damage of the grid point under it) show it everywhere: red where it kills from full health (100 or more), then
/// by the health needed to live through it (orange 76-100, yellow 51-75, green 26-50, blue 25 or less), none where it does
/// nothing. A row of same-coloured dots on one floor is one entity ("●●●●"); each player is sent the dots within
/// DotReach of them. The numbers are CS2's own: the manager reads the map's baked bomb damage (GET /api/bombdamage/{map},
/// bombdamage.rs: a grid of points 10 units apart with the damage of each site, the game's formula). Like the game, the
/// damage where you stand is that of the grid point nearest to the middle of the body (36 over the feet; measured with
/// bots: within 2 of the real blast). Maps without baked damage (most Workshop maps) get no display.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private const float BodyMiddle = 36f;
  private const int DotStep = 3;   // grid points between dots: 30 units
  private const float DotCell = DotStep * 10f, DotReach = 2000f, DotAdvanceEm = 0.604f;   // Noto Sans "●" advance (notosans-regular.ttf)
  private const int DotsPerTick = 64;

  /// <summary>Colour bands by damage: 0 none, 1 under 25 ... 5 kills from full health.</summary>
  private static int Band(int dmg) => dmg <= 0 ? 0 : dmg >= 100 ? 5 : dmg >= 75 ? 4 : dmg >= 50 ? 3 : dmg >= 25 ? 2 : 1;
  private static readonly Color[] BandColors =
  {
    Color.Empty, Color.FromArgb(255, 70, 160, 255), Color.FromArgb(255, 80, 220, 80), Color.FromArgb(255, 255, 220, 40),
    Color.FromArgb(255, 255, 140, 20), Color.FromArgb(255, 255, 40, 40),
  };
  private static readonly string[] BandHtml = { "#aaaaaa", "#46a0ff", "#50dc50", "#ffdc28", "#ff8c14", "#ff2828" };

  /// <summary>A row of dots of one colour on one floor: from x0 to the east, count dots, DotCell apart.</summary>
  private sealed record DotRun(float X0, float Y, float Z, int Count, int Band);
  private sealed record DotEnt(CHandle<CPointWorldText> Ent, int Index, float X, float Y, float Z);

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
  private readonly List<DotEnt> _dots = new();
  private readonly Queue<DotRun> _dotsToMake = new();
  private uint? _dotsFor;   // entity index of the bomb the dots are for (OurBomb() is a new wrapper every call)
  private readonly Dictionary<int, HashSet<int>> _dotsHidden = new();   // by player slot: dots too far to send
  private int _bombViewTicks;

  private void LoadBombView()
  {
    RegisterListener<Listeners.OnMapStart>(_ => { _grid = null; _gridMissing = null; _dots.Clear(); _dotsToMake.Clear(); _dotsFor = null; _dotsHidden.Clear(); });
    RegisterListener<Listeners.CheckTransmit>(infos =>
    {
      if (_dotsHidden.Count == 0) return;
      foreach (var (info, player) in infos)
        if (player is { IsValid: true } && _dotsHidden.TryGetValue(player.Slot, out var hide))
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

  /// <summary>Every tick: the dots while the bomb is there (a few each tick), the numbers 8 times a second.</summary>
  private void BombViewTick()
  {
    var bomb = OurBomb() is { HasExploded: false } b ? b : null;
    if (bomb == null || _grid == null || _grid.Map != Server.MapName || bomb.AbsOrigin is not { } at)
    {
      if (_dotsFor != null) ClearDots();
      return;
    }
    var site = SiteOf(_grid, at);
    if (_dotsFor != bomb.Index || _dots.Any(d => d.Ent.Value is not { IsValid: true }))
    {
      ClearDots();   // a new bomb, or a round restart took them
      _dotsFor = bomb.Index;
      foreach (var r in DotRuns(_grid, site)) _dotsToMake.Enqueue(r);
    }
    if (_dotsToMake.Count > 0)
    {
      for (var k = 0; k < DotsPerTick && _dotsToMake.Count > 0; k++) MakeDots(_dotsToMake.Dequeue());
      if (_dotsToMake.Count == 0) Console.WriteLine($"[CaptureThrows] bomb damage dots: {_dots.Count} rows on {_grid.Map} site {site}");
    }
    if (++_bombViewTicks % 8 != 0) return;
    if (_bombViewTicks % 32 == 0) HideFarDots();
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

  /// <summary>The dots of a site: every third grid point both ways that the blast hurts, joined into rows of one colour on one floor.</summary>
  private static List<DotRun> DotRuns(DamageGrid g, int site)
  {
    var dots = new List<(int Gy, int Gx, short Z, int Band)>();
    for (var i = 0; i < g.Points.Length / 3; i++)
    {
      var (gx, gy) = ((int)Math.Floor(g.Points[i * 3] / 10.0), (int)Math.Floor(g.Points[i * 3 + 1] / 10.0));
      if (((gx % DotStep) + DotStep) % DotStep != 0 || ((gy % DotStep) + DotStep) % DotStep != 0) continue;
      var band = Band(g.Damage[site][i]);
      if (band > 0) dots.Add((gy, gx, g.Points[i * 3 + 2], band));
    }
    dots.Sort();
    var runs = new List<DotRun>();
    var open = new List<(int LastGx, int Band, short Z, int First, int Count, int Gy)>();
    void Close(int k) { var o = open[k]; runs.Add(new DotRun(o.First * 10 + 5, o.Gy * 10 + 5, o.Z, o.Count, o.Band)); }
    var row = int.MinValue;
    foreach (var d in dots)
    {
      if (d.Gy != row) { for (var k = 0; k < open.Count; k++) Close(k); open.Clear(); row = d.Gy; }
      var at = open.FindIndex(o => o.LastGx == d.Gx - DotStep && o.Band == d.Band && Math.Abs(o.Z - d.Z) <= 6);
      if (at >= 0) open[at] = open[at] with { LastGx = d.Gx, Count = open[at].Count + 1 };
      else open.Add((d.Gx, d.Band, d.Z, d.Gx, 1, d.Gy));
    }
    for (var k = 0; k < open.Count; k++) Close(k);
    return runs;
  }

  /// <summary>One row of dots: "●" repeated, flat on the floor (found under the first dot), its first dot at X0.</summary>
  private void MakeDots(DotRun r)
  {
    if (Utilities.CreateEntityByName<CPointWorldText>("point_worldtext") is not { IsValid: true } t) return;
    var unitsPerPx = DotCell / (DotAdvanceEm * DotFontPx);
    var floor = GroundAt(r.X0, r.Y, r.Z + 16, 48)?[2] ?? r.Z - 4;
    t.MessageText = new string('\u25CF', r.Count);
    t.FontName = "Noto Sans";
    t.FontSize = DotFontPx;
    t.WorldUnitsPerPx = unitsPerPx;
    t.Color = BandColors[r.Band];
    t.Fullbright = true;
    t.Enabled = true;
    t.DrawBackground = false;
    t.JustifyHorizontal = PointWorldTextJustifyHorizontal_t.POINT_WORLD_TEXT_JUSTIFY_HORIZONTAL_LEFT;
    t.JustifyVertical = PointWorldTextJustifyVertical_t.POINT_WORLD_TEXT_JUSTIFY_VERTICAL_CENTER;
    t.ReorientMode = PointWorldTextReorientMode_t.POINT_WORLD_TEXT_REORIENT_NONE;
    t.DispatchSpawn();
    // Each "●" is centred in its advance (one DotCell): the text starts half a cell before the first dot.
    t.Teleport(new Vector(r.X0 - DotCell / 2, r.Y + DotLow * DotFontPx * unitsPerPx, floor + 1), new QAngle(0, 0, 0), new Vector(0, 0, 0));
    _dots.Add(new DotEnt(new CHandle<CPointWorldText>(t.EntityHandle.Raw), (int)t.Index, r.X0 + (r.Count - 1) * DotCell / 2, r.Y, floor));
  }

  /// <summary>Which rows each player is not sent: those whose middle is more than DotReach away (plus half the row).</summary>
  private void HideFarDots()
  {
    _dotsHidden.Clear();
    if (_dots.Count == 0) return;
    foreach (var p in Utilities.GetPlayers())
    {
      if (!p.IsValid || p.IsBot) continue;
      var eye = p.PlayerPawn.Value?.AbsOrigin ?? p.Pawn.Value?.AbsOrigin;
      if (eye == null) continue;
      var hide = new HashSet<int>();
      foreach (var d in _dots)
      {
        float dx = d.X - eye.X, dy = d.Y - eye.Y, dz = d.Z - eye.Z;
        if (dx * dx + dy * dy + dz * dz > DotReach * DotReach) hide.Add(d.Index);
      }
      _dotsHidden[p.Slot] = hide;
    }
  }

  private void ClearDots()
  {
    foreach (var d in _dots) if (d.Ent.Value is { IsValid: true } e) e.Remove();
    _dots.Clear();
    _dotsToMake.Clear();
    _dotsHidden.Clear();
    _dotsFor = null;
  }

  /// <summary>What /bomb says about the display once it knows whether the map has the damage.</summary>
  private string BombViewNote() => _grid?.Map == Server.MapName
    ? $"Dots on the floor: {ChatColors.Red}red{ChatColors.Default} kills from full health; to live through it you need {ChatColors.Orange}76-100{ChatColors.Default}, "
      + $"{ChatColors.Yellow}51-75{ChatColors.Default}, {ChatColors.Green}26-50{ChatColors.Default} or {ChatColors.Blue}25 or less{ChatColors.Default} health; no dot, no damage."
    : "This map has no bomb damage data, so there are no numbers or dots.";
}
