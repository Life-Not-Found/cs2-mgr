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
/// would do where they stand, and red lines on the floor mark where it kills from full health (100 or more). The numbers
/// are CS2's own: the manager reads the map's baked bomb damage (GET /api/bombdamage/{map}, bombdamage.rs: a grid of
/// points 10 units apart with the damage of each site, the game's formula). Like the game, the damage is that of the
/// grid point nearest to the middle of the body (36 over the feet; measured with bots: within 2 of the real blast).
/// Maps without baked damage (most Workshop maps) get no display.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private const float BodyMiddle = 36f;
  private static readonly Color LethalColor = Color.FromArgb(255, 255, 60, 60);

  private sealed class BombSiteData
  {
    [JsonPropertyName("mins")] public float[] Mins { get; set; } = [];
    [JsonPropertyName("maxs")] public float[] Maxs { get; set; } = [];
    [JsonPropertyName("lethal")] public List<List<float[]>> Lethal { get; set; } = [];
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
  private readonly List<CHandle<CBeam>> _lethalBeams = new();
  private CPlantedC4? _lethalFor;   // the bomb the lines are drawn for
  private int _bombViewTicks;

  private void LoadBombView()
  {
    RegisterListener<Listeners.OnMapStart>(_ => { _grid = null; _gridMissing = null; _lethalBeams.Clear(); _lethalFor = null; });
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

  /// <summary>Every tick: the numbers 8 times a second, the lines while the bomb is there.</summary>
  private void BombViewTick()
  {
    if (++_bombViewTicks % 8 != 0) return;
    var bomb = OurBomb() is { HasExploded: false } b ? b : null;
    if (bomb == null || _grid == null || _grid.Map != Server.MapName || bomb.AbsOrigin is not { } at)
    {
      if (_lethalBeams.Count > 0) ClearLethal();
      return;
    }
    var site = SiteOf(_grid, at);
    if (!ReferenceEquals(_lethalFor, bomb) || _lethalBeams.Any(h => h.Value is not { IsValid: true })) DrawLethal(bomb, site);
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
        var color = dm >= 100 ? "#ff4040" : dm >= hp ? "#ff8040" : dm >= 50 ? "#ffc040" : dm > 0 ? "#80e080" : "#aaa";
        var what = dm == 0 ? "safe here" : dm >= hp ? "kills you" : $"{hp - dm} health left";
        html = $"Bomb on {name}: <font color='{color}'>{dm} damage</font> <font color='#aaa'>({what}, no armor)</font>";
      }
      p.PrintToCenterHtml(html, 1);
    }
  }

  private void DrawLethal(CPlantedC4 bomb, int site)
  {
    ClearLethal();
    _lethalFor = bomb;
    foreach (var line in _grid!.Sites[site].Lethal)
      for (var i = 1; i < line.Count; i++)
      {
        if (Utilities.CreateEntityByName<CBeam>("beam") is not { IsValid: true } beam) continue;
        var (a, c) = (line[i - 1], line[i]);
        beam.Render = LethalColor;
        beam.Width = beam.EndWidth = 1.5f;
        beam.Teleport(new Vector(a[0], a[1], a[2]), new QAngle(0, 0, 0), new Vector(0, 0, 0));
        (beam.EndPos.X, beam.EndPos.Y, beam.EndPos.Z) = (c[0], c[1], c[2]);
        beam.DispatchSpawn();
        _lethalBeams.Add(new CHandle<CBeam>(beam.EntityHandle.Raw));
      }
  }

  private void ClearLethal()
  {
    foreach (var h in _lethalBeams) if (h.Value is { IsValid: true } beam) beam.Remove();
    _lethalBeams.Clear();
    _lethalFor = null;
  }

  /// <summary>What /bomb says about the display once it knows whether the map has the damage.</summary>
  private string BombViewNote() => _grid?.Map == Server.MapName
    ? "Red lines on the floor: where it kills from full health."
    : "This map has no bomb damage data, so there are no numbers or lines.";
}
