using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Timers;
using CounterStrikeSharp.API.Modules.Utils;
using Timer = CounterStrikeSharp.API.Modules.Timers.Timer;

namespace CaptureThrows;

/// <summary>
/// /bomb a|b: a planted bomb at the centre of that bomb site (the player resource's m_bombsiteCenterA/B, dropped to the
/// floor), made like retake plugins do (planted_c4, BombTicking, game rules BombPlanted, bomb_planted event), so CS2 shows
/// what it would do: the health bar's expected bomb damage and, with the client's own cl_bake_bomb_damage_debug 1 (A) or
/// 2 (B), the damage area. It never explodes: its blow time is kept an hour ahead. /bomb off (or /bomb with one
/// planted) removes it. One at a time; /bomb b with A planted moves it. The client setting cannot be set by the server
/// (CS2 refuses client cvars without FCVAR_SERVER_CAN_EXECUTE: "missing required FCVAR flag"), so chat says what to type.
/// Switch: cs2m_cmd_rethrow, like /rethrow.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private const float BombHold = 3600f;   // seconds the blow time is kept ahead
  private uint? _bomb;   // entity index of the bomb /bomb planted
  private Timer? _bombHold;

  private void LoadBomb()
  {
    AddCommand("css_bomb", "/bomb a or b: a planted bomb on that site that never explodes (health bar shows its damage); /bomb off removes it", (p, i) => Cmd(p, i, () => BombCmd(p!, Arg(i))));
    RegisterListener<Listeners.OnMapEnd>(() => { _bomb = null; _bombHold?.Kill(); _bombHold = null; });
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
      Console.WriteLine("[CaptureThrows] bomb: " + (a == "off" ? (RemoveBomb() ? "removed" : "none") : PlantBomb(a == "b", null) ?? "planted"));
      if (OurBomb() is { } b)
        Console.WriteLine($"[CaptureThrows] bomb at {b.AbsOrigin} site {b.BombSite} ticking {b.BombTicking} blows in {b.C4Blow - Server.CurrentTime:0} s exploded {b.HasExploded} rules planted {(Rules() && _rules!.BombPlanted)}");
    });
  }

  private CPlantedC4? OurBomb() => _bomb is { } i && Utilities.GetEntityFromIndex<CPlantedC4>((int)i) is { IsValid: true } c && c.DesignerName == "planted_c4" ? c : null;

  private void BombCmd(CCSPlayerController p, string arg)
  {
    var a = arg.Trim().ToLowerInvariant();
    if (a is "off" or "clear" or "remove" || (a == "" && OurBomb() != null)) { p.PrintToChat(Tag + (RemoveBomb() ? "Bomb removed. \u0004cl_bake_bomb_damage_debug 0\u0001 hides the damage area." : "No bomb planted.")); return; }
    if (a is not ("a" or "b")) { p.PrintToChat(Tag + "\u0004/bomb a\u0001 or \u0004/bomb b\u0001: a bomb planted on that site that never explodes; \u0004/bomb off\u0001 removes it."); return; }
    var siteB = a == "b";
    if (PlantBomb(siteB, p) is { } why) { p.PrintToChat(Tag + why); return; }
    var n = siteB ? 2 : 1;
    p.PrintToChat(Tag + $"Bomb planted on {a.ToUpperInvariant()} (it won't explode): your health bar shows what it would do to you. "
      + $"Damage area: \u0004cl_bake_bomb_damage_debug {n}\u0001 in your console. \u0004/bomb off\u0001 removes it.");
  }

  /// <summary>Plants the bomb on site A or B; null when done, else why not.</summary>
  private string? PlantBomb(bool siteB, CCSPlayerController? by)
  {
    if (SiteCenter(siteB) is not { } c) return $"This map has no bomb site {(siteB ? "B" : "A")}.";
    var at = GroundAt(c.X, c.Y, c.Z + 64, 800) ?? new[] { c.X, c.Y, c.Z };
    RemoveBomb();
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
    e.FireEvent(false);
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
