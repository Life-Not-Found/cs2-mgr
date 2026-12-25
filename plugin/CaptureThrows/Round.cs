using System.Globalization;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Cvars;
using CounterStrikeSharp.API.Modules.Timers;
using Timer = CounterStrikeSharp.API.Modules.Timers.Timer;

namespace CaptureThrows;

/// <summary>
/// /round [-f]: one round with the competitive round time (1:55) after the same 3 s freeze as /rec round, to time things
/// against the round clock. Everyone is told and it restarts in 10 s (anyone's /c stops the countdown); alone on the
/// server, or -f (full admins), at once. Without Endless round (server setting cs2m_endless_round) the round ends by itself
/// at 0:00 and the gamemode's times come back for the next one; with it, the round would never end, so once its time is
/// up it restarts into the endless round. /c (who started it, or an admin) ends it early the same way.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private const int RoundFreeze = RouteFreezeSeconds;   // as /rec round
  private const float RoundMinutes = 1.92f;    // 1:55
  private const float RoundCountSeconds = 10f;
  private static readonly string[] RoundCvars = { "mp_freezetime", "mp_roundtime", "mp_roundtime_defuse", "mp_roundtime_hostage" };
  private Timer? _roundCount, _roundEnd;
  private Dictionary<string, string>? _roundBefore;   // the gamemode's values while a timed round runs
  private bool _roundLive;                            // it has started: a round_end before that is the restart's own
  private ulong _roundBy;
  public FakeConVar<string> EndlessRoundCvar = new("cs2m_endless_round", "Endless round (1/0): the manager sets the round to ignore win conditions and last 60 minutes (/round goes back to it)", "0");
  private bool EndlessRound => EndlessRoundCvar.Value.Trim() is "1" or "true";

  private void LoadRound()
  {
    AddCommand("css_round", "A round with normal times (15 s freeze, 1:55) to time things; -f: at once (full admins)", (p, i) => Cmd(p, i, () => RoundCmd(p!, Arg(i))));
    RegisterEventHandler<EventRoundStart>((_, _) => { if (_roundBefore != null) _roundLive = true; return HookResult.Continue; });
    RegisterEventHandler<EventRoundEnd>((_, _) =>
    {
      if (_roundBefore != null && _roundLive) Server.NextFrame(() => EndRound(false, "The round is over"));
      return HookResult.Continue;
    });
    RegisterListener<Listeners.OnMapEnd>(() => { _roundCount = null; _roundEnd = null; _roundBefore = null; _roundLive = false; });
  }

  private void RoundCmd(CCSPlayerController p, string arg)
  {
    var force = arg.Split(' ', StringSplitOptions.RemoveEmptyEntries).Any(w => w.Equals("-f", StringComparison.OrdinalIgnoreCase));
    if (_series != null) { p.PrintToChat(Tag + "Not during a versus series."); return; }
    if (_roundBefore != null) { p.PrintToChat(Tag + "A timed round is on. \u0004/c\u0001 ends it."); return; }
    if (force && !IsRoot(p) && Humans().Count() > 1) { p.PrintToChat(Tag + "Only full admins start it at once: \u0004/round\u0001 restarts in 10 seconds."); return; }
    var (by, name) = (p.SteamID, p.PlayerName);
    if (force || Humans().Count() <= 1) { StopRoundCount(); StartRound(by, name); return; }
    if (_roundCount != null || _routeRestart != null) { p.PrintToChat(Tag + "A round restart is already counting down."); return; }
    var at = Server.CurrentTime + RoundCountSeconds;
    Server.PrintToChatAll(Tag + $"{name} starts a normal round ({RoundFreeze} s freeze, 1:55) in {RoundCountSeconds:0} seconds. \u0004/c\u0001 cancels.");
    _roundCount = AddTimer(1f, () =>
    {
      var left = (int)MathF.Round(at - Server.CurrentTime);
      if (left <= 0) { StopRoundCount(); StartRound(by, name); return; }
      if (left <= 3) Server.PrintToChatAll(Tag + $"Round restart in {left}...");
    }, TimerFlags.REPEAT | TimerFlags.STOP_ON_MAPCHANGE);
  }

  private void StopRoundCount() { _roundCount?.Kill(); _roundCount = null; }

  private void StartRound(ulong by, string name)
  {
    _roundBefore = new();
    foreach (var n in RoundCvars)
      if (ConVar.Find(n) is { } c)
        _roundBefore[n] = n == "mp_freezetime" ? c.GetPrimitiveValue<int>().ToString(CultureInfo.InvariantCulture)
          : c.GetPrimitiveValue<float>().ToString(CultureInfo.InvariantCulture);
    _roundBy = by;
    _roundLive = false;
    Server.ExecuteCommand($"mp_freezetime {RoundFreeze}");
    foreach (var n in RoundCvars.Skip(1)) Server.ExecuteCommand($"{n} {RoundMinutes.ToString(CultureInfo.InvariantCulture)}");
    Server.ExecuteCommand("mp_restartgame 1");
    Server.PrintToChatAll(Tag + $"{name} started a normal round: {RoundFreeze} s freeze, then 1:55. \u0004/c\u0001 ends it.");
    // 1 s restart, the freeze, the round time, 3 s to see 0:00.
    // With win conditions ignored the round stays at 0:00: 1 s restart, the freeze, the round time, 3 s to see 0:00.
    _roundEnd = AddTimer(1 + RoundFreeze + RoundMinutes * 60 + 3, () => { _roundEnd = null; EndRound(true, "Round time is up"); }, TimerFlags.STOP_ON_MAPCHANGE);
  }

  /// <summary>The gamemode's times back; <paramref name="restart"/>: and a restart into its own round.</summary>
  private void EndRound(bool restart, string why)
  {
    if (_roundBefore == null) return;
    _roundEnd?.Kill(); _roundEnd = null;
    foreach (var (n, v) in _roundBefore) Server.ExecuteCommand($"{n} {v}");
    _roundBefore = null;
    _roundLive = false;
    if (restart) Server.ExecuteCommand("mp_restartgame 1");
    var back = EndlessRound ? "the endless round" : "this gamemode's round times";
    Server.PrintToChatAll(Tag + $"{why}: {(restart ? "back to" : "the next round has")} {back}.");
  }

  /// <summary>/c: anyone stops the countdown; who started the timed round (or an admin) ends it.</summary>
  private bool CancelRound(CCSPlayerController p, bool countdownOnly)
  {
    if (_roundCount != null) { StopRoundCount(); Server.PrintToChatAll(Tag + $"{p.PlayerName} cancelled the round restart."); return true; }
    if (countdownOnly || _roundBefore == null || (_roundBy != p.SteamID && !IsAdmin(p))) return false;
    EndRound(true, $"{p.PlayerName} ended the timed round");
    return true;
  }
}
