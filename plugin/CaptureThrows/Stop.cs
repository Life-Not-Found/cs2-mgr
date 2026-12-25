using System.Globalization;
using System.Text.Json;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;

namespace CaptureThrows;

/// <summary>
/// /s and /c work on whatever the player has running, so nobody has to remember which command stops what.
/// /s (or /save) [name] stops and keeps: the /rec recording, the last throw that landed, the last jump or boost made in the trainer (it replaces
/// the recording), else it stops the lineup trainer.
/// /s jump and /s route say what a /rec was, while it runs or right after it was saved as the other one.
/// /c (or /cancel) cancels: a round restart countdown (anyone's), a versus series (admins; its players while they pick), a map vote you started, your recording, the trainer, a /round you started.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private void StopAny(CCSPlayerController p, string name = "")
  {
    var s = State(p);
    var kind = name.Trim().Trim('"').ToLowerInvariant() switch { "jump" or "boost" => "jump", "route" => "route", _ => null };
    // The jump is only known once it has landed. Not on a ladder: nobody lands there.
    if (s.Route is { Armed: false, Jump.Air: true, Throws.Count: 0 } && kind != "route" && AlivePawn(p) is { } up && up.MoveType != MoveType_t.MOVETYPE_LADDER)
    {
      p.PrintToChat(Tag + "Land first, then \u0004/s\u0001.");
      return;
    }
    if (s.Route is { Armed: false, Jump: { } rec } && kind != null)
    {
      if (kind == "jump" && (rec.Boost ?? rec.Best) == null) { p.PrintToChat(Tag + "No jump in it yet. \u0004/s\u0001 keeps what there is."); return; }
      s.Route.As = kind;
      StopRoute(p, s, null);
      return;
    }
    if (kind != null && s.CanSwap && s.Route == null) { SwapKind(p, kind); return; }
    if (s.Route is { Armed: false })
    {
      if (Short(name) is { Length: > 0 } n) s.Route.Name = n;
      StopRoute(p, s, null);
      return;
    }
    if (s.Adjust != null) { SaveAdjust(p); return; }
    if (s.Route is { Armed: true }) { p.PrintToChat(Tag + "Your recording has not started yet (it starts with the round). \u0004/c\u0001 drops it."); return; }
    if (s.Made != null) { SaveTry(p); return; }   // newer than the last throw
    if (s.Landed?.Land != null && Allowed(p)) { SaveLanded(p, name); return; }
    if (s.Arm != Arm.Off) { ArmPlayer(p, Arm.Off, null); return; }
    if (s.Jump != null)
    {
      p.PrintToChat(Tag + (MaySave(p) ? "Make it first: \u0004/s\u0001 then replaces the recording with that try. " : "Only admins can replace the recording. ") + "\u0004/train\u0001 stops the trainer.");
      return;
    }
    if (s.Train != null) { ToggleTraining(p, s.Train.Bangs, s.Train.Only); return; }
    p.PrintToChat(Tag + "Nothing to stop: \u0004/s\u0001 keeps a recording or your last throw, or stops the trainer.");
  }

  /// <summary>/s jump, /s route after a /rec was saved as the other one: the capture holds both.</summary>
  private void SwapKind(CCSPlayerController p, string kind)
  {
    var steamId = p.SteamID;
    Post("/api/inbox/kind", JsonSerializer.Serialize(new Dictionary<string, string> { ["steamid"] = steamId.ToString(CultureInfo.InvariantCulture), ["type"] = kind }), status => Server.NextFrame(() =>
    {
      if (Utilities.GetPlayerFromSteamId(steamId) is not { IsValid: true } pl) return;
      var (now, other) = kind == "jump" ? ("jump", "route") : ("route", "jump");
      pl.PrintToChat(Tag + (status is >= 200 and < 300 ? $"Changed: it is a {(kind == "jump" ? "skill jump or boost" : "route")} now. \u0004/s {other}\u0001 changes it back."
        : status == 404 ? $"Nothing of yours in Captures can become a {now} (already imported or discarded)."
        : "Could not reach CS2 Manager to change it."));
    }));
  }

  private void CancelAny(CCSPlayerController p)
  {
    var s = State(p);
    if (_routeRestart != null) { CancelRouteRestart(p); return; }
    if (CancelRound(p, true)) return;
    if (CancelSeries(p)) return;
    if (_mapVote != null && (_mapVote.By == p.SteamID || IsAdmin(p))) { CancelMapVote(p); return; }
    if (s.Route != null) { s.Route = null; p.PrintToChat(Tag + "Recording dropped."); PostPlayers(); return; }
    if (s.Arm != Arm.Off) { ArmPlayer(p, Arm.Off, null); return; }
    if (s.Adjust != null) { s.Adjust = null; p.PrintToChat(Tag + "Adjusting stopped, nothing changed."); WallsTick(true); return; }
    if (s.Jump != null) { StopJumps(p, s); return; }
    if (s.Train != null) { ToggleTraining(p, s.Train.Bangs, s.Train.Only); return; }
    if (CancelRound(p, false)) return;
    p.PrintToChat(Tag + "Nothing to cancel.");
  }
}
