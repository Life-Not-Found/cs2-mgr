using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Timers;
using CounterStrikeSharp.API.Modules.Utils;
using Timer = CounterStrikeSharp.API.Modules.Timers.Timer;

namespace CaptureThrows;

/// <summary>
/// /bomb a|b: a planted bomb at the centre of that bomb site (the player resource's m_bombsiteCenterA/B, dropped to the
/// floor), made like retake plugins do (planted_c4, BombTicking, game rules BombPlanted, bomb_planted event). BombView.cs
/// shows its damage (CS2's baked numbers); CS2's own health bar and cl_bake_bomb_damage_debug 1 (A) / 2 (B) show it too.
/// It waits: its blow time is kept an hour ahead. /bomb off (or /bomb with one
/// planted) removes it. One at a time; /bomb b with A planted moves it. The client setting cannot be set by the server
/// (CS2 refuses client cvars without FCVAR_SERVER_CAN_EXECUTE: "missing required FCVAR flag"), so chat says what to type.
/// /explode sets it off: the god mode of the player who typed it is off for BlastSeconds (Rules.cs GodFor), so the blast
/// does its real damage to them, then back as it was; everyone else keeps theirs. Each player it hurt is told how much
/// (player_hurt with weapon planted_c4).
/// Switch: cs2m_cmd_rethrow, like /rethrow.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private const float BombHold = 3600f;   // seconds the blow time is kept ahead
  private uint? _bomb;   // entity index of the bomb /bomb planted
  private Timer? _bombHold;
  private int _bombUnsent = -1;   // the exploding bomb's entity: sent to nobody
  private const float BlastSeconds = 5f;   // god mode stays off this long after /explode
  private float _blastUntil;   // server time the last /explode's blast is over
  private ulong _blastFor;   // SteamID of whoever typed /explode: their god mode is off until _blastUntil (Rules.cs GodFor); 0 = nobody's
  private bool Blasting => Server.CurrentTime < _blastUntil;
  private bool BlastingFor(CCSPlayerController p) => Blasting && _blastFor != 0 && !p.IsBot && p.SteamID == _blastFor;
  private readonly Dictionary<int, int> _blastHp = new();   // health by slot as the blast went off: the log's "lost"

  private void LoadBomb()
  {
    AddCommand("css_bomb", "/bomb a or b: a planted bomb on that site that never explodes (health bar shows its damage); /bomb off removes it", (p, i) => Cmd(p, i, () => BombCmd(p!, Arg(i))));
    AddCommand("css_explode", "/explode: the bomb /bomb planted goes off; your god mode is off for 5 s", (p, i) => Cmd(p, i, () =>
    {
      var god = GodOutsideBlast(p!);
      p!.PrintToChat(Tag + (ExplodeBomb(p) ?? (god ? $"Bomb going off: your god mode is off for {BlastSeconds:0} s." : "Bomb going off.")));
    }));
    RegisterListener<Listeners.OnMapEnd>(() => { _bomb = null; _bombHold?.Kill(); _bombHold = null; _blastUntil = 0; _blastFor = 0; _bombUnsent = -1; });
    RegisterListener<Listeners.CheckTransmit>(infos =>
    {
      if (_bombUnsent < 0) return;
      foreach (var (info, _) in infos) info.TransmitEntities.Remove(_bombUnsent);
    });
    RegisterEventHandler<EventPlayerHurt>((e, _) =>
    {
      if (Blasting && e.Userid is { IsValid: true } h && h.PlayerPawn.Value is { IsValid: true } hp && hp.AbsOrigin is { } at)
      {
        var predicted = _grid?.Map == Server.MapName && OurBomb()?.AbsOrigin is { } c4 ? _grid.Felt(SiteOf(_grid, c4), at, hp.EyeAngles, IsDucked(hp)) : null;
        var (before, msg) = (_blastHp.GetValueOrDefault(h.Slot), $"[CaptureThrows] bomb hurt slot {h.Slot} weapon {e.Weapon} at {at.X:0} {at.Y:0} {at.Z:0} health {e.DmgHealth} armor {e.DmgArmor} eyes {hp.EyeAngles.X:0.0} {hp.EyeAngles.Y:0.0} crouched {IsDucked(hp)} predicted {predicted?.ToString() ?? "-"} move {hp.MoveType} column {(OurBomb()?.AbsOrigin is { } c4b ? Column(SiteOf(_grid!, c4b), at) : "")}");
        Server.NextFrame(() => Console.WriteLine(msg + (hp.IsValid ? $" lost {before - hp.Health} of {before}" : "")));
      }
      if (Blasting && e.Weapon == "planted_c4" && e.Userid is { IsValid: true, IsBot: false } v)
        v.PrintToChat(Tag + $"The bomb did \u0004{e.DmgHealth}\u0001 damage to you" + (e.DmgArmor > 0 ? $" ({e.DmgArmor} to armor)" : "") + (e.Health > 0 ? $", {e.Health} health left." : ": dead."));
      return HookResult.Continue;
    });
    // Test from the server console: css_cs2m_bomb a|b|off, then the bomb's state.
    AddCommand("css_cs2m_bomb", "Test: plant a bomb that never explodes on a or b, or off (server console)", (p, i) =>
    {
      if (p != null) return;
      var a = i.ArgCount > 1 ? i.GetArg(1).ToLowerInvariant() : "";
      if (a == "sites")
      {
        var res = Utilities.FindAllEntitiesByDesignerName<CCSPlayerResource>("cs_player_manager").FirstOrDefault();
        Console.WriteLine($"[CaptureThrows] bomb sites: resource A {res?.BombsiteCenterA} B {res?.BombsiteCenterB}");
        foreach (var t in Utilities.FindAllEntitiesByDesignerName<CBombTarget>("func_bomb_target"))
          Console.WriteLine($"[CaptureThrows] bomb target {t.Index} B {t.IsBombSiteB} designation {t.BombSiteDesignation} at {t.AbsOrigin} mins {t.Collision?.Mins} maxs {t.Collision?.Maxs}");
        return;
      }
      // css_cs2m_bomb hp N [armor]: every bot's health N (and armor), so the blast's full damage shows in the log (health lost, not the event's byte)
      if (a == "hp" && i.ArgCount > 2 && int.TryParse(i.GetArg(2), out var hp))
      {
        var armor = i.ArgCount > 3 && int.TryParse(i.GetArg(3), out var ar) ? ar : 0;
        foreach (var bot in Utilities.GetPlayers().Where(x => x.IsValid && x.IsBot))
          if (bot.PlayerPawn.Value is { IsValid: true } pw)
          {
            if (armor > 0) bot.GiveNamedItem("item_assaultsuit");
            pw.MaxHealth = hp; pw.Health = hp; pw.ArmorValue = armor;
            Utilities.SetStateChanged(pw, "CBaseEntity", "m_iHealth");
            Utilities.SetStateChanged(pw, "CCSPlayerPawn", "m_ArmorValue");
          }
        return;
      }
      // css_cs2m_bomb at a|b x y z: the bomb of that site at x y z (dropped to the floor)
      if (a == "at" && i.ArgCount > 5)
      {
        var f = Enumerable.Range(3, 3).Select(k => float.Parse(i.GetArg(k), System.Globalization.CultureInfo.InvariantCulture)).ToArray();
        Console.WriteLine("[CaptureThrows] bomb: " + (PlantBomb(i.GetArg(2) == "b", null, new Vector(f[0], f[1], f[2])) ?? "planted"));
        if (OurBomb() is { } at) Console.WriteLine($"[CaptureThrows] bomb at {at.AbsOrigin}");
        return;
      }
      // css_cs2m_bomb floor: how far over the visible floor the damage grid's points are (every 7th point of the map)
      if (a == "floor")
      {
        if (_grid?.Map != Server.MapName) { FetchGrid(); Console.WriteLine("[CaptureThrows] bomb floor: fetching the grid, run it again"); return; }
        var hist = new SortedDictionary<int, int>();
        var none = 0;
        for (var k = 0; k < _grid.Points.Length / 3; k += 7)
        {
          float x = _grid.Points[k * 3], y = _grid.Points[k * 3 + 1], z = _grid.Points[k * 3 + 2];
          var t = Trace.TraceEndShape(new Vector(x, y, z + 1), new Vector(x, y, z - 40), null!, ShotWorld());
          if (!t.DidHit() || t.Fraction <= 0) { none++; continue; }
          var off = (int)Math.Round(z - t.EndPos.Z);
          hist[off] = hist.GetValueOrDefault(off) + 1;
        }
        Console.WriteLine($"[CaptureThrows] bomb floor: none {none}, over the floor by: " + string.Join(" ", hist.Select(h => $"{h.Key}:{h.Value}")));
        return;
      }
      // css_cs2m_bomb blow N: the planted bomb goes off in N seconds, as a real one would (for the instant defuse)
      if (a == "blow" && i.ArgCount > 2 && float.TryParse(i.GetArg(2), System.Globalization.CultureInfo.InvariantCulture, out var secs) && OurBomb() is { } tick)
      {
        _bombHold?.Kill(); _bombHold = null;
        tick.C4Blow = Server.CurrentTime + secs;
        Utilities.SetStateChanged(tick, "CPlantedC4", "m_flC4Blow");
        return;
      }
      // css_cs2m_bomb watch: says when a defuse of the bomb begins and how it ends, 60 s at most
      if (a == "watch" && OurBomb() is { } dc)
      {
        var from = Server.CurrentTime;
        var began = false;
        Timer? watch = null;
        watch = AddTimer(0.03f, () =>
        {
          var t = Server.CurrentTime - from;
          if (dc.IsValid && dc.BeingDefused && !began) { began = true; Console.WriteLine($"[CaptureThrows] bomb defuse: began after {t:0.0} s, {dc.DefuseCountDown - Server.CurrentTime:0.0} s to go, blows in {dc.C4Blow - Server.CurrentTime:0.0} s"); }
          if (dc.IsValid && !dc.BombDefused && !dc.HasExploded && t <= 60) return;
          Console.WriteLine($"[CaptureThrows] bomb defuse: {(!dc.IsValid ? "gone" : dc.BombDefused ? "defused" : dc.HasExploded ? "exploded" : "neither")} at {t:0.0} s");
          watch?.Kill();
        }, TimerFlags.REPEAT | TimerFlags.STOP_ON_MAPCHANGE);
        return;
      }
      if (a == "explode")
      {
        // css_cs2m_bomb explode [slot]: as if that player typed /explode (their god mode off for the blast)
        var by = i.ArgCount > 2 && int.TryParse(i.GetArg(2), out var slot) ? Utilities.GetPlayerFromSlot(slot) : null;
        Console.WriteLine("[CaptureThrows] bomb: " + (ExplodeBomb(by is { IsValid: true } ? by : null) ?? "going off"));
        return;
      }
      if (a == "arrows") { ArrowsTest(Enumerable.Range(2, Math.Max(0, i.ArgCount - 2)).Select(k => i.GetArg(k).ToLowerInvariant()).ToArray()); return; }
      // css_cs2m_bomb float slot on|off: noclip (holds a player in the air), or walking again
      if (a == "float" && i.ArgCount > 3 && Utilities.GetPlayerFromSlot(int.Parse(i.GetArg(2))) is { IsValid: true } fl && AlivePawn(fl) is { } fp)
      {
        SetMove(fp, i.GetArg(3) == "on" ? MoveType_t.MOVETYPE_NOCLIP : MoveType_t.MOVETYPE_WALK);
        Console.WriteLine($"[CaptureThrows] bomb float: slot {fl.Slot} {fp.MoveType}");
        return;
      }
      // css_cs2m_bomb face slot x y z pitch yaw: puts a player (bots and people) there, looking that way
      if (a == "face" && i.ArgCount > 7 && Utilities.GetPlayerFromSlot(int.Parse(i.GetArg(2))) is { IsValid: true } who && AlivePawn(who) is { } wp)
      {
        var f = Enumerable.Range(3, 5).Select(k => float.Parse(i.GetArg(k), System.Globalization.CultureInfo.InvariantCulture)).ToArray();
        wp.Teleport(new Vector(f[0], f[1], f[2]), new QAngle(f[3], f[4], 0), new Vector(0, 0, 0));
        Console.WriteLine($"[CaptureThrows] bomb face: slot {who.Slot} at {f[0]} {f[1]} {f[2]} looking {f[3]} {f[4]}");
        return;
      }
      Console.WriteLine("[CaptureThrows] bomb: " + (a == "off" ? (RemoveBomb() ? "removed" : "none") : PlantBomb(a == "b", null) ?? "planted"));
      if (a != "off") FetchGrid(() => Console.WriteLine($"[CaptureThrows] bomb damage data: {(_grid?.Map == Server.MapName ? $"{_grid.Points.Length / 3} points, {_grid.Sites.Count} sites" : "none")}"));
      if (OurBomb() is { } b)
        Console.WriteLine($"[CaptureThrows] bomb at {b.AbsOrigin} site {b.BombSite} ticking {b.BombTicking} blows in {b.C4Blow - Server.CurrentTime:0} s exploded {b.HasExploded} rules planted {(Rules() && _rules!.BombPlanted)}");
    });
  }

  /// <summary>Test: the grid points in the 10-unit column at these feet, low to high, as z:side-on damage.</summary>
  private string Column(int site, Vector feet)
  {
    if (_grid?.Map != Server.MapName || !_grid.Cols.TryGetValue(((int)Math.Floor(feet.X / 10), (int)Math.Floor(feet.Y / 10)), out var list)) return "none";
    return string.Join(" ", list.OrderBy(i => _grid.Points[i * 3 + 2]).Select(i => $"{_grid.Points[i * 3]},{_grid.Points[i * 3 + 1]},{_grid.Points[i * 3 + 2]}:{_grid.Damage[site][i]}"));
  }

  private CPlantedC4? OurBomb() => _bomb is { } i && Utilities.GetEntityFromIndex<CPlantedC4>((int)i) is { IsValid: true } c && c.DesignerName == "planted_c4" ? c : null;

  private void BombCmd(CCSPlayerController p, string arg)
  {
    var a = arg.Trim().ToLowerInvariant();
    if (a is "off" or "clear" or "remove" || (a == "" && OurBomb() != null)) { p.PrintToChat(Tag + (RemoveBomb() ? "Bomb removed." : "No bomb planted.")); return; }
    if (a is not ("a" or "b")) { p.PrintToChat(Tag + "\u0004/bomb a\u0001 or \u0004/bomb b\u0001: a bomb planted on that site that never explodes; \u0004/bomb off\u0001 removes it."); return; }
    var siteB = a == "b";
    if (PlantBomb(siteB, p) is { } why) { p.PrintToChat(Tag + why); return; }
    FetchGrid(() =>
    {
      if (!p.IsValid) return;
      p.PrintToChat(Tag + $"Bomb planted on {a.ToUpperInvariant()} (it waits for \u0004/explode\u0001): the middle of your screen shows its damage where you stand. "
        + BombViewNote() + " \u0004/bomb off\u0001 removes it.");
    });
  }

  /// <summary>Plants the bomb on site A or B; null when done, else why not.</summary>
  private string? PlantBomb(bool siteB, CCSPlayerController? by, Vector? spot = null)
  {
    if ((spot ?? SiteCenter(siteB)) is not { } c) return $"This map has no bomb site {(siteB ? "B" : "A")}.";
    var at = GroundAt(c.X, c.Y, c.Z + 64, 800) ?? new[] { c.X, c.Y, c.Z };
    RemoveBomb();
    _bombUnsent = -1;
    var bomb = Utilities.CreateEntityByName<CPlantedC4>("planted_c4");
    if (bomb == null) return "Could not make a bomb.";
    bomb.Teleport(new Vector(at[0], at[1], at[2]), new QAngle(0, 0, 0), new Vector(0, 0, 0));
    bomb.BombSite = siteB ? 1 : 0;
    bomb.HasExploded = false;
    bomb.BombDefused = false;
    bomb.BombTicking = true;
    bomb.CannotBeDefused = false;
    bomb.DispatchSpawn();
    _bomb = bomb.Index;
    HoldBomb();
    if (Rules()) { _rules!.BombPlanted = true; _rules.BombDefused = false; }
    var e = new EventBombPlanted(true) { Site = SiteEntity(siteB) };
    if (by != null) e.Userid = by;
    e.FireEvent(true);   // to server plugins only: on a client it starts the music kit's bomb-planted music, one more every /bomb
    _bombHold?.Kill();
    _bombHold = AddTimer(30f, HoldBomb, TimerFlags.REPEAT | TimerFlags.STOP_ON_MAPCHANGE);
    return null;
  }

  /// <summary>Keeps the planted bomb's blow time an hour ahead, so it never goes off.</summary>
  private void HoldBomb()
  {
    if (OurBomb() is not { } b) { _bombHold?.Kill(); _bombHold = null; return; }
    if (b.C4Blow - Server.CurrentTime > BombHold / 2) return;
    b.C4Blow = Server.CurrentTime + BombHold;
    Utilities.SetStateChanged(b, "CPlantedC4", "m_flC4Blow");
  }

  /// <summary>Sets the bomb off at once, with by's god mode off for BlastSeconds (none from the console); null when done, else why not.</summary>
  private string? ExplodeBomb(CCSPlayerController? by)
  {
    if (OurBomb() is not { } b || b.HasExploded) return "No bomb planted: \u0004/bomb a\u0001 or \u0004/bomb b\u0001 first.";
    _bombHold?.Kill(); _bombHold = null;
    _blastUntil = Server.CurrentTime + BlastSeconds;
    _blastFor = by?.SteamID ?? 0;
    _blastHp.Clear();
    foreach (var p in Utilities.GetPlayers())
    {
      if (!p.IsValid) continue;
      ApplyRules(p, false);
      if (p.PlayerPawn.Value is { IsValid: true } pw) _blastHp[p.Slot] = pw.Health;
    }   // by's god off now, not at the next half second
    // Players are no longer sent the bomb: a client that sees under 10 s left plays the music kit's ten-second warning
    // (client-side, m_bTenSecWarning), one more on top every /explode. The blast, its damage and effects are the server's.
    _bombUnsent = (int)b.Index;
    b.C4Blow = Server.CurrentTime;
    Utilities.SetStateChanged(b, "CPlantedC4", "m_flC4Blow");
    AddTimer(BlastSeconds + 0.05f, () =>
    {
      _bomb = null;
      _bombUnsent = -1;
      foreach (var p in Utilities.GetPlayers())
      {
        if (!p.IsValid) continue;
        ApplyRules(p, false);
        if (by == null || p != by || !GodFor(p)) continue;
        // God mode keeps you at full health: back to it, as if the blast had not happened.
        if (AlivePawn(p) is { } pw && pw.Health < pw.MaxHealth)
        {
          pw.Health = pw.MaxHealth;
          Utilities.SetStateChanged(pw, "CBaseEntity", "m_iHealth");
        }
        p.PrintToChat(Tag + "Your god mode is back on, and your health with it.");
      }
    }, TimerFlags.STOP_ON_MAPCHANGE);
    return null;
  }

  private bool RemoveBomb()
  {
    _bombHold?.Kill(); _bombHold = null;
    var had = OurBomb() != null;   // "removed" only for the one /bomb planted; any other planted bomb goes too
    foreach (var c4 in Utilities.FindAllEntitiesByDesignerName<CPlantedC4>("planted_c4"))
      if (c4.IsValid) c4.Remove();
    _bomb = null;
    if (Rules()) _rules!.BombPlanted = false;
    return had;
  }

  /// <summary>The middle of bomb site A or B: the game's own (player resource; all zero on de_inferno with nobody on), else the site's trigger box.</summary>
  private static Vector? SiteCenter(bool siteB)
  {
    var res = Utilities.FindAllEntitiesByDesignerName<CCSPlayerResource>("cs_player_manager").FirstOrDefault();
    if (res != null)
    {
      var v = siteB ? res.BombsiteCenterB : res.BombsiteCenterA;
      if (v.X != 0 || v.Y != 0 || v.Z != 0) return new Vector(v.X, v.Y, v.Z);
    }
    foreach (var t in Utilities.FindAllEntitiesByDesignerName<CBombTarget>("func_bomb_target"))
    {
      if (IsSiteB(t) != siteB || t.Collision == null || t.AbsOrigin == null) continue;
      var (mn, mx, o) = (t.Collision.Mins, t.Collision.Maxs, t.AbsOrigin);
      return new Vector(o.X + (mn.X + mx.X) / 2, o.Y + (mn.Y + mx.Y) / 2, o.Z + mn.Z);
    }
    return null;
  }

  private static int SiteEntity(bool siteB) =>
    Utilities.FindAllEntitiesByDesignerName<CBombTarget>("func_bomb_target").FirstOrDefault(t => IsSiteB(t) == siteB) is { } t ? (int)t.Index : -1;

  /// <summary>de_inferno has m_bIsBombSiteB false on both sites; m_nBombSiteDesignation is 0 for A, 1 for B.</summary>
  private static bool IsSiteB(CBombTarget t) => t.BombSiteDesignation == 1 || t.IsBombSiteB;
}
