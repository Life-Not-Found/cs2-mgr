using System.Globalization;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>
/// /boost: a bot to stand on, where you look. Under you it stands at once with you on its head; anywhere else it
/// crouches. Get on its head and jump: once your feet are above its standing height it stands up under you, and it
/// crouches again when nobody is on it, wherever it was put. /boost stand: one that stands and stays that way; /boost crouch:
/// one that stays crouched. The jump trainer's bots do the same (Placed.Auto).
/// </summary>
public partial class CaptureThrowsPlugin
{
  private const float CrouchAgain = 1.5f, AimRange = 2000f;

  private void LoadBoost()
  {
    AddCommand("css_boost", "A bot to stand on where you look (on its head: it crouches or stands); /boost stand, /boost crouch: one that stays that way", (p, i) => Cmd(p, i, () =>
    {
      var mode = i.GetArg(1).Trim().ToLowerInvariant();
      if (mode is not ("" or "stand" or "crouch")) { p!.PrintToChat(Tag + "\u0004/boost\u0001, \u0004/boost stand\u0001 or \u0004/boost crouch"); return; }
      Boost(p!, mode);
    }));
    // Server console only, for testing: put a bot (by slot) somewhere (x y z, upward speed), and the ground under a point.
    AddCommand("css_cs2m_put", "", (p, i) =>
    {
      if (p != null || i.ArgCount < 5) return;
      float F(int n) => float.Parse(i.GetArg(n), CultureInfo.InvariantCulture);
      if (Utilities.GetPlayerFromSlot((int)F(1)) is { IsValid: true, IsBot: true } b) b.PlayerPawn.Value?.Teleport(new Vector(F(2), F(3), F(4)), null, new Vector(0, 0, i.ArgCount > 5 ? F(5) : 0));
    });
    AddCommand("css_cs2m_ground", "", (p, i) =>
    {
      if (p != null || i.ArgCount < 4) return;
      float F(int n) => float.Parse(i.GetArg(n), CultureInfo.InvariantCulture);
      var t = Trace.TraceHullShape(new Vector(F(1), F(2), F(3)), new Vector(F(1), F(2), F(3) - 600), new Vector(-16, -16, 0), new Vector(16, 16, 54), null!, WorldOnly());
      Console.WriteLine($"[CaptureThrows] trace hit={t.DidHit()} solid={t.IsAllSolid} fraction={t.Fraction} normal={t.Normal} end={t.EndPos} contents={t.Contents} entity={t.HitEntity()?.DesignerName}");
      Console.WriteLine($"[CaptureThrows] ground {(GroundAt(F(1), F(2), F(3), 600) is { } g ? string.Join(" ", g) : "none")}");
    });
  }

  // ------------------------------------------------------------------ where

  private static TraceOptions WorldOnly() => new() { InteractsAs = Contents.Player, InteractsWith = Masks.PlayerSolidBrushOnly, InteractsExclude = Contents.Player | Contents.Npc | Contents.Hitbox };

  /// <summary>Where a player stands when dropped at x, y from this height; null inside a wall or over nothing.</summary>
  private static float[]? GroundAt(float x, float y, float top, float depth)
  {
    var t = Trace.TraceHullShape(new Vector(x, y, top), new Vector(x, y, top - depth), new Vector(-16, -16, 0), new Vector(16, 16, 54), null!, WorldOnly());
    return t.IsAllSolid || !t.DidHit() || t.Fraction <= 0 || t.Normal.Z < 0.7f ? null : Xyz(t.EndPos);
  }

  /// <summary>The spot to stand on where the player looks: the ground there, or at the foot of the wall.</summary>
  private static float[]? AimSpot(CCSPlayerPawn pawn)
  {
    var o = pawn.AbsOrigin!;
    var eye = new Vector(o.X, o.Y, o.Z + pawn.ViewOffset.Z);
    var ray = Trace.TraceShape(eye, pawn.EyeAngles, pawn, WorldOnly());
    if (!ray.DidHit()) return null;
    var hit = ray.EndPos;
    if (JumpTrack.Flat(Xyz(eye), Xyz(hit)) > AimRange) return null;
    if (ray.Normal.Z > 0.7f && GroundAt(hit.X, hit.Y, hit.Z + 4, 24) is { } flat) return flat;
    // A wall, or no room right there: as close as a body gets on the way, then down.
    var near = Trace.TraceHullShape(eye, hit, new Vector(-16, -16, -16), new Vector(16, 16, 6), pawn, WorldOnly());
    return near.IsAllSolid ? null : GroundAt(near.EndPos.X, near.EndPos.Y, near.EndPos.Z - 15, 600);
  }

  // ------------------------------------------------------------------ the command

