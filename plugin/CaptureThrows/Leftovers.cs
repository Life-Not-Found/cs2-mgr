using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;

namespace CaptureThrows;

/// <summary>
/// What a player turned on is kept over a map change. A trainer goes on only over a map change it made itself: any other one
/// (a vote, the manager, another gamemode) stops it. Left on from Practice it went on in Versus, found nothing to train
/// on the picked map and changed the map to one that had. The rest (/god, /walls ...) is turned off when the gamemode
/// running now does not let the player use it.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private int _leftoverTicks;
  private string? _trainerMove;                        // the map the trainer is changing to
  private readonly HashSet<ulong> _mapStopped = new();   // trainers a map change stopped: said once they are back in

  private void LoadLeftovers()
  {
    // Server console only, for testing: "on" = a trainee who is not there, "move <map>" = the trainer changes the map.
    AddCommand("css_cs2m_trainee", "", (p, i) =>
    {
      if (p != null) return;
      if (i.GetArg(1) == "on") _players[1] = new PlayerState { Train = new Training { Map = Server.MapName } };
      else if (i.GetArg(1) == "move" && Server.IsMapValid(i.GetArg(2))) MoveTrainers(i.GetArg(2));
      Console.WriteLine($"[CaptureThrows] trainers on: {_players.Values.Count(s => s.Train != null || s.Jump != null)}");
    });
  }

  private void MoveTrainers(string map)
  {
    _trainerMove = map;
    Server.ExecuteCommand("changelevel " + map);
  }

  /// <summary>A map started: the trainers go on only when it is the one they asked for.</summary>
  private void StopTrainersOnMap(string map)
  {
    var own = _trainerMove != null && _trainerMove.Equals(map, StringComparison.OrdinalIgnoreCase);
    _trainerMove = null;
    if (own) { Console.WriteLine($"[CaptureThrows] the trainer goes on on {map}"); return; }
    _mapStopped.Clear();
    var stopped = 0;
    foreach (var (id, s) in _players)
    {
      if (s.Train == null && s.Jump == null) continue;
      s.Train = null; s.Jump = null; s.Back = null; s.Adjust = null;
      _mapStopped.Add(id);
      stopped++;
    }
    if (stopped > 0) Console.WriteLine($"[CaptureThrows] the map changed to {map}: {stopped} trainer(s) stopped");
  }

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
