using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;

namespace CaptureThrows;

/// <summary>
/// What a player turned on stays on over a map change, so it also stayed on when the gamemode changed: a trainer from Practice
/// went on in Versus, found nothing to train on the picked map and changed the map to one that had. So whatever the
/// gamemode running now does not let a player use is turned off here.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private int _leftoverTicks;

  /// <summary>As CanUse, but an admin whose Steam ID is not confirmed yet (just connected) keeps what they had.</summary>
  private bool MayKeep(CCSPlayerController p, string cmd) => CanUse(p, cmd) || (CmdLevel(cmd) == 2 && p.AuthorizedSteamID == null);

  /// <summary>The trainer moves everyone to another map when it is done with one: never in a versus series, whatever the switches say.</summary>
  private bool MayTrain(CCSPlayerController p) => !DraftOn && MayKeep(p, "train");

  /// <summary>Twice a second, before the ticks that act on any of it.</summary>
  private void LeftoversTick()
  {
    if (++_leftoverTicks % 32 != 0) return;
    foreach (var (id, s) in _players.ToList())
    {
      if (Utilities.GetPlayerFromSteamId(id) is not { IsValid: true, IsBot: false } p) continue;
      var off = new List<string>();
      if ((s.Train != null || s.Jump != null) && !MayTrain(p))
      {
        s.Train = null; s.Jump = null; s.Back = null; s.Adjust = null;
        off.Add("the trainer");
        EndStatus(p);
        if (_changingMap) CheckMapDone();   // it was about to change the map: not without a trainee
      }
      if ((s.Route != null || s.Arm != Arm.Off || s.Adjust != null) && !MayKeep(p, "rec"))
      {
        s.Route = null; s.Arm = Arm.Off; s.Adjust = null;
        off.Add("the recording");
      }
      if (s.God != null && !MayKeep(p, "god"))
      {
        if (s.God == true) off.Add("god mode");
        s.God = null;
        ApplyRules(p, false);
      }
      if (s.Walls && !MayKeep(p, "walls")) { s.Walls = false; off.Add("/walls"); }
      if (s.Shots && !MayKeep(p, "shots")) { s.Shots = false; SendShots(p, false); off.Add("/shots"); }
      if (_spawnsOn.ContainsKey(id) && !MayKeep(p, "spawns")) { _spawnsOn.Remove(id); RedrawSpawns(); off.Add("/spawns"); }
      if (off.Count == 0) continue;
      p.PrintToChat(Tag + $"Turned off, this gamemode does not have it: {string.Join(", ", off)}.");
      Console.WriteLine($"[CaptureThrows] not in this gamemode, turned off: {string.Join(", ", off)}");
      PostPlayers();
    }
  }
}
