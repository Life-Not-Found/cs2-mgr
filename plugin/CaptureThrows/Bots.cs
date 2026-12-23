using System.Globalization;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Cvars;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>
/// What a /bot bot holds (the weapon in the hand of whoever placed it) and a /boost bot (its side's rifle), and the gamemode settings for killing it: whether it
/// can die (cs2m_bot_killable, whatever god mode says) and how long until it is back on its spot (cs2m_bot_respawn).
/// The trainer's bots are unarmed and never take damage, except the wallbang trainer's target (killed through the wall = a hit).
/// </summary>
public partial class CaptureThrowsPlugin
{
  public FakeConVar<string> BotKillableCvar = new("cs2m_bot_killable", "1 = /bot and /boost bots take damage and come back on their spot, 0 = they cannot die", "0");
  public FakeConVar<string> BotRespawnCvar = new("cs2m_bot_respawn", "Seconds until a killed /bot or /boost bot is back on its spot", "1");

  private bool BotsKillable => CvarInt(BotKillableCvar, 0) != 0;
  /// <summary>/bot and /boost bots: the gamemode says. The wallbang trainer's target: yes, except while its trainee adjusts. Other trainer bots: never.</summary>
  private bool Killable(Placed spot) => spot.TrainFor == 0 ? BotsKillable
    : spot.Bang && !(_players.TryGetValue(spot.TrainFor, out var s) && s.Adjust != null);
  private float BotRespawn => float.TryParse(BotRespawnCvar.Value.Trim().Trim('"'), NumberStyles.Float, CultureInfo.InvariantCulture, out var s) ? Math.Clamp(s, 0f, 120f) : 1f;

  /// <summary>
  /// Every tick: placed bots keep looking the way they were placed. CS2's bot AI turns a bot to whoever it sees or hears
  /// (a flash's bot to blind watched the thrower instead of its corner), so its enemies are ignored, looking around is
  /// held off and where it looks is pinned straight ahead at the placed yaw.
  /// </summary>
  private void HoldGaze()
  {
    var now = Server.CurrentTime;
    foreach (var (id, spot) in _placed)
    {
      if (spot.Parked || Utilities.GetPlayerFromUserid(id) is not { IsValid: true, IsBot: true } b || AlivePawn(b) is not { } pawn) continue;
      CCSBot? bot;
      try { bot = pawn.Bot; } catch { continue; }
      if (bot == null || bot.Handle == IntPtr.Zero) continue;
      bot.IgnoreEnemiesTimer.Duration = 1;
      bot.IgnoreEnemiesTimer.Timestamp = now + 1;
      bot.InhibitLookAroundTimestamp = now + 1;
      bot.LookYaw = spot.Yaw;
      bot.LookPitch = 0;
      bot.LookYawVel = 0;
      bot.LookPitchVel = 0;
      var o = pawn.AbsOrigin!;
      var r = spot.Yaw * MathF.PI / 180;
      var at = bot.LookAtSpot;
      (at.X, at.Y, at.Z) = (o.X + MathF.Cos(r) * 500, o.Y + MathF.Sin(r) * 500, o.Z + pawn.ViewOffset.Z);
    }
  }

  private void LoadBots()
  {
    RegisterEventHandler<EventPlayerDeath>((e, _) =>
    {
      if (e.Userid is not { IsValid: true, IsBot: true, UserId: { } id } b || !_placed.TryGetValue(id, out var spot)) return HookResult.Continue;
      // Its gun would stay on the ground, one more with every kill.
      var guns = spot.Guns.ToList();
      spot.Guns.Clear();
      AddTimer(0.1f, () =>
      {
        foreach (var g in guns)
          if (new CHandle<CBasePlayerWeapon>(g).Value is { IsValid: true } w && !w.OwnerEntity.IsValid) w.Remove();
      }, CounterStrikeSharp.API.Modules.Timers.TimerFlags.STOP_ON_MAPCHANGE);
      spot.BackAt = Server.CurrentTime + BotRespawn;
      void Back() { if (b.IsValid && _placed.ContainsKey(id) && (spot.Parked || AlivePawn(b) == null)) b.Respawn(); }
      if (BotRespawn < 0.02f) Server.NextFrame(Back);   // 0: at once
      else AddTimer(BotRespawn, Back, CounterStrikeSharp.API.Modules.Timers.TimerFlags.STOP_ON_MAPCHANGE);
      return HookResult.Continue;
    });
  }

  /// <summary>
  /// The gamemode can respawn a killed bot by itself (Practice does) before cs2m_bot_respawn is over: it then waits under
  /// the map, frozen, until the timer respawns it onto its spot.
  /// </summary>
  private static bool Park(CCSPlayerPawn pawn, Placed spot)
  {
    spot.Parked = Server.CurrentTime < spot.BackAt;
    if (!spot.Parked) return false;
    pawn.Teleport(new Vector(spot.Pos[0], spot.Pos[1], spot.Pos[2] - 3000), null, new Vector(0, 0, 0));
    SetMove(pawn, MoveType_t.MOVETYPE_OBSOLETE);
    return true;
  }

  private static string SideRifle(CsTeam team) => team == CsTeam.CounterTerrorist ? "weapon_m4a1" : "weapon_ak47";

  /// <summary>
  /// The item name of the weapon in the player's hand. Some share an entity name with the one they replace in the loadout
  /// (the M4A1-S is a weapon_m4a1): their item number tells. The bomb is not given away: a knife instead.
  /// </summary>
  private static string WeaponInHand(CCSPlayerPawn pawn)
  {
    if (pawn.WeaponServices?.ActiveWeapon.Value is not { IsValid: true } w) return "weapon_knife";
    return w.AttributeManager.Item.ItemDefinitionIndex switch
    {
      60 => "weapon_m4a1_silencer", 61 => "weapon_usp_silencer", 63 => "weapon_cz75a", 64 => "weapon_revolver", 23 => "weapon_mp5sd",
      _ => w.DesignerName is "weapon_c4" or "" || w.DesignerName.Contains("knife") || w.DesignerName.Contains("bayonet") ? "weapon_knife" : w.DesignerName,
    };
  }

  /// <summary>Only that weapon, so it is the one in its hand. No money: bots buy their own (seen on a real server, with buy anywhere).</summary>
  private void ArmBot(CCSPlayerController b, Placed spot)
  {
    spot.Rearms = 0;
    if (b.InGameMoneyServices is { } m) m.Account = 0;
    b.GiveNamedItem(spot.Weapon);
    HoldFire(b);
    AddTimer(0.15f, () => { if (b.IsValid && !spot.Parked && AlivePawn(b) is { } pawn) KeepWeapon(b, pawn, spot); });
  }

  /// <summary>Takes away what else it got (the spawn pistol comes after RemoveWeapons) and gives its weapon again.</summary>
  private void KeepWeapon(CCSPlayerController b, CCSPlayerPawn pawn, Placed spot)
  {
    if (pawn.WeaponServices is not { } ws) return;
    if ((ws.MyWeapons.Count != 1 || WeaponInHand(pawn) != spot.Weapon) && spot.Rearms++ < 5)
    {
      b.RemoveWeapons();
      b.GiveNamedItem(spot.Weapon);
      AddTimer(0.05f, () => { if (b.IsValid) HoldFire(b); });
    }
    spot.Guns = ws.MyWeapons.Where(h => h.IsValid).Select(h => h.Raw).ToList();
  }
}
