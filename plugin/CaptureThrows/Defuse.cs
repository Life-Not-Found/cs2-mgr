using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Cvars;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>
/// Instant defuse (cs2m_instant_defuse, a server setting of every gamemode, off by default): once all Terrorists are dead
/// and a defuse would be done in time, it is done at once. CS2 works out when the defuse ends (m_flDefuseCountDown: 5 s
/// with a kit, 10 s without), so kits count, and a defuse that is too late stays a normal one. Looked at for as long as
/// someone defuses, so it also happens when the last Terrorist dies during the defuse. Not while a fire burns at the
/// bomb or a grenade that can hurt is in the air: that could still stop the defuse. As soon as it is gone it happens.
/// The idea and the countdown field: B3none's cs2-instadefuse.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private const float FireReach = 300f;   // a fire this close to the bomb can reach whoever defuses

  public FakeConVar<string> InstantDefuseCvar = new("cs2m_instant_defuse", "Instant defuse (1/0): with all Terrorists dead and enough time left, a defuse is done at once", "0");
  private bool InstantDefuse => InstantDefuseCvar.Value.Trim() is "1" or "true";

  private float _defuseSeen = -1;   // server time a defuse started; -1: nobody defuses
  private float _instantAt, _instantLeft;   // when a defuse was made instant, and the seconds the bomb still had

  private void LoadDefuse()
  {
    RegisterEventHandler<EventBombBegindefuse>((_, _) => { _defuseSeen = Server.CurrentTime; return HookResult.Continue; });
    RegisterEventHandler<EventBombDefused>((_, _) =>
    {
      _defuseSeen = -1;
      if (_instantAt > 0 && Server.CurrentTime - _instantAt < 0.5f) Server.PrintToChatAll(Tag + $"Instant defuse, \u0004{_instantLeft:0.0}\u0001 seconds left.");
      _instantAt = 0;
      return HookResult.Continue;
    });
    RegisterEventHandler<EventRoundStart>((_, _) => { _defuseSeen = -1; return HookResult.Continue; });
    RegisterListener<Listeners.OnMapEnd>(() => (_defuseSeen, _instantAt) = (-1, 0));
  }

  /// <summary>Every tick; does something only while someone defuses, 16 times a second.</summary>
  private void DefuseTick()
  {
    if (_defuseSeen < 0 || Server.TickCount % 4 != 0) return;
    var c4 = Utilities.FindAllEntitiesByDesignerName<CPlantedC4>("planted_c4").FirstOrDefault(b => b is { IsValid: true, BeingDefused: true, BombDefused: false, HasExploded: false });
    if (c4 == null)
    {
      // the event comes a moment before the bomb says so
      if (Server.CurrentTime - _defuseSeen > 0.5f) _defuseSeen = -1;
      return;
    }
    var (now, done, blow) = (Server.CurrentTime, c4.DefuseCountDown, c4.C4Blow);
    if (!InstantDefuse || done <= now + 0.05f || done >= blow || !TerroristsOut() || DefuseInDanger(c4)) return;
    c4.DefuseCountDown = now;
    Utilities.SetStateChanged(c4, "CPlantedC4", "m_flDefuseCountDown");
    (_instantAt, _instantLeft) = (now, blow - now);
  }

  /// <summary>Nobody left who could stop the defuse: every Terrorist is dead, and stays dead.</summary>
  private static bool TerroristsOut()
  {
    var ts = Utilities.GetPlayers().Where(p => p is { IsValid: true, IsHLTV: false, Team: CsTeam.Terrorist }).ToList();
    return ts.Count == 0 || (!ts.Any(p => p.PawnIsAlive) && CvarNumber("mp_respawn_on_death_t") is not > 0);
  }

  private static bool DefuseInDanger(CPlantedC4 c4) =>
    Utilities.FindAllEntitiesByDesignerName<CBaseEntity>("hegrenade_projectile").Any(e => e.IsValid)
    || Utilities.FindAllEntitiesByDesignerName<CBaseEntity>("molotov_projectile").Any(e => e.IsValid)
    || (c4.AbsOrigin is { } at && Utilities.FindAllEntitiesByDesignerName<CBaseEntity>("inferno").Any(e => e.IsValid && e.AbsOrigin is { } f
      && JumpTrack.Flat(Xyz(f), Xyz(at)) <= FireReach && MathF.Abs(f.Z - at.Z) <= 128));
}
