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

  public FakeConVar<string> BotSkillCvar = new("cs2m_bot_skill", "Bots better than CS2's Expert ones: 1 or 2 (0 = CS2's own; CS2 Manager sets it from the bot difficulty)", "0");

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
  /// Every tick, with a difficulty past CS2's Expert (cs2m_bot_skill): CS2's bots pause about 0.4 s after each shot on
  /// anything but a close enemy, whatever their skill, which makes even its best ones harmless. Level 1 is without that and
  /// without the error added to their aim. Level 2 also stands still to shoot and turns to the enemy faster. Measured with
  /// bots against bots: Expert hits with 18% of its shots and fires 2 a second, level 1 20% and 4, level 2 43% and 4.
  /// </summary>
  private void HelpBots()
  {
    var level = CvarInt(BotSkillCvar, 0);
    if (level < 1) return;
    var now = Server.CurrentTime;
    foreach (var b in Bots())
    {
      if (_placed.ContainsKey(b.UserId ?? -1) || AlivePawn(b) is not { } pawn || BotOf(pawn) is not { IsEnemyVisible: true } bot) continue;
      if (bot.FireWeaponTimestamp > now) bot.FireWeaponTimestamp = now;
      bot.AimFocus = 0;
      (bot.AimError.X, bot.AimError.Y) = (0, 0);
      if (level < 2 || bot.Enemy.Value is not { IsValid: true, AbsOrigin: { } at } enemy || pawn.AbsOrigin is not { } me) continue;
      var (dx, dy, dz) = (at.X - me.X, at.Y - me.Y, at.Z + enemy.ViewOffset.Z * 0.85f - me.Z - pawn.ViewOffset.Z);
      var yaw = MathF.Atan2(dy, dx) * 180 / MathF.PI;
      var pitch = -MathF.Atan2(dz, MathF.Sqrt(dx * dx + dy * dy)) * 180 / MathF.PI;
      var off = MathF.Sqrt(MathF.Pow(Turn(pawn.EyeAngles.Y, yaw), 2) + MathF.Pow(pitch - pawn.EyeAngles.X, 2));
      if (off <= 8 && ((PlayerFlags)pawn.Flags).HasFlag(PlayerFlags.FL_ONGROUND))
      {
        (pawn.AbsVelocity.X, pawn.AbsVelocity.Y) = (0, 0);
        (pawn.Velocity.X, pawn.Velocity.Y) = (0, 0);
      }
      if (off < 1) continue;   // the rest is its own: it handles the recoil
      bot.LookYaw += Turn(bot.LookYaw, yaw) * 0.15f;
      bot.LookPitch += (pitch - bot.LookPitch) * 0.15f;
    }
  }

  private readonly Dictionary<int, (float X, float Y, float Until)> _lookOut = new();   // bots (UserId) that look around for LiftGaze

  /// <summary>
  /// Every tick: a bot that guards the bomb is told to look at a spot of the map's navigation mesh. On some Workshop maps
  /// (aim_rush) CS2 finds no floor there and takes a height far below the map, right under the bot: it stared at its feet
  /// until the round was over. It looks down the open ways around it instead, another one every few seconds.
  /// </summary>
  private void LiftGaze()
  {
    var now = Server.CurrentTime;
    foreach (var b in Bots())
    {
      if (b.UserId is not { } id || _placed.ContainsKey(id) || AlivePawn(b) is not { AbsOrigin: { } o } pawn || BotOf(pawn) is not { IsEnemyVisible: false } bot) continue;
      var at = bot.LookAtSpot;
      var had = _lookOut.TryGetValue(id, out var to);
      if (!(had && at.X == to.X && at.Y == to.Y) && (at.Z > o.Z - 300 || (!had && bot.LookPitch < 45))) { _lookOut.Remove(id); continue; }
      var eye = o.Z + pawn.ViewOffset.Z;
      if (!had || now >= to.Until)
      {
        List<(float Free, float X, float Y)> open = new();
        for (var k = 0; k < 12; k++)
        {
          var r = k * MathF.PI / 6;
          var (x, y) = (o.X + MathF.Cos(r) * 1000, o.Y + MathF.Sin(r) * 1000);
          open.Add((Trace.TraceEndShape(new Vector(o.X, o.Y, eye), new Vector(x, y, eye), null!, ShotWorld()).Fraction, x, y));
        }
        var (_, nx, ny) = open.OrderByDescending(w => w.Free).ElementAt(Random.Shared.Next(4));
        _lookOut[id] = to = (nx, ny, now + 1.5f + Random.Shared.NextSingle() * 2);
      }
      (at.X, at.Y, at.Z) = (to.X, to.Y, eye);   // its AI puts its own back again and again
    }
  }

  /// <summary>The way from one yaw to another, -180 to 180.</summary>
  private static float Turn(float from, float to) => ((to - from) % 360 + 540) % 360 - 180;

  private static CCSBot? BotOf(CCSPlayerPawn pawn)
  {
    try { return pawn.Bot is { } b && b.Handle != IntPtr.Zero ? b : null; } catch { return null; }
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
