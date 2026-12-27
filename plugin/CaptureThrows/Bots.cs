using System.Globalization;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Cvars;
using CounterStrikeSharp.API.Modules.Memory;
using CounterStrikeSharp.API.Modules.Memory.DynamicFunctions;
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
  /// Every tick: placed bots keep looking the way they were placed (not boost bots: they turn to the player). CS2's bot AI turns a bot to whoever it sees or hears
  /// (a flash's bot to blind watched the thrower instead of its corner), so its enemies are ignored, looking around is
  /// held off and where it looks is pinned straight ahead at the placed yaw.
  /// </summary>
  private void HoldGaze()
  {
    var now = Server.CurrentTime;
    _gaze.Clear();
    if (_placed.Count > 0) GazeHook();
    foreach (var (id, spot) in _placed)
    {
      if (spot.Parked || spot.Follows || Utilities.GetPlayerFromUserid(id) is not { IsValid: true, IsBot: true } b || AlivePawn(b) is not { } pawn) continue;
      _gaze[pawn.Handle] = spot.Yaw;
      SetEyes(pawn, spot.Yaw);
      SetBody(pawn, spot.Yaw);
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

  /// <summary>
  /// Every tick: Expert bots do not wait between shots. CS2's bots pause about 0.4 s after each one on anything but a close
  /// enemy, whatever their skill, which made even the best ones harmless (measured: twice the kills without it).
  /// </summary>
  private void KeepFiring()
  {
    var now = Server.CurrentTime;
    foreach (var b in Bots().Where(b => b.PawnBotDifficulty == 3 && !_placed.ContainsKey(b.UserId ?? -1)))
    {
      if (AlivePawn(b) is not { } pawn) continue;
      CCSBot? bot;
      try { bot = pawn.Bot; } catch { continue; }
      if (bot != null && bot.Handle != IntPtr.Zero && bot.IsEnemyVisible && bot.FireWeaponTimestamp > now) bot.FireWeaponTimestamp = now;
    }
  }

  // The AI still turned them (0.77.1 alone did not do it): their eye angles are also set after each of their commands
  // (PostThink), from this map of pawn -> placed yaw, refilled every tick; and after the entities' think the eyes and the
  // body (its rotation swung toward the player while the eyes held: seen with css_cs2m_gaze) are put back.
  private readonly Dictionary<nint, float> _gaze = new();
  private bool _gazeHooked, _gazeTried;

  private void GazeHook()
  {
    if (_gazeTried) return;
    _gazeTried = true;
    try
    {
      VirtualFunctions.CCSPlayerPawnBase_PostThinkFunc.Hook(GazePost, HookMode.Post);
      _gazeHooked = true;
    }
    catch (Exception e) { Console.WriteLine($"[CaptureThrows] no PostThink hook for placed bots' view: {e.Message}"); }
    // Looked up again here, never from the saved pointers: a map change frees those pawns before the next tick.
    RegisterListener<Listeners.OnServerPostEntityThink>(() =>
    {
      if (_gaze.Count == 0) return;
      foreach (var (id, spot) in _placed)
        if (!spot.Parked && !spot.Follows && Utilities.GetPlayerFromUserid(id) is { IsValid: true, IsBot: true } b && AlivePawn(b) is { } pawn) { SetEyes(pawn, spot.Yaw); SetBody(pawn, spot.Yaw); }
    });
    RegisterListener<Listeners.OnMapEnd>(() => _gaze.Clear());
  }

  private static string SafeDesc(CCSBot bot) { try { var d = bot.LookAtDesc; return d.All(c => c >= ' ' && c < 127) ? d : "?"; } catch { return "?"; } }

  private HookResult GazePost(DynamicHook h)
  {
    if (_gaze.Count == 0) return HookResult.Continue;
    var pawn = h.GetParam<CCSPlayerPawn>(0);
    if (pawn != null && _gaze.TryGetValue(pawn.Handle, out var yaw)) SetEyes(pawn, yaw);
    return HookResult.Continue;
  }

  /// <summary>The body turned back to the yaw when it is off by more than a hair (a teleport with only angles).</summary>
  private static void SetBody(CCSPlayerPawn pawn, float yaw)
  {
    if (pawn.AbsRotation is not { } r) return;
    var off = MathF.Abs(((r.Y - yaw) % 360 + 540) % 360 - 180);
    if (off > 2f || MathF.Abs(r.X) > 2f || MathF.Abs(r.Z) > 2f) pawn.Teleport(null, new System.Numerics.Vector3(0, yaw, 0), null);
  }

  private static void SetEyes(CCSPlayerPawn pawn, float yaw)
  {
    if (!pawn.IsValid) return;
    // v_angle too: the view its commands carry, which the body slowly turned to (it kept the old aim at the player).
    var v = pawn.V_angle;
    if (v.X != 0 || v.Y != yaw || v.Z != 0) (v.X, v.Y, v.Z) = (0, yaw, 0);
    var a = pawn.EyeAngles;
    if (a.X == 0 && a.Y == yaw && a.Z == 0) return;
    (a.X, a.Y, a.Z) = (0, yaw, 0);
    Utilities.SetStateChanged(pawn, "CCSPlayerPawn", "m_angEyeAngles");
  }

  private void LoadBots()
  {
    // Server console: where each placed bot looks, and where it should.
    AddCommand("css_cs2m_gaze", "", (p, _) =>
    {
      if (p != null) return;
      Console.WriteLine($"[CaptureThrows] gaze hook={_gazeHooked} tried={_gazeTried} bots={_gaze.Count}");
      foreach (var (id, spot) in _placed)
        if (Utilities.GetPlayerFromUserid(id) is { IsValid: true } b && AlivePawn(b) is { } pawn)
        {
          CCSBot? bot = null;
          try { bot = pawn.Bot; } catch { }
          var ok = bot != null && bot.Handle != IntPtr.Zero;
          Console.WriteLine($"[CaptureThrows] {b.PlayerName}: placed yaw {spot.Yaw:0.#}, eyes {pawn.EyeAngles.X:0.#} {pawn.EyeAngles.Y:0.#}, v_angle {pawn.V_angle.X:0.#} {pawn.V_angle.Y:0.#}, abs {pawn.AbsRotation?.Y:0.#}"
            + (ok ? $", look {bot!.LookYaw:0.#}/{bot.LookPitch:0.#}, enemy seen {bot.IsEnemyVisible}, aiming {bot.IsAimingAtEnemy}, doing '{SafeDesc(bot)}'" : ", no bot AI"));
        }
    });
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