  /// <param name="mode">"" = crouches, stands up under a rider who jumps; "stand" or "crouch" = stays that way.</param>
  private void Boost(CCSPlayerController p, string mode)
  {
    var stay = mode != "";
    if (AlivePawn(p) is not { } pawn) { p.PrintToChat(Tag + "Join a team first."); return; }
    var o = Xyz(pawn.AbsOrigin!);
    var mine = _placed.FirstOrDefault(kv => kv.Value.BoostFor == p.SteamID);
    if (_pendingBots.Any(s => s.BoostFor == p.SteamID)) { p.PrintToChat(Tag + "Your boost bot is on its way."); return; }
    var spot = mine.Value;
    var bot = spot == null ? null : Utilities.GetPlayerFromUserid(mine.Key);
    if (bot?.PlayerPawn.Value is not { IsValid: true }) bot = null;
    if (spot != null && bot != null && OnHead(pawn.AbsOrigin!, spot))
    {
      var crouch = mode == "crouch" || (mode == "" && !spot.Crouch);
      spot.Auto = !stay;
      // Up first: a body cannot grow into someone standing on it.
      if (spot.Crouch && !crouch) pawn.Teleport(new Vector(o[0], o[1], spot.Pos[2] + StandingHull + 1), null, new Vector(0, 0, 0));
      if (spot.Crouch != crouch) Restance(mine.Key, spot, crouch);
      p.PrintToChat(Tag + (mode == "stand" ? "Boost bot stays standing." : mode == "crouch" ? "Boost bot stays crouched." : crouch ? "Boost bot crouches." : "Boost bot stands up: full boost."));
      return;
    }
    if (AimSpot(pawn) is not { } at) { p.PrintToChat(Tag + "No room for a bot there: look at the ground where it should stand."); return; }
    var under = JumpTrack.Flat(at, o) < 40 && MathF.Abs(at[2] - o[2]) < 40;
    if (under) at = o;
    if (!PutBoostBot(p, at, pawn.EyeAngles.Y, mode == "crouch" || (mode == "" && !under), !stay, under)) return;
    p.PrintToChat(Tag + (mode == "stand"
      ? "The bot stands " + (under ? "under you" : "where you look") + " and stays standing. \u0004/boost\u0001 makes it a crouching one."
      : mode == "crouch"
      ? "The bot crouches " + (under ? "under you" : "where you look") + " and stays crouched. \u0004/boost\u0001 makes it one that stands up under you."
      : under
      ? "Full boost: you are on the bot's head. It crouches when you get off, or with \u0004/boost\u0001 again."
      : "The bot crouches where you look. Get on its head and jump: it stands up under you. Look down for one right under you."));
  }

  /// <summary>The player's boost bot, asked for or moved. auto: it stands up and crouches by itself. lift: the player goes on its head once it stands there.</summary>
  private bool PutBoostBot(CCSPlayerController p, float[] at, float yaw, bool crouch, bool auto, bool lift)
  {
    if (_pendingBots.Find(b => b.BoostFor == p.SteamID) is { } coming)
    {
      (coming.Pos, coming.Yaw, coming.Crouch, coming.Auto, coming.Lift) = (at, yaw, crouch, auto, lift);   // still joining
      return true;
    }
    var (id, spot) = _placed.FirstOrDefault(kv => kv.Value.BoostFor == p.SteamID);
    if (spot == null || Utilities.GetPlayerFromUserid(id) is not { IsValid: true } bot || bot.PlayerPawn.Value is not { IsValid: true })
      return AddBot(p, new Placed { Pos = at, Yaw = yaw, Team = Enemy(p), BoostFor = p.SteamID, Crouch = crouch, Auto = auto, Lift = lift, Weapon = SideRifle(Enemy(p)), Follows = true });
    (spot.Pos, spot.Yaw, spot.Crouch, spot.Auto, spot.Lift, spot.EmptySince, spot.Rider, spot.BackAt, spot.Follows) = (at, yaw, crouch, auto, lift, 0, -1, 0, true);
    RespawnLater(bot);   // respawned: not solid until nobody is inside it
    return true;
  }

  // ------------------------------------------------------------------ standing up

  /// <summary>Every tick: bots that stand up under someone who jumped from their head, and crouch again when left alone.</summary>
  private void BoostTick()
  {
    var now = Server.CurrentTime;
    foreach (var (id, spot) in _placed)
    {
      if (!spot.Auto || now < spot.ReadyAt) continue;
      if (Utilities.GetPlayerFromUserid(id) is not { IsValid: true } bot || AlivePawn(bot) == null) continue;
      var rider = Rider(spot);
      if (rider != null) { spot.EmptySince = 0; spot.Rider = rider.Slot; }
      if (spot.Crouch)
      {
        if (rider != null || spot.Rider < 0) continue;
        // They were on its head and are not now: jumped, or stepped off.
        var pawn = Utilities.GetPlayerFromSlot(spot.Rider) is { IsValid: true } p ? AlivePawn(p) : null;
        var at = pawn == null ? null : Xyz(pawn.AbsOrigin!);
        if (at == null || JumpTrack.Flat(at, spot.Pos) > 48 || at[2] < spot.Pos[2] + CrouchedHull - 8) { spot.Rider = -1; continue; }
        if (at[2] < spot.Pos[2] + StandingHull) continue;   // not high enough yet for it to stand up under them
        Restance(id, spot, false);
      }
      else if (rider == null && spot.TrainFor == 0)   // the trainer crouches its own for the next try
      {
        if (spot.EmptySince <= 0) spot.EmptySince = now;
        else if (now - spot.EmptySince > CrouchAgain) Restance(id, spot, true);
      }
    }
  }

  /// <summary>Crouches or stands a bot where it is. Its body follows at once, with nobody standing on it to block it.</summary>
  private void Restance(int id, Placed spot, bool crouch)
  {
    spot.EmptySince = 0; spot.Rider = -1;
    ApplyCrouch(id, spot, crouch);
  }

  /// <summary>Who stands on this bot's head.</summary>
  private CCSPlayerController? Rider(Placed spot)
  {
    foreach (var p in Utilities.GetPlayers())
    {
      if (!p.IsValid || p.UserId is not int id || _placed.ContainsKey(id) || AlivePawn(p) is not { } pawn) continue;
      if (Resting(pawn) && Base.CrouchedUnder(Xyz(pawn.AbsOrigin!), spot.Pos) == spot.Crouch) return p;
    }
    return null;
  }

  /// <summary>On the ground, or on something that holds them up.</summary>
  private static bool Resting(CCSPlayerPawn pawn) =>
    ((PlayerFlags)pawn.Flags).HasFlag(PlayerFlags.FL_ONGROUND) || MathF.Abs(pawn.AbsVelocity.Z) < 0.01f;
}
