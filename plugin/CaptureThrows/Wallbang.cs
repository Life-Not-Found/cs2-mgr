using System.Drawing;
using System.Globalization;
using System.Text.Json;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>
/// Wallbangs. While a player records (/rec) or trains a wallbang lineup, every shot is kept: where they stood and looked
/// (weapon_fire) and where its bullets hit (bullet_impact, same tick). A bullet went through when it ended up past the
/// first surface on its way: a trace from the eye towards its last impact finds that surface, the wall point. This works
/// whether CS2 reports one impact per bullet or one per surface. Shots of one weapon close together from one spot are a
/// spray. Only bullets that went through and hit someone count: a body behind the wall on the bullet's way, from
/// where everyone stood as it was fired (a /bot takes no damage, so player_hurt alone would miss it). A spray with such
/// hits is a wallbang, its area the wall points of those bullets, its target the body hit most.
/// The trainer puts a bot on the target, draws the area on the wall for the trainee (easy, medium) and judges each
/// spray: hit when at least half of the bullets that went through are in the area, or one goes through the bot.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private sealed class Shot
  {
    public int Tick;
    public float At;
    public float[] Pos = null!, Eye = null!, Ang = null!;
    public bool Crouch, Scoped;
    public string Weapon = "";
    public int Walls;   // bullet_damage: walls before a player
    public readonly List<float[]> Impacts = new();
    public readonly List<(float[] Pos, int Dmg, int Group)> Hits = new();
    public List<Body> Bodies = new();   // everyone else alive as it was fired
    public List<Bullet>? Bullets;   // worked out once
  }

  /// <summary>A player's body: feet, facing, crouched.</summary>
  private sealed record Body(float[] Pos, float Yaw, bool Crouch);

  private sealed record Bullet(float[] Wall, float[] End, float[] Normal, bool Through, Body? Hit);

  private sealed record Spray(List<Shot> Shots, List<Bullet> Through);

  private const float SprayGap = 0.6f, SprayMove = 48f, AreaMargin = 6f;
  private const int MaxShots = 400;
  private static readonly Color AreaColor = Color.FromArgb(255, 60, 255, 110);

  /// <summary>A trainee's circle: drawn from that recording (the object: a fetch or a new recording is a new one) on that difficulty.</summary>
  private sealed record BangDrawn(Lineup Of, string Mode, List<CHandle<CBeam>> Beams, List<int> Indexes);
  private readonly Dictionary<ulong, BangDrawn> _bangDrawn = new();

  private static readonly string[] NotGuns = { "knife", "bayonet", "grenade", "flashbang", "molotov", "decoy", "taser", "c4", "healthshot" };

  private void LoadWallbang()
  {
    RegisterEventHandler<EventWeaponFire>((e, _) =>
    {
      if (e.Userid is not { IsValid: true, IsBot: false } p || !_players.TryGetValue(p.SteamID, out var s) || !WatchShots(p, s)) return HookResult.Continue;
      var weapon = e.Weapon ?? "";
      if (NotGuns.Any(weapon.Contains) || AlivePawn(p) is not { } pawn || pawn.AbsOrigin is not { } o) return HookResult.Continue;
      var eye = new[] { o.X, o.Y, o.Z + pawn.ViewOffset.Z };
      s.Fired.Add(new Shot
      {
        Tick = Server.TickCount, At = Server.CurrentTime, Pos = Xyz(o), Eye = eye, Ang = Xyz(pawn.EyeAngles),
        Crouch = IsDucked(pawn), Scoped = pawn.IsScoped, Weapon = weapon.StartsWith("weapon_") ? weapon : "weapon_" + weapon,
        Bodies = Utilities.GetPlayers().Where(o => o.IsValid && o.Slot != p.Slot).Select(AlivePawn).OfType<CCSPlayerPawn>()
          .Select(b => new Body(Xyz(b.AbsOrigin!), b.EyeAngles.Y, IsDucked(b))).ToList(),
      });
      if (s.Fired.Count > MaxShots) s.Fired.RemoveRange(0, s.Fired.Count - MaxShots);
      return HookResult.Continue;
    });
    RegisterEventHandler<EventBulletImpact>((e, _) =>
    {
      if (ShotNow(e.Userid) is { } shot) shot.Impacts.Add(new[] { e.X, e.Y, e.Z });
      return HookResult.Continue;
    });
    RegisterEventHandler<EventPlayerHurt>((e, _) =>
    {
      if (ShotNow(e.Attacker) is { } shot && e.Userid?.PlayerPawn.Value?.AbsOrigin is { } v)
        shot.Hits.Add((Xyz(v), e.DmgHealth, e.Hitgroup));
      return HookResult.Continue;
    });
    RegisterEventHandler<EventBulletDamage>((e, _) =>
    {
      if (ShotNow(e.Attacker) is { } shot) shot.Walls = Math.Max(shot.Walls, e.NumPenetrations);
      return HookResult.Continue;
    });
    RegisterListener<Listeners.OnMapStart>(_ => { _bangDrawn.Clear(); foreach (var s in _players.Values) { s.Fired.Clear(); s.Adjust = null; } });
    // A kill of the trainee's own target bot: what the wallbang trainer counts.
    RegisterEventHandler<EventPlayerDeath>((e, _) =>
    {
      if (e.Userid is { IsValid: true, IsBot: true, UserId: { } id } && _placed.TryGetValue(id, out var spot) && spot.Bang
          && e.Attacker is { IsValid: true, IsBot: false } a && a.SteamID == spot.TrainFor && _players.TryGetValue(a.SteamID, out var s) && s.Adjust == null)
        s.BangKill = (Server.CurrentTime, e.Penetrated > 0);
      return HookResult.Continue;
    });
    AddCommand("css_adjust", "Wallbang trainer: change where you stand and how you spray; /s keeps it", (p, i) => Cmd(p, i, () => Adjust(p!)));
    RegisterListener<Listeners.CheckTransmit>(infos =>
    {
      if (_bangDrawn.Count == 0) return;
      foreach (var (info, player) in infos)
      {
        var id = player is { IsValid: true } ? player.SteamID : 0;
        foreach (var (owner, d) in _bangDrawn)
          if (owner != id) foreach (var i in d.Indexes) info.TransmitEntities.Remove(i);
      }
    });
  }

  /// <summary>Shots are kept while a /rec runs or a wallbang is trained.</summary>
  private bool WatchShots(CCSPlayerController p, PlayerState s) => s.Route is { Armed: false } || TrainingBang(p) != null;

  private Shot? ShotNow(CCSPlayerController? p) =>
    p is { IsValid: true, IsBot: false } && _players.TryGetValue(p.SteamID, out var s) && s.Fired.Count > 0 && s.Fired[^1].Tick >= Server.TickCount - 1 ? s.Fired[^1] : null;

  // ------------------------------------------------------------------ bullets and sprays

  private static TraceOptions ShotWorld() => new() { InteractsAs = Contents.Player, InteractsWith = Masks.ShotBrushOnly, InteractsExclude = Contents.Player | Contents.Npc | Contents.Hitbox };

  private static float Dist(float[] a, float[] b) => MathF.Sqrt((a[0] - b[0]) * (a[0] - b[0]) + (a[1] - b[1]) * (a[1] - b[1]) + (a[2] - b[2]) * (a[2] - b[2]));

  /// <summary>
  /// The shot's bullets: impacts in one direction from the eye are one bullet (a shotgun has several). Its wall point is
  /// the first surface a trace from the eye towards its last impact meets; it went through when that impact is further.
  /// </summary>
  private static List<Bullet> Bullets(Shot s)
  {
    if (s.Bullets != null) return s.Bullets;
    var groups = new List<List<float[]>>();
    foreach (var i in s.Impacts.OrderBy(i => Dist(s.Eye, i)))
    {
      var d = Dist(s.Eye, i);
      if (d < 1) continue;
      var g = groups.FirstOrDefault(g => Dot(Dir(s.Eye, g[0]), Dir(s.Eye, i)) > 0.9995f);
      if (g != null) g.Add(i); else groups.Add(new List<float[]> { i });
    }
    s.Bullets = new();
    foreach (var g in groups)
    {
      var end = g[^1];
      var tr = Trace.TraceEndShape(new Vector(s.Eye[0], s.Eye[1], s.Eye[2]), new Vector(end[0], end[1], end[2]), null!, ShotWorld());
      var hit = tr.DidHit() && tr.Fraction < 1 ? Xyz(tr.EndPos) : end;
      var normal = tr.DidHit() ? Xyz(tr.Normal) : Dir(end, s.Eye);
      var through = Dist(s.Eye, end) > Dist(s.Eye, hit) + 4f || (s.Walls > 0 && s.Hits.Count > 0);
      s.Bullets.Add(new Bullet(hit, end, normal, through, through ? BodyHit(s, hit, end) : null));
    }
    return s.Bullets;
  }

  /// <summary>
  /// The first body behind the wall on the bullet's way: as far as its last impact (and a little more), or anywhere along
  /// it when that impact is the wall itself (a body that stopped it reports none). A hit CS2 reported (player_hurt)
  /// counts too.
  /// </summary>
  private static Body? BodyHit(Shot s, float[] wall, float[] end)
  {
    var dir = Dir(s.Eye, end);
    var past = Dist(wall, end);
    var limit = past < 32f ? 4096f : past + 64f;
    var body = s.Bodies.Where(b => Through(wall, dir, limit, b) is not null).OrderBy(b => Dist(wall, b.Pos)).FirstOrDefault();
    if (body != null || s.Hits.Count == 0) return body;
    var h = s.Hits[^1].Pos;
    return s.Bodies.OrderBy(b => Dist(b.Pos, h)).FirstOrDefault(b => Dist(b.Pos, h) < 40f) ?? new Body(h, 0, false);
  }

  /// <summary>Where a way from <paramref name="from"/> along <paramref name="dir"/> (up to limit) goes through a body's box (36 wide, 72 or 54 high), else null.</summary>
  private static float[]? Through(float[] from, float[] dir, float limit, Body b)
  {
    var h = b.Crouch ? CrouchedHull : StandingHull;
    var mid = new[] { b.Pos[0], b.Pos[1], b.Pos[2] + h / 2 };
    var k = Math.Clamp(Dot(new[] { mid[0] - from[0], mid[1] - from[1], mid[2] - from[2] }, dir), 0f, limit);
    var q = new[] { from[0] + dir[0] * k, from[1] + dir[1] * k, from[2] + dir[2] * k };
    return MathF.Abs(q[0] - b.Pos[0]) <= 18f && MathF.Abs(q[1] - b.Pos[1]) <= 18f && q[2] >= b.Pos[2] && q[2] <= b.Pos[2] + h ? q : null;
  }

  private static float[] Dir(float[] from, float[] to)
  {
    var d = Dist(from, to);
    return d < 1e-3f ? new[] { 0f, 0f, 0f } : new[] { (to[0] - from[0]) / d, (to[1] - from[1]) / d, (to[2] - from[2]) / d };
  }

  private static float Dot(float[] a, float[] b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];

  /// <summary>Shots of one weapon, each within 0.6 s of the one before, from one spot: sprays, oldest first.</summary>
  private static List<Spray> Sprays(IEnumerable<Shot> shots)
  {
    var out_ = new List<Spray>();
    List<Shot>? cur = null;
    foreach (var s in shots)
    {
      if (cur == null || s.Weapon != cur[^1].Weapon || s.At - cur[^1].At > SprayGap || Dist(s.Pos, cur[0].Pos) > SprayMove)
        out_.Add(new Spray(cur = new List<Shot>(), new List<Bullet>()));
      cur.Add(s);
    }
    foreach (var sp in out_) sp.Through.AddRange(sp.Shots.SelectMany(Bullets).Where(b => b.Through));
    return out_;
  }

  /// <summary>
  /// What /rec keeps: sprays with a bullet through a wall into someone, the last one from each spot (only their hits:
  /// Through holds just those). NoHit = sprays that went through and hit nobody.
  /// </summary>
  private static (List<Spray> Kept, int NoHit) Wallbangs(IEnumerable<Shot> shots)
  {
    var all = Sprays(shots).Where(sp => sp.Through.Count > 0).ToList();
    var bangs = all.Where(sp => sp.Through.Any(b => b.Hit != null)).Select(sp => sp with { Through = sp.Through.Where(b => b.Hit != null).ToList() }).ToList();
    return (bangs.Where((sp, i) => !bangs.Skip(i + 1).Any(o => JumpTrack.Flat(o.Shots[0].Pos, sp.Shots[0].Pos) <= RecMovedUnits)).ToList(), all.Count - bangs.Count);
  }

  private static float[] Centre(IReadOnlyList<float[]> pts) =>
    new[] { pts.Average(q => q[0]), pts.Average(q => q[1]), pts.Average(q => q[2]) };

  private static string GunName(string weapon) =>
    CultureInfo.InvariantCulture.TextInfo.ToTitleCase(weapon.Replace("weapon_", "").Replace("_silencer", "-S").Replace('_', ' '));

  private Dictionary<string, object?> WallbangBody(CCSPlayerController p, Spray sp, string? name)
  {
    var first = sp.Shots[0];
    var walls = sp.Through.Select(b => b.Wall).ToList();
    var land = Centre(walls);
    var far = sp.Through.Select(b => b.End).OrderByDescending(e => Dist(first.Eye, e)).First();
    var hits = sp.Shots.SelectMany(s => s.Hits.Select(h => (h, s.Walls))).ToList();
    var normal = Unit(Centre(sp.Through.Select(b => b.Normal).ToList()));
    // The target: the body most bullets went into.
    var target = sp.Through.GroupBy(b => b.Hit!).OrderByDescending(g => g.Count()).First().Key;
    var how = $"{GunName(first.Weapon)}, {sp.Shots.Count} {(sp.Shots.Count == 1 ? "shot" : "shots")}" + (first.Crouch ? ", crouched" : "") + (first.Scoped ? ", scoped" : "");
    var game = new Dictionary<string, object?>
    {
      ["pos"] = R3(first.Pos), ["ang"] = R3(first.Ang), ["eye"] = R3(first.Eye), ["land"] = R3(land),
      ["crouch"] = first.Crouch, ["scoped"] = first.Scoped, ["weapon"] = first.Weapon, ["shots"] = sp.Shots.Count,
      ["spray"] = walls.Select(R3).ToArray(), ["ends"] = sp.Through.Select(b => R3(b.End)).ToArray(), ["normal"] = R3(normal),
      ["walls"] = Math.Max(1, sp.Shots.Max(s => s.Walls)),
      ["hits"] = hits.Select(x => new Dictionary<string, object?> { ["pos"] = R3(x.h.Pos), ["dmg"] = x.h.Dmg, ["hitgroup"] = x.h.Group, ["walls"] = x.Walls }).ToArray(),
      ["target"] = R3(target.Pos), ["targetYaw"] = R(target.Yaw), ["targetCrouch"] = target.Crouch,
      // The bullet's way for the map and the timeline: eye, wall, where it stopped; a bullet has no flight to speak of.
      ["path"] = new[] { new[] { R(first.Eye[0]), R(first.Eye[1]), R(first.Eye[2]), 0 }, new[] { R(land[0]), R(land[1]), R(land[2]), 0.01 }, new[] { R(far[0]), R(far[1]), R(far[2]), 0.02 } },
      ["player"] = p.PlayerName, ["steamid"] = p.SteamID.ToString(CultureInfo.InvariantCulture), ["build"] = _build,
    };
    return new Dictionary<string, object?> { ["type"] = "wallbang", ["map"] = Server.MapName, ["name"] = name ?? $"Wallbang {DateTime.Now:HH:mm:ss}", ["how"] = how, ["game"] = game };
  }

  // ------------------------------------------------------------------ the trainer

  /// <summary>The wallbang lineup a trainee is on, if any.</summary>
  private Lineup? TrainingBang(CCSPlayerController p)
  {
    var t = Trainee(p);
    var here = TrainList(t);
    return t == null || t.MapDone || t.Index >= here.Count || t.Map != Server.MapName || here[t.Index].Type != "wallbang" ? null : here[t.Index];
  }

  /// <summary>The lineup's gun in hand (a wallbang), else its grenade.</summary>
  private static void GiveFor(CCSPlayerController p, Lineup l)
  {
    if (l.Type != "wallbang") { GiveGrenade(p, l.Type); return; }
    if (l.Weapon.Length == 0 || p.PlayerPawn.Value?.WeaponServices is not { } ws) return;
    if (!ws.MyWeapons.Any(w => w.Value?.DesignerName == l.Weapon)) p.GiveNamedItem(l.Weapon);
    Server.NextFrame(() => { if (p.IsValid) p.ExecuteClientCommandFromServer("use " + l.Weapon); });
  }

  /// <summary>Every tick: a trainee's spray that ended (no shot for 0.6 s) is judged; the area is drawn for whoever needs it.</summary>
  private void BangTick()
  {
    if (Server.TickCount % 8 == 0)
      foreach (var p in Utilities.GetPlayers())
        if (p.IsValid && !p.IsBot && (TrainingBang(p) is { Target.Length: 3 } bl ? bl : TrainingFlashBot(p)) is { } tl) BangBot(p, tl);
    foreach (var (id, s) in _players)
    {
      if (s.Fired.Count == 0 || s.Fired[^1].At == s.BangJudged || Server.CurrentTime - s.Fired[^1].At < SprayGap) continue;
      if (Utilities.GetPlayerFromSteamId(id) is not { IsValid: true } p || TrainingBang(p) is not { } l) continue;
      s.BangJudged = s.Fired[^1].At;
      if (s.Adjust != null) continue;   // adjusting: nothing is judged
      var sp = Sprays(s.Fired).Last();
      JudgeBang(p, l, sp);
    }
    foreach (var (id, d) in _bangDrawn.ToList())
    {
      var gone = d.Beams.Any(b => b.Value is not { IsValid: true });
      if (!gone && Utilities.GetPlayerFromSteamId(id) is { IsValid: true } p && TrainingBang(p) is { } l && ReferenceEquals(l, d.Of) && ModeFor(p) == d.Mode) continue;
      foreach (var b in d.Beams) if (b.Value is { IsValid: true } beam) beam.Remove();
      _bangDrawn.Remove(id);
    }
    foreach (var (id, _) in _players)
    {
      if (_bangDrawn.ContainsKey(id) || Utilities.GetPlayerFromSteamId(id) is not { IsValid: true } p || TrainingBang(p) is not { } l) continue;
      var mode = ModeFor(p);
      if (mode == "hard" || l.Spray.Count == 0) continue;
      _bangDrawn[id] = DrawArea(l, mode);
    }
  }

  /// <summary>
  /// /adjust in the wallbang trainer (admins who may record): walls on, nothing judged, the trainer leaves you where you
  /// go. Spray the bot from wherever you like; /s keeps the last spray that hit it through the wall as the wallbang's
  /// recording (the manager keeps the old one: /undo). /adjust again or /c stops without changing anything.
  /// </summary>
  private void Adjust(CCSPlayerController p)
  {
    var s = State(p);
    if (s.Adjust != null) { s.Adjust = null; p.PrintToChat(Tag + "Adjusting stopped, nothing changed."); WallsTick(true); return; }
    if (TrainingBang(p) is not { } l) { p.PrintToChat(Tag + "\u0004/adjust\u0001 is for the wallbang trainer: \u0004/train wall\u0001 first."); return; }
    if (!MaySave(p)) { p.PrintToChat(Tag + "Only admins who may record can change a recording."); return; }
    s.Adjust = (l.Id, Server.CurrentTime);
    WallsTick(true);
    p.PrintToChat(Tag + $"Adjusting \u0004{Title(l)}\u0001: walls on, nothing counts. Stand where you like and spray the bot; \u0004/s\u0001 keeps your last spray that hit it, \u0004/adjust\u0001 stops.");
  }

  /// <summary>/s while adjusting: the last spray since /adjust that went through the wall into someone replaces the recording.</summary>
  private void SaveAdjust(CCSPlayerController p)
  {
    var s = State(p);
    if (s.Adjust is not { } a || TrainingBang(p) is not { } l || l.Id != a.Id) { s.Adjust = null; return; }
    var sprays = Sprays(s.Fired.Where(x => x.At >= a.From)).Where(sp => sp.Through.Any(b => b.Hit != null)).ToList();
    if (sprays.Count == 0) { p.PrintToChat(Tag + "None of your sprays since \u0004/adjust\u0001 went through the wall into the bot yet. Spray it, then \u0004/s\u0001."); return; }
    var last = sprays[^1];
    var sp = last with { Through = last.Through.Where(b => b.Hit != null).ToList() };
    var game = WallbangBody(p, sp, l.Name)["game"];
    var (steamId, id, title) = (p.SteamID, l.Id, Title(l));
    s.Adjust = null;
    WallsTick(true);
    Post("/api/trainer/lineup", JsonSerializer.Serialize(new Dictionary<string, object?> { ["id"] = id, ["game"] = game }), status => Server.NextFrame(() =>
    {
      if (Utilities.GetPlayerFromSteamId(steamId) is not { IsValid: true } who) return;
      if (status is < 200 or >= 300) { who.PrintToChat(Tag + (status == 404 ? $"{title} is not in the playbook any more." : "Could not reach CS2 Manager: the recording was not replaced.")); return; }
      State(who).Replaced = (id, title);
      State(who).ReplacedBang = true;
      who.PrintToChat(Tag + $"\u0004{title}\u0001 now uses that spray ({sp.Through.Count} through the wall into the bot). \u0004/undo\u0001 brings the old recording back.");
      Fetch(null);   // the old circle goes, the new one is drawn (BangTick: a new recording object)
    }));
  }

  /// <summary>
  /// The body that was hit in the recording (or a flash's bot to blind), as a bot of the other team (unarmed, frozen):
  /// asked for once, moved (respawned) when the next one's target is somewhere else. SweepTrainBots kicks it when it is not needed.
  /// </summary>
  private void BangBot(CCSPlayerController p, Lineup l)
  {
    var at = l.Target!;
    var mine = _placed.Where(kv => kv.Value.TrainFor == p.SteamID).OrderBy(kv => kv.Key).ToList();
    if (mine.Count == 0)
    {
      if (!_pendingBots.Any(b => b.TrainFor == p.SteamID))
        AddBot(p, new Placed { Pos = at, Yaw = l.TargetYaw, Crouch = l.TargetCrouch, Team = Enemy(p), TrainFor = p.SteamID, Bang = l.Type == "wallbang" });
      return;
    }
    var (id, spot) = mine[0];
    spot.Bang = l.Type == "wallbang";   // a flash's bot cannot die
    spot.Follows = false;
    if (spot.Pos.SequenceEqual(at) && spot.Crouch == l.TargetCrouch && spot.Yaw == l.TargetYaw) return;
    (spot.Pos, spot.Yaw, spot.Crouch, spot.Auto) = (at, l.TargetYaw, l.TargetCrouch, false);
    if (Utilities.GetPlayerFromUserid(id) is { IsValid: true } bot) RespawnLater(bot);
  }

  /// <summary>
  /// A spray is over: a hit when it killed the bot through the wall. A bot that lived gets its health back for the next
  /// spray. The circle and the bullets through it are only what chat says about a miss.
  /// </summary>
  private void JudgeBang(CCSPlayerController p, Lineup l, Spray sp)
  {
    var t = Trainee(p);
    var s = State(p);
    if (t == null) return;
    t.Throws++;
    var kill = s.BangKill is { } k && k.At >= sp.Shots[0].At - 0.05f ? k : ((float, bool)?)null;
    s.BangKill = null;
    var through = sp.Through;
    var inside = through.Count(b => InArea(l, b.Wall));
    if (kill is { Item2: true })
    {
      t.Hits++;
      if (t.Hits >= Need) { Next(p, t, $"\u0004Kill {t.Hits}/{Need}\u0001, wallbang done."); return; }
      p.PrintToChat(Tag + $"\u0004Kill\u0001 {t.Hits}/{Need} ({inside}/{through.Count} through the circle)");
    }
    else
    {
      t.Misses++;
      if (TrainMissResets) t.Hits = 0;
      p.PrintToChat(Tag + (kill != null ? "\u0002Miss\u0001: you killed it, but not through the wall. "
        : through.Count == 0 ? "\u0002Miss\u0001: nothing went through the wall. "
        : $"\u0002Miss\u0001: it lived ({inside}/{through.Count} through the circle). ") + $"{t.Hits}/{Need}");
      HealBangBot(p);
    }
    TrainerStatus(p);
    AddTimer(0.4f, () => { if (p.IsValid && Trainee(p) != null) GiveFor(p, l); });
  }

  /// <summary>The trainee's target bot back to full health (and armour) after a spray it lived through.</summary>
  private void HealBangBot(CCSPlayerController p)
  {
    foreach (var (id, spot) in _placed)
    {
      if (!spot.Bang || spot.TrainFor != p.SteamID || Utilities.GetPlayerFromUserid(id) is not { IsValid: true } b || AlivePawn(b) is not { } pawn) continue;
      pawn.Health = pawn.MaxHealth;
      Utilities.SetStateChanged(pawn, "CBaseEntity", "m_iHealth");
    }
  }

  /// <summary>
  /// The recorded area on the wall: its outline (green) and, on easy, a mark at each bullet (amber). Drawn in the wall's
  /// plane, a unit out from it.
  /// </summary>
  private static BangDrawn DrawArea(Lineup l, string mode)
  {
    var d = new BangDrawn(l, mode, new(), new());
    var (u, v, n) = Basis(l);
    // Everything on one plane at the bullets' mean depth, a little out from the wall: (a, b) along it.
    var depth = l.Spray.Average(q => Dot(n, q)) + 1.5f;
    float[] On(float a, float b) => new[] { u[0] * a + v[0] * b + n[0] * depth, u[1] * a + v[1] * b + n[1] * depth, u[2] * a + v[2] * b + n[2] * depth };
    var flat = l.Spray.Select(q => (a: Dot(u, q), b: Dot(v, q))).ToList();
    // The outline: the recorded bullets' outline grown by the margin (a ring of points round each, then their outline).
    var grown = Hull(Hull(flat).SelectMany(h => Enumerable.Range(0, 12).Select(i => (a: h.a + AreaMargin * MathF.Cos(i * MathF.PI / 6), b: h.b + AreaMargin * MathF.Sin(i * MathF.PI / 6)))).ToList());
    for (var i = 0; i < grown.Count; i++)
    {
      var (p1, p2) = (grown[i], grown[(i + 1) % grown.Count]);
      WallLine(d, On(p1.a, p1.b), On(p2.a, p2.b), AreaColor, 1f);
    }
    return d;
  }

  private static float[] Unit(float[] v)
  {
    var d = MathF.Sqrt(Dot(v, v));
    return d < 1e-4f ? v : new[] { v[0] / d, v[1] / d, v[2] / d };
  }

  /// <summary>The wall's normal and two directions along it: one level, one up it.</summary>
  private static (float[] U, float[] V, float[] N) Basis(Lineup l)
  {
    var n = l.Normal is { Length: 3 } nn && Dot(nn, nn) > 0.25f ? Unit(nn) : new[] { 1f, 0f, 0f };
    var u = new[] { -n[1], n[0], 0f };
    var ul = MathF.Sqrt(Dot(u, u));
    u = ul < 0.1f ? new[] { 1f, 0f, 0f } : new[] { u[0] / ul, u[1] / ul, 0f };
    var v = new[] { n[1] * u[2] - n[2] * u[1], n[2] * u[0] - n[0] * u[2], n[0] * u[1] - n[1] * u[0] };
    return (u, v, n);
  }

  /// <summary>
  /// Whether a wall point is in the drawn area: on the recorded wall (within 24 units of its plane) and inside the
  /// outline of the recorded bullets or at most AreaMargin outside it.
  /// </summary>
  private static bool InArea(Lineup l, float[] w)
  {
    if (l.Spray.Count == 0) return false;
    var (u, v, n) = Basis(l);
    if (l.Spray.Min(q => MathF.Abs(Dot(n, w) - Dot(n, q))) > 24f) return false;
    var hull = Hull(l.Spray.Select(q => (Dot(u, q), Dot(v, q))).ToList());
    var (a, b) = (Dot(u, w), Dot(v, w));
    static float Seg((float a, float b) p, (float a, float b) q, float a, float b)
    {
      var (dx, dy) = (q.a - p.a, q.b - p.b);
      var len2 = dx * dx + dy * dy;
      var k = len2 < 1e-6f ? 0f : Math.Clamp(((a - p.a) * dx + (b - p.b) * dy) / len2, 0f, 1f);
      var (ex, ey) = (p.a + dx * k - a, p.b + dy * k - b);
      return MathF.Sqrt(ex * ex + ey * ey);
    }
    if (hull.Count >= 3 && Enumerable.Range(0, hull.Count).All(i =>
    {
      var (p, q) = (hull[i], hull[(i + 1) % hull.Count]);
      return (q.a - p.a) * (b - p.b) - (q.b - p.b) * (a - p.a) >= 0;   // counterclockwise: left of every edge
    })) return true;
    return Enumerable.Range(0, hull.Count).Any(i => Seg(hull[i], hull[(i + 1) % hull.Count], a, b) <= AreaMargin);
  }

  /// <summary>Convex hull of points in the wall's plane (monotone chain).</summary>
  private static List<(float a, float b)> Hull(List<(float a, float b)> pts)
  {
    var p = pts.Distinct().OrderBy(x => x.a).ThenBy(x => x.b).ToList();
    if (p.Count < 3) return p;
    static float Cross((float a, float b) o, (float a, float b) a, (float a, float b) b) => (a.a - o.a) * (b.b - o.b) - (a.b - o.b) * (b.a - o.a);
    var h = new List<(float a, float b)>();
    foreach (var pass in new[] { p, Enumerable.Reverse(p).ToList() })
    {
      var start = h.Count;
      foreach (var x in pass)
      {
        while (h.Count >= start + 2 && Cross(h[^2], h[^1], x) <= 0) h.RemoveAt(h.Count - 1);
        h.Add(x);
      }
      h.RemoveAt(h.Count - 1);
    }
    return h;
  }

  private static void WallLine(BangDrawn d, float[] a, float[] b, Color color, float width)
  {
    if (Utilities.CreateEntityByName<CBeam>("beam") is not { IsValid: true } beam) return;
    beam.Render = color;
    beam.Width = beam.EndWidth = width;
    beam.Teleport(new Vector(a[0], a[1], a[2]), new QAngle(0, 0, 0), new Vector(0, 0, 0));
    (beam.EndPos.X, beam.EndPos.Y, beam.EndPos.Z) = (b[0], b[1], b[2]);
    beam.DispatchSpawn();
    d.Beams.Add(new CHandle<CBeam>(beam.EntityHandle.Raw));
    d.Indexes.Add((int)beam.Index);
  }
}
