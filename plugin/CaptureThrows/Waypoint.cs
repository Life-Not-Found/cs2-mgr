using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>
/// /waypoint remembers where the player stands and looks, /w takes them back there (and sets it when there is none yet) (one per player, until the map changes).
/// While a /rec runs, /w starts the try again: a jump or boost then starts at the waypoint, and the try before it still
/// counts when no other jump follows.
/// </summary>
public partial class CaptureThrowsPlugin
{
  /// <summary>A /rec started this close to the waypoint starts at it.</summary>
  private const float AtWaypoint = 16f;

  private void LoadWaypoint()
  {
    AddCommand("css_waypoint", "Remember this spot; /w takes you back to it", (p, i) => Cmd(p, i, () => SetWaypoint(p!)));
    AddCommand("css_w", "Back to your waypoint (sets it here when there is none)", (p, i) => Cmd(p, i, () => GoWaypoint(p!)));
    RegisterListener<Listeners.OnMapStart>(_ => { foreach (var s in _players.Values) s.Way = null; });
  }

  private void SetWaypoint(CCSPlayerController p)
  {
    if (AlivePawn(p) is not { } pawn) { p.PrintToChat(Tag + "Join a team first."); return; }
    var flying = pawn.MoveType == MoveType_t.MOVETYPE_NOCLIP;
    if (!flying && !((PlayerFlags)pawn.Flags).HasFlag(PlayerFlags.FL_ONGROUND)) { p.PrintToChat(Tag + "Stand on something first."); return; }
    State(p).Way = (Xyz(pawn.AbsOrigin!), Xyz(pawn.EyeAngles));
    p.PrintToChat(Tag + "Waypoint set: \u0004/w\u0001 takes you back here.");
  }

  private void GoWaypoint(CCSPlayerController p)
  {
    var s = State(p);
    if (AlivePawn(p) is not { } pawn) { p.PrintToChat(Tag + "Join a team first."); return; }
    if (s.Way is not { } w) { SetWaypoint(p); return; }   // none yet: /w sets it here
    if (s.Jump != null) { p.PrintToChat(Tag + "The trainer has its own start: \u0004/train reset\u0001 takes you there."); return; }
    if (s.Route is { Armed: false, FromRound: true }) { p.PrintToChat(Tag + "Not during a round recording: the way back would be part of your route."); return; }
    TeleportLooking(pawn, new Vector(w.Pos[0], w.Pos[1], w.Pos[2]), w.Ang[0], w.Ang[1]);
    if (s.Route is { Armed: false } r)
    {
      r.Jump?.Restart(w.Pos, w.Ang, Server.CurrentTime, r.Path);
      r.Path.Clear(); r.Start = Server.CurrentTime;
      r.Path.Add(new[] { w.Pos[0], w.Pos[1], w.Pos[2], 0f });
    }
  }

  private static bool IsAt(float[] a, float[] b) => JumpTrack.Flat(a, b) <= AtWaypoint && MathF.Abs(a[2] - b[2]) <= AtWaypoint;
}
