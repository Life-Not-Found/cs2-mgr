using System.Text.Json;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Commands;
using CounterStrikeSharp.API.Modules.Cvars;
using CounterStrikeSharp.API.Modules.Timers;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>
/// The 1v1 gamemode's best of 1, 3 or 5 (cs2m_best_of; cs2m_draft 1: the map list says "two players pick the maps"). In the warmup two players
/// type /ready; a coin decides who picks first, they pick maps from the gamemode's list by their Workshop pictures (A / D, USE) or by number (!3), and a draw
/// decides the order (Series.cs has the rules). The manager changes the maps, so Workshop maps work like any other. On each
/// map the plugin waits for both, puts them on their sides, runs the gamemode's settings again (Workshop maps set their
/// own) and starts the match; it reads the winner at the match end. Everyone else watches. /ready bot plays a bot instead,
/// to try it alone: the bot picks at random, and /ready win or /ready lose skips a map.
/// CS2's own map veto was no way: it only takes names from a list of Valve's maps built into the server.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private enum Phase { Draft, Break, Changing, Waiting, Live, Over }

  private const int PickCommands = 20;   // !1 to !20
  private const long RevealMs = 5_000, OverMs = 15_000;
  private const long LoadMs = 240_000;     // for the server to get the map (a Workshop download)
  private const long JoinMs = 300_000;     // for both players to get it too
  private const long BackMs = 180_000;     // to come back after leaving in a match
  private const long BotPickMs = 3_000;    // a bot takes this long to pick
  private const long NoBotMs = 20_000;     // no bot by then: the map has no navigation mesh
  private const long GuardMs = 15_000;     // after a start (and 5 s into each round): put back what the map changes

  public FakeConVar<string> DraftCvar = new("cs2m_draft", "1v1 series: two players pick their maps (1/0; CS2 Manager sets it from the map list)", "0");
  public FakeConVar<string> BestOfCvar = new("cs2m_best_of", "1v1 series: best of 1, 3 or 5 maps (from the next series on)", "3");
  private int BestOf => CvarInt(BestOfCvar, 3) is var n && n is 1 or 5 ? n : 3;
  private bool DraftOn => CvarInt(DraftCvar, 0) == 1;

  private Series? _series;
  private Phase _phase;
  private long _until;                                   // when the phase's time is up
  private bool _waitSaid;                                // Waiting: said who is missing
  private bool _starting;                                // the map list is being fetched
  private int _bots;                                     // players who are bots: 1 with /ready bot, 2 in a console test
  private long _botSince;                                // Waiting: no bot yet since; -1 = told that none can join
  private readonly Dictionary<string, string> _pictures = new();   // a pool map -> the web address of its Workshop picture
  private int _look;                                     // the map of the pool on the screen while picking
  private ulong _pickKeys;                               // the picking player's keys a tick ago
  private readonly List<ulong> _ready = new();
  private readonly Dictionary<ulong, long> _joined = new();   // fully in the game on this map, since
  private readonly long[] _gone = new long[2];           // when a player left in the match, 0 = here
  private readonly CsTeam[] _side = new CsTeam[2];
  private Dictionary<string, float>? _matchRules;        // what the match started with, put back while the map may change it (_guardUntil)
  private long _guardUntil;
  private long _nextNag;

  /// Settings a Workshop map may set for its own game.
  private static readonly string[] MatchCvars =
  {
    "mp_maxrounds", "mp_overtime_enable", "mp_overtime_maxrounds", "mp_match_can_clinch", "mp_halftime", "mp_halftime_duration", "mp_min_halftime_duration", "mp_timelimit", "mp_winlimit",
    "mp_roundtime", "mp_roundtime_defuse", "mp_roundtime_hostage", "mp_freezetime", "mp_ignore_round_win_conditions",
    "mp_respawn_on_death_ct", "mp_respawn_on_death_t", "sv_cheats", "bot_quota",
  };

  private static long Ms => Environment.TickCount64;

  private void LoadDuel()
  {
    AddCommand("css_ready", "1v1: ready for a series (again: not ready); while one runs: the score", (p, i) => Cmd(p, i, () => Ready(p!, Arg(i).ToLowerInvariant())));
    AddCommand("css_cs2m_series", "CS2 Manager: the 1v1 series, for testing (server console only): bots | pick <n> | win 1|2|0 | stop | html \"<centre text>\"", SeriesTest);
    AddCommandListener("jointeam", OnJoinTeam, HookMode.Pre);
    RegisterEventHandler<EventPlayerConnectFull>((e, _) => { if (e.Userid is { IsValid: true, IsBot: false } p) _joined[p.SteamID] = Ms; return HookResult.Continue; });
    RegisterEventHandler<EventPlayerDisconnect>((e, _) =>
    {
      if (e.Userid is { IsValid: true, IsBot: false } p) { _joined.Remove(p.SteamID); _ready.Remove(p.SteamID); }
      return HookResult.Continue;
    });
    RegisterEventHandler<EventCsWinPanelMatch>((_, _) => { MatchOver(); return HookResult.Continue; });
    // Maps that set their rules do it at the start of a round. What changed by the end of one was the manager, and stays.
    RegisterEventHandler<EventRoundStart>((_, _) => { if (_phase == Phase.Live && _matchRules != null) _guardUntil = Math.Max(_guardUntil, Ms + 5000); return HookResult.Continue; });
    RegisterEventHandler<EventRoundEnd>((_, _) => { if (_series != null && _phase == Phase.Live && _matchRules != null && Ms > _guardUntil) KeepRules(); return HookResult.Continue; });
    RegisterListener<Listeners.OnMapStart>(_ =>
    {
      _joined.Clear();
      _ready.Clear();
      // Workshop maps set their own rules as they load, bots included: the gamemode's again, for the warmup.
      if (DraftOn) AddTimer(1.5f, () => { if (DraftOn && _phase != Phase.Live) RunSettings(); }, TimerFlags.STOP_ON_MAPCHANGE);
      SeriesMapStarted();
    });
    AddTimer(1f, DuelTick, TimerFlags.REPEAT);
  }

  // ------------------------------------------------------------------ players

  /// <summary>Bots play under the numbers 1 and 2 instead of a Steam ID.</summary>
  private bool IsBot(int i) => _series?.Ids[i] is 1 or 2;

  /// <summary>The gamemode's settings once more, and the bots of the series (the settings leave none).</summary>
  private void RunSettings()
  {
    Server.ExecuteCommand("exec cs2m/active.cfg");
    // The file's lines run after this frame's commands: its bot_quota 0 would undo ours.
    if (_series is { } s && _bots > 0) AddTimer(0.3f, () => { if (_series == s) AddBots(); }, TimerFlags.STOP_ON_MAPCHANGE);
  }

  private void AddBots()
  {
    if (_bots == 2) Server.ExecuteCommand("bot_join_after_player 0");   // a console test, nobody on
    Server.ExecuteCommand("bot_quota_mode normal");
    Server.ExecuteCommand($"bot_quota {_bots}");
  }

  /// <summary>Player 0 or 1 of the series, when connected.</summary>
  private CCSPlayerController? Duelist(int i)
  {
    if (_series == null) return null;
    if (IsBot(i)) return Utilities.GetPlayers().Where(q => q is { IsValid: true, IsBot: true, IsHLTV: false }).OrderBy(q => q.Slot).ElementAtOrDefault((int)_series.Ids[i] - 1);
    return Humans().FirstOrDefault(q => q.SteamID == _series.Ids[i]);
  }

  /// <summary>Connected and done loading: a team change before that is lost.</summary>
  private CCSPlayerController? In(int i)
  {
    if (Duelist(i) is not { } p) return null;
    return IsBot(i) || p.Team is CsTeam.Terrorist or CsTeam.CounterTerrorist || (_joined.TryGetValue(p.SteamID, out var at) && Ms - at >= 1500) ? p : null;
  }

  private static CsTeam Other(CsTeam t) => t == CsTeam.Terrorist ? CsTeam.CounterTerrorist : CsTeam.Terrorist;

  private bool InSeries(CCSPlayerController p) => _series != null && !p.IsBot && _series.Player(p.SteamID) >= 0;

  /// <summary>Everyone who is not playing watches.</summary>
  private void OthersWatch()
  {
    foreach (var q in Humans().Where(q => !InSeries(q) && q.Team is (CsTeam.Terrorist or CsTeam.CounterTerrorist)).ToList()) q.ChangeTeam(CsTeam.Spectator);
  }

  private HookResult OnJoinTeam(CCSPlayerController? p, CommandInfo i)
  {
    if (p is not { IsValid: true, IsBot: false } || !DraftOn || _series == null || _phase is Phase.Draft) return HookResult.Continue;
    if (InSeries(p)) { p.PrintToChat(Tag + "The series puts you on your side."); return HookResult.Handled; }
    if (i.GetArg(1) == "1") return HookResult.Continue;
    p.PrintToChat(Tag + $"\u0004{_series.Names[0]}\u0001 and \u0004{_series.Names[1]}\u0001 are playing a best of {_series.BestOf}: you watch until it is over.");
    Server.NextFrame(() => { if (p.IsValid) p.ChangeTeam(CsTeam.Spectator); });
    return HookResult.Handled;
  }

  // ------------------------------------------------------------------ ready and the picks

  private void Ready(CCSPlayerController p, string arg = "")
  {
    if (!DraftOn) { p.PrintToChat(Tag + "No 1v1 series in this gamemode."); return; }
    if (arg is "win" or "lose")
    {
      if (_series == null || _bots != 1 || !InSeries(p)) p.PrintToChat(Tag + "Only against a bot: \u0004/ready bot\u0001 starts that.");
      else if (_phase is not (Phase.Waiting or Phase.Live)) p.PrintToChat(Tag + "Once the map is loaded.");
      else
      {
        var me = _series.Player(p.SteamID);
        MapDone(arg == "win" ? me : 1 - me, $"{p.PlayerName} skips {_series.Now?.Map.Title}, counted as {(arg == "win" ? "won" : "lost")}");
      }
      return;
    }
    if (arg == "bot" && _series == null)
    {
      if (_starting) return;
      if (Humans().Count() > 1 && !IsAdmin(p)) { p.PrintToChat(Tag + "With others here only an admin starts a series against a bot."); return; }
      StartDraft(new[] { p.SteamID, 1ul }, new[] { p.PlayerName, "Bot" }, 1);
      return;
    }
    if (_series != null) { SayStatus(p.PrintToChat); return; }
    if (_starting) return;
    if (_ready.Remove(p.SteamID)) { Server.PrintToChatAll(Tag + $"{p.PlayerName} is not ready any more."); return; }
    _ready.Add(p.SteamID);
    if (_ready.Count < 2) { Server.PrintToChatAll(Tag + $"\u0004{p.PlayerName}\u0001 is ready for a best of {BestOf}. One more player: \u0004/ready" + (Humans().Count() == 1 ? "\u0001, or alone against a bot: \u0004/ready bot" : "")); return; }
    var two = _ready.Take(2).Select(id => Humans().FirstOrDefault(q => q.SteamID == id)).ToList();
    if (two.Any(q => q == null)) { _ready.RemoveAll(id => Humans().All(q => q.SteamID != id)); return; }
    StartDraft(two.Select(q => q!.SteamID).ToArray(), two.Select(q => q!.PlayerName).ToArray(), 0);
  }

  private void StartDraft(ulong[] ids, string[] names, int bots)
  {
    _starting = true;
    Get("/api/server/playlist", body =>
    {
      _starting = false;
      if (_series != null || !DraftOn) return;
      List<Series.PoolMap> pool = new();
      try
      {
        if (body != null && JsonDocument.Parse(body).RootElement is { ValueKind: JsonValueKind.Object } pl)
          pool = pl.GetProperty("maps").EnumerateArray().Select(e => new Series.PoolMap(e.GetProperty("map").GetString() ?? "", Title(e))).Where(m => m.Map != "").DistinctBy(m => m.Map).Take(PickCommands).ToList();
      }
      catch (Exception e) { Console.WriteLine($"[CaptureThrows] 1v1: the map list: {e.Message}"); }
      _ready.Clear();
      var bestOf = BestOf;
      if (pool.Count < Series.MapsFor(bestOf))
      {
        Server.PrintToChatAll(Tag + (body == null ? "Could not reach CS2 Manager for the maps." : $"A best of {bestOf} needs at least {Series.MapsFor(bestOf)} maps in the gamemode's list, there are {pool.Count}."));
        return;
      }
      if (Random.Shared.Next(2) == 1) { Array.Reverse(ids); Array.Reverse(names); }
      (_series, _bots, _phase) = (new Series(ids, names, pool, bestOf), bots, Phase.Draft);
      Array.Clear(_gone);
      GetPictures(pool);
      if (bots > 0) AddBots();
      if (_mapVote != null) { _mapVote.Timer?.Kill(); _mapVote = null; }
      // Out of the warmup and paused in the freeze time: the warmup text would cover the maps in the middle of the screen.
      for (var i = 0; i < 2; i++)
        if (Duelist(i) is { } p && p.Team != (i == 0 ? CsTeam.Terrorist : CsTeam.CounterTerrorist)) p.ChangeTeam(i == 0 ? CsTeam.Terrorist : CsTeam.CounterTerrorist);
      HoldMatch();
      Server.PrintToChatAll(Tag + $"Best of {bestOf}: \u0004{names[0]}\u0001 against \u0004{names[1]}\u0001. The coin says \u0004{names[0]}\u0001 picks first" + bestOf switch { 1 => $", then {names[1]}: one map each.", 3 => $": one map, then {names[1]} two, then {names[0]} one.", _ => $": one map, then {names[1]} two, {names[0]} two, {names[1]} one." }+$"");
      if (bots == 1) Server.PrintToChatAll(Tag + "Against a bot: \u0004/ready win\u0001 or \u0004/ready lose\u0001 skips a map.");
      for (var i = 0; i < pool.Count; i += 3)
        Server.PrintToChatAll(" " + string.Join("   ", Enumerable.Range(i, Math.Min(3, pool.Count - i)).Select(k => $"\u0004!{k + 1}\u0001 {Clip(pool[k].Title)}")));
      NextPick();
    });
  }

  /// <summary>Out of the warmup and paused. Again every second while maps are picked: CS2 starts the warmup anew when a side gets its first player.</summary>
  private void HoldMatch()
  {
    if (InWarmup()) Server.ExecuteCommand("mp_warmup_end");
    if (Rules() && !_rules!.MatchWaitingForResume) Server.ExecuteCommand("mp_pause_match");
  }

  private void NextPick()
  {
    var s = _series!;
    if (s.Turn >= 0)
    {
      _until = Ms + (long)VoteSeconds * 1000;
      // The bot has one map up from the start, which it picks. Keys held from before do not count as pressed.
      if (IsBot(s.Turn)) _look = s.AnyLeft(Random.Shared);
      else if (s.Taken(_look)) LookOn(1);
      _pickKeys = ulong.MaxValue;
      Server.PrintToChatAll(Tag + $"\u0004{s.Names[s.Turn]}\u0001, pick map {s.Picks.Count + 1} of {s.Maps}: \u0004A\u0001 / \u0004D\u0001 to look, \u0004USE\u0001 to pick, or type its number, e.g. \u0004!{s.AnyLeft(Random.Shared) + 1}\u0001 ({VoteSeconds:0} seconds)");
      return;
    }
    s.Draw(Random.Shared);
    Server.PrintToChatAll(Tag + "The draw decided the order " + (s.BestOf == 1 ? "(one map decides it):" : $"(first to {s.Needed} maps wins):"));
    for (var i = 0; i < s.Order.Count; i++)
      Server.PrintToChatAll($" \u0004{(i < s.BestOf ? $"{i + 1}." : "Spare:")}\u0001 {s.Order[i].Map.Title}  \u0008(picked by {s.Names[s.Order[i].By]})");
    (_phase, _until) = (Phase.Break, Ms + RevealMs);
  }

  /// <summary>!1 to !20 while maps are picked. False when that is not what the number is for.</summary>
  private bool PickNumber(CCSPlayerController p, int n)
  {
    if (_series is not { } s || _phase != Phase.Draft) return false;
    if (!InSeries(p)) return true;
    if (s.Player(p.SteamID) != s.Turn) p.PrintToChat(Tag + $"It is {s.Names[s.Turn]}'s turn.");
    else if (n > s.Pool.Count) p.PrintToChat(Tag + $"Pick 1 to {s.Pool.Count}.");
    else if (s.Taken(n - 1)) p.PrintToChat(Tag + $"\u0004{s.Pool[n - 1].Title}\u0001 is picked already.");
    else TakePick(n - 1, false);
    return true;
  }

  private void TakePick(int map, bool late)
  {
    var s = _series!;
    var name = s.Names[s.Turn];
    if (!s.Pick(map)) return;
    Server.PrintToChatAll(Tag + (late ? $"{name} ran out of time: \u0004{s.Pool[map].Title}\u0001 at random." : $"{name} picked \u0004{s.Pool[map].Title}\u0001."));
    NextPick();
  }

  // ------------------------------------------------------------------ the maps

  private string MapNo(Series s) => s.At < s.BestOf ? $"map {s.At + 1} of {s.BestOf}" : "the spare map";

  private void ChangeToMap()
  {
    if (_series is not { Now: { } now } s) return;
    (_phase, _until) = (Phase.Changing, Ms + LoadMs);
    Server.PrintToChatAll(Tag + $"Loading {MapNo(s)}: \u0004{now.Map.Title}\u0001...");
    Post("/api/server/map", JsonSerializer.Serialize(new { map = now.Map.Map }), status => Server.NextFrame(() =>
    {
      if (_series == s && status is < 200 or >= 300) EndSeries("CS2 Manager could not change the map, the series stops here.");
    }));
  }

  private void SeriesMapStarted()
  {
    (_waitSaid, _botSince, _matchRules) = (false, 0, null);
    if (_series is not { } s) { _phase = Phase.Draft; return; }
    var expected = _phase == Phase.Changing;
    if (_phase is Phase.Draft or Phase.Break or Phase.Over) { (_series, _phase) = (null, Phase.Draft); return; }
    (_phase, _until) = (Phase.Waiting, Ms + JoinMs);
    Array.Clear(_gone);
    // Someone else's map change (the manager, /map -f) ends the series; the same map once more plays it again.
    AddTimer(2f, () => Get("/api/server/playlist", body =>
    {
      if (_series != s || _phase != Phase.Waiting) return;
      try
      {
        if (body == null || JsonDocument.Parse(body).RootElement.GetProperty("map").GetString() is not { } on || on == s.Now?.Map.Map) return;
        Console.WriteLine($"[CaptureThrows] 1v1: {(expected ? "expected" : "was on")} {s.Now?.Map.Map}, the server is on {on}");
        EndSeries("The map was changed, so the series is over. \u0004/ready\u0001 starts a new one.");
      }
      catch { /* play on */ }
    }));
  }

  /// <summary>Put on a side in the warmup, a player stays dead (seen on a real server), and nobody should wait dead there.</summary>
  private void SpawnInWarmup()
  {
    if (!InWarmup()) return;
    foreach (var p in Utilities.GetPlayers().Where(q => q is { IsValid: true, IsHLTV: false, PawnIsAlive: false } && q.Connected == PlayerConnectedState.Connected && q.Team is (CsTeam.Terrorist or CsTeam.CounterTerrorist)).ToList()) p.Respawn();
  }

  private void DuelTick()
  {
    if (!DraftOn)
    {
      _ready.Clear();
      if (_series != null) EndSeries("This gamemode has no 1v1 series any more, the series stops here.");
      return;
    }
    if (!_entitiesReady && _phase != Phase.Changing) return;
    SpawnInWarmup();
    if (_series is not { } s) { Nag(); return; }
    var now = Ms;
    if (DuelShown) HoldMatch();
    switch (_phase)
    {
      case Phase.Draft:
        for (var i = 0; i < 2; i++)
          if (!IsBot(i) && Duelist(i) == null) { EndSeries($"{s.Names[i]} left. \u0004/ready\u0001 starts again."); return; }
        if (IsBot(s.Turn) && now >= _until - (long)VoteSeconds * 1000 + BotPickMs) TakePick(s.Taken(_look) ? s.AnyLeft(Random.Shared) : _look, false);
        else if (now >= _until) TakePick(s.AnyLeft(Random.Shared), true);
        break;
      case Phase.Break:
        if (now >= _until) ChangeToMap();
        break;
      case Phase.Changing:
        if (now >= _until) MapDone(-1, $"{s.Now?.Map.Title} did not load");
        break;
      case Phase.Waiting: WaitForBoth(s, now); break;
      case Phase.Live: WatchMatch(s, now); break;
      case Phase.Over:
        if (now < _until) break;
        // A fresh map (the one just played) puts everyone back in the warmup.
        var last = s.Order.ElementAtOrDefault(Math.Max(0, s.At - 1))?.Map.Map;
        _series = null;
        if (last != null) Post("/api/server/map", JsonSerializer.Serialize(new { map = last }));
        break;
    }
  }

  /// <summary>In the warmup on a new map: both on their sides, then the match at once.</summary>
  private void WaitForBoth(Series s, long now)
  {
    OthersWatch();
    if (_bots > 0 && WaitForBots(now)) return;
    var set = true;
    for (var i = 0; i < 2; i++)
    {
      _side[i] = Side(i);
      if (In(i) is not { } p) set = false;
      else if (p.Team != _side[i]) { p.ChangeTeam(_side[i]); set = false; }
    }
    if (!set)
    {
      if (!_waitSaid && (In(0) == null) != (In(1) == null))
      {
        _waitSaid = true;
        Server.PrintToChatAll(Tag + $"Waiting for \u0004{s.Names[In(0) == null ? 0 : 1]}\u0001: the match starts as soon as they are in.");
      }
      if (now < _until) return;
      var (a, b) = (In(0) != null, In(1) != null);
      if (a == b) EndSeries("Nobody came back, the series stops here.");
      else Forfeit(s, a ? 1 : 0, "did not come back");
      return;
    }
    Server.PrintToChatAll(Tag + $"{char.ToUpperInvariant(MapNo(s)[0])}{MapNo(s)[1..]}: \u0004{s.Now!.Map.Title}\u0001. {s.Names[s.StartsCt]} starts as CT.");
    StartMatch(s);
  }

  /// <summary>True while a bot is missing. Bots cannot join a map without a navigation mesh: the player looks around there and skips it.</summary>
  private bool WaitForBots(long now)
  {
    if (Enumerable.Range(0, 2).All(i => !IsBot(i) || In(i) != null)) { _botSince = 0; return false; }
    for (var i = 0; i < 2; i++)
      if (!IsBot(i) && In(i) is { } p && p.Team != Side(i)) p.ChangeTeam(Side(i));
    if (_botSince == 0) _botSince = now;
    if (now >= _until && _bots == 1 && !Enumerable.Range(0, 2).Any(i => !IsBot(i) && In(i) != null)) { EndSeries("Nobody came back, the series stops here."); return true; }
    if (_botSince < 0 || now - _botSince < NoBotMs || (_bots == 1 && !Enumerable.Range(0, 2).Any(i => !IsBot(i) && In(i) != null))) return true;
    _botSince = -1;
    Server.PrintToChatAll(Tag + "Bots cannot play on this map (it has no navigation mesh; players can). Look around, then \u0004/ready win\u0001 or \u0004/ready lose\u0001 goes on.");
    return true;
  }

  private CsTeam Side(int i) => _series?.StartsCt == i ? CsTeam.CounterTerrorist : CsTeam.Terrorist;

  private void StartMatch(Series s)
  {
    _phase = Phase.Live;
    Array.Clear(_gone);
    RunSettings();
    Server.ExecuteCommand("mp_timelimit 0");
    Server.ExecuteCommand("mp_winlimit 0");
    AddTimer(0.6f, () =>
    {
      if (_series != s || _phase != Phase.Live) return;
      KeepRules();
      _guardUntil = Ms + GuardMs;
      Server.ExecuteCommand(InWarmup() ? "mp_warmup_end" : "mp_restartgame 1");
      Server.PrintToChatAll(Tag + $"\u0004{s.Names[0]} {s.Wins[0]} - {s.Wins[1]} {s.Names[1]}\u0001: good luck!");
    }, TimerFlags.STOP_ON_MAPCHANGE);
  }

  private void KeepRules() => _matchRules = MatchCvars.Select(n => (n, v: CvarNumber(n))).Where(x => x.v != null).ToDictionary(x => x.n, x => x.v!.Value);

  private void WatchMatch(Series s, long now)
  {
    if (_matchRules != null && now < _guardUntil)
    {
      foreach (var (n, v) in _matchRules)
        if (Changed(n, v) is { } theirs) { SetNumber(n, v); Console.WriteLine($"[CaptureThrows] 1v1: the map set {n} to {Num(theirs)}, back to {Num(v)}"); }
    }
    OthersWatch();
    for (var i = 0; i < 2; i++)
    {
      var p = In(i);
      if (p?.Team is CsTeam.Terrorist or CsTeam.CounterTerrorist)
      {
        _side[i] = p.Team;
        if (_gone[i] == 0) continue;
        _gone[i] = 0;
        Server.PrintToChatAll(Tag + $"{s.Names[i]} is back.");
        if (_gone[1 - i] == 0) Server.ExecuteCommand("mp_unpause_match");
      }
      else if (p != null) p.ChangeTeam(In(1 - i) is { Team: CsTeam.Terrorist or CsTeam.CounterTerrorist } o ? Other(o.Team) : _side[i]);
      else if (_bots == 1 && IsBot(i)) { if (now / 1000 % 5 == 0) AddBots(); }
      else if (_gone[i] == 0)
      {
        _gone[i] = now;
        Server.ExecuteCommand("mp_pause_match");
        Server.PrintToChatAll(Tag + $"{s.Names[i]} left: the match pauses after this round, {BackMs / 60000} minutes to come back.");
      }
      else if (now - _gone[i] >= BackMs)
      {
        if (_gone[1 - i] != 0) EndSeries("Nobody came back, the series stops here.");
        else Forfeit(s, i, "did not come back");
        return;
      }
    }
  }

  private void MatchOver()
  {
    if (_series is not { } s || _phase != Phase.Live) return;
    var score = Utilities.FindAllEntitiesByDesignerName<CCSTeam>("cs_team_manager").Where(t => t.TeamNum is 2 or 3).ToDictionary(t => (CsTeam)t.TeamNum, t => t.Score);
    var side = Enumerable.Range(0, 2).Select(i => Duelist(i) is { Team: CsTeam.Terrorist or CsTeam.CounterTerrorist } p ? p.Team : CsTeam.None).ToArray();
    if (side[0] == CsTeam.None) side[0] = side[1] == CsTeam.None ? _side[0] : Other(side[1]);
    side[1] = Other(side[0]);
    var (a, b) = (score.GetValueOrDefault(side[0]), score.GetValueOrDefault(side[1]));
    var title = s.Now?.Map.Title;
    Console.WriteLine($"[CaptureThrows] 1v1: {title} over: CT {score.GetValueOrDefault(CsTeam.CounterTerrorist)}, T {score.GetValueOrDefault(CsTeam.Terrorist)}; player 1 ends as {side[0]}: {a} - {b}");
    if (a == b) MapDone(-1, $"{title} ended level, {a}-{b}");
    else MapDone(a > b ? 0 : 1, $"\u0004{s.Names[a > b ? 0 : 1]}\u0001 wins {title} {Math.Max(a, b)}-{Math.Min(a, b)}");
  }

  /// <summary>The map is decided (<paramref name="winner"/> -1: it counts for nobody): the next one, or the result.</summary>
  private void MapDone(int winner, string what)
  {
    var s = _series!;
    var over = s.MapDone(winner);
    Server.PrintToChatAll(Tag + what + $". Maps: \u0004{s.Names[0]} {s.Wins[0]} - {s.Wins[1]} {s.Names[1]}\u0001.");
    if (over) { SeriesOver(s); return; }
    (_phase, _until) = (Phase.Break, Ms);   // on to it at once, before CS2's podium
    Server.PrintToChatAll(Tag + $"Next, {MapNo(s)}: \u0004{s.Now!.Map.Title}\u0001.");
  }

  private void Forfeit(Series s, int loser, string why)
  {
    s.Forfeit(loser);
    Server.PrintToChatAll(Tag + $"{s.Names[loser]} {why}.");
    Server.ExecuteCommand("mp_unpause_match");
    SeriesOver(s);
  }

  private void SeriesOver(Series s)
  {
    Server.PrintToChatAll(Tag + (s.Leader < 0 ? "The series ends level." : $"\u0004{s.Names[s.Leader]}\u0001 wins the best of {s.BestOf}!") + " Back to the warmup in 15 seconds: \u0004/ready\u0001 for a new one.");
    (_phase, _until) = (Phase.Over, Ms + OverMs);
  }

  /// <summary>Stops the series where it is: back to the warmup.</summary>
  private void EndSeries(string why)
  {
    (_series, _matchRules, _phase) = (null, null, Phase.Draft);
    Server.PrintToChatAll(Tag + why);
    Server.ExecuteCommand("mp_unpause_match");
    if (!DraftOn) return;
    RunSettings();
    Server.ExecuteCommand("mp_warmup_start");
  }

  /// <summary>/c: an admin stops the series, the two players only while they pick; someone who is ready is not any more.</summary>
  private bool CancelSeries(CCSPlayerController p)
  {
    if (_series == null)
    {
      if (!_ready.Contains(p.SteamID)) return false;
      Ready(p);
      return true;
    }
    if (_phase == Phase.Over) return false;
    if (!IsAdmin(p) && !(_phase == Phase.Draft && InSeries(p)))
    {
      if (!InSeries(p)) return false;
      p.PrintToChat(Tag + "Only an admin can stop the series now.");
      return true;
    }
    EndSeries($"{p.PlayerName} stopped the series. \u0004/ready\u0001 starts a new one.");
    return true;
  }

  // ------------------------------------------------------------------ what the players see

  private static string Clip(string t) => t.Length > 22 ? t[..21] + "…" : t;

  private void Nag()
  {
    if (Ms < _nextNag) return;
    var here = Humans().Count();
    _nextNag = Ms + (here > 1 ? 45_000 : 120_000);
    if (here > 0 && _ready.Count == 0) Server.PrintToChatAll(Tag + $"Best of {BestOf}: two players type \u0004/ready\u0001, then pick the maps." + (here == 1 ? " Alone: \u0004/ready bot\u0001." : ""));
  }

  private void SayStatus(Action<string> say)
  {
    var s = _series!;
    say(Tag + $"Best of {s.BestOf}: \u0004{s.Names[0]} {s.Wins[0]} - {s.Wins[1]} {s.Names[1]}\u0001" + (_phase == Phase.Draft ? $", {s.Names[s.Turn]} picks map {s.Picks.Count + 1} of {s.Maps}." : "."));
    for (var i = 0; i < s.Order.Count; i++)
      say($" \u0004{(i < s.BestOf ? $"{i + 1}." : "Spare:")}\u0001 {s.Order[i].Map.Title}" + (i == s.At && !s.Over ? "  (now)" : ""));
  }

  /// <summary>While maps are picked and after the draw. Not after a map: centre text brings CS2's round panel up behind the podium.</summary>
  private bool DuelShown => _series is { At: 0 } && _phase is Phase.Draft or Phase.Break;

  /// <summary>The Workshop pictures of the maps, from the manager (it only passes on Steam's own addresses). Without one the names do.</summary>
  private void GetPictures(List<Series.PoolMap> pool)
  {
    _look = 0;
    _pictures.Clear();
    var ids = pool.Select(m => m.Map).Where(m => m.All(char.IsAsciiDigit)).ToList();
    if (ids.Count == 0) return;
    Get("/api/workshop/details?ids=" + string.Join(",", ids), body =>
    {
      try
      {
        if (body == null || JsonDocument.Parse(body).RootElement is not { ValueKind: JsonValueKind.Object } all) return;
        foreach (var e in all.EnumerateObject())
          if (e.Value.TryGetProperty("preview", out var v) && v.GetString() is { Length: > 0 } url && url.All(c => char.IsAsciiLetterOrDigit(c) || "/:.-_?=%".Contains(c)))
            _pictures[e.Name] = url.Split('?')[0];
      }
      catch (Exception e) { Console.WriteLine($"[CaptureThrows] 1v1: the pictures: {e.Message}"); }
    });
  }

  /// <summary>The picture as centre text: that draws it at its own size, so Steam is asked for the size it should have.
  /// CS2 gives it about 28 less height than it has, whatever its size, so the text below would be behind it: an empty line of normal text makes up for that.</summary>
  private string Picture(string map, int w, int h) =>
    _pictures.TryGetValue(map, out var url) ? $"<img src='{url}?imw={w}&imh={h}&ima=fit&impolicy=Letterbox&letterbox=true'><br>&nbsp;<br>" : "";

  /// <summary>The next map nobody picked yet, forwards or back.</summary>
  private void LookOn(int step)
  {
    if (_series is not { } s || s.Turn < 0) return;
    var n = s.Pool.Count;
    do _look = ((_look + step) % n + n) % n; while (s.Taken(_look));
  }

  /// <summary>Every tick: A and D look through the maps, USE (E unless rebound; a server cannot see a player's keys) picks the one on the screen (once per press).</summary>
  private void PickByKeys(Series s)
  {
    if (_phase != Phase.Draft || s.Turn < 0 || IsBot(s.Turn) || Duelist(s.Turn) is not { } p) return;
    var keys = (ulong)p.Buttons;
    var pressed = keys & ~_pickKeys;
    _pickKeys = keys;
    if ((pressed & (ulong)PlayerButtons.Use) != 0 && !s.Taken(_look)) TakePick(_look, false);
    else if ((pressed & (ulong)PlayerButtons.Moveleft) != 0) LookOn(-1);
    else if ((pressed & (ulong)PlayerButtons.Moveright) != 0) LookOn(1);
  }

  /// <summary>Every tick; the middle of the screen while maps are picked and drawn, 8 times a second.</summary>
  private void DuelHud()
  {
    if (!DuelShown || _series is not { } s) return;
    PickByKeys(s);
    if (_hudTicks % 8 != 0) return;
    var left = Math.Max(0, (_until - Ms + 999) / 1000);
    const string small = "<font class='fontSize-s'>", grey = "<font class='fontSize-s' color='#aaa'>";
    // CS2 cuts the panel off at about 180 high: a 160x90 picture leaves room for a line above and two small ones below.
    if (_phase == Phase.Draft && s.Turn >= 0)
    {
      var map = s.Pool[_look];
      var html = $"<font class='fontSize-s' color='#ffb000'>{Html(Clip(s.Names[s.Turn]))}</font>{small} picks map {s.Picks.Count + 1} of {s.Maps}</font> {grey}{left}</font><br>"
        + Picture(map.Map, 160, 90) + $"<font class='fontSize-s' color='#9f9'>!{_look + 1}</font> {small}{Html(Clip(map.Title))}</font><br>";
      foreach (var p in Humans())
        p.PrintToCenterHtml(html + grey + (s.Player(p.SteamID) == s.Turn ? "[A] [D] look &nbsp; [USE] pick" : $"{s.Pool.Count - s.Picks.Count} maps left") + "</font>", 1);
      return;
    }
    if (s.Now is not { } next) return;
    var text = $"<font color='#ffb000'>Map 1: {Html(Clip(next.Map.Title))}</font> <font color='#aaa'>{left}</font><br>" + Picture(next.Map.Map, 160, 90)
      + grey + string.Join("<br>", s.Order.Skip(1).Take(Math.Min(2, s.BestOf - 1)).Select((k, n) => $"{n + 2}. {Html(Clip(k.Map.Title))}")) + "</font>";
    foreach (var p in Humans()) p.PrintToCenterHtml(text, 1);
  }

  // ------------------------------------------------------------------ testing without players

  private void SeriesTest(CCSPlayerController? p, CommandInfo i)
  {
    if (p != null) return;
    var arg = i.GetArg(1);
    var n = int.TryParse(i.GetArg(2), out var v) ? v : 0;
    if (arg == "html")   // what the centre of the screen takes, for 20 seconds
    {
      var text = i.GetArg(2);
      var t = AddTimer(0.1f, () => { foreach (var q in Humans()) q.PrintToCenterHtml(text, 1); }, TimerFlags.REPEAT | TimerFlags.STOP_ON_MAPCHANGE);
      AddTimer(20f, () => t.Kill(), TimerFlags.STOP_ON_MAPCHANGE);
      return;
    }
    if (arg == "bots" && _series == null && !_starting) StartDraft(new ulong[] { 1, 2 }, new[] { "Bot 1", "Bot 2" }, 2);
    else if (_series is { } s)
    {
      if (arg == "pick" && _phase == Phase.Draft && n >= 1 && n <= s.Pool.Count && !s.Taken(n - 1)) TakePick(n - 1, false);
      else if (arg == "win" && _phase == Phase.Live) MapDone(n - 1, $"Test: {(n is 1 or 2 ? s.Names[n - 1] : "nobody")} wins {s.Now?.Map.Title}");
      else if (arg == "stop") EndSeries("Test: stopped.");
    }
    foreach (var q in Utilities.GetPlayers().Where(q => q is { IsValid: true, IsBot: true, IsHLTV: false }))
      Console.WriteLine($"[CaptureThrows] 1v1: slot {q.Slot} {q.Team}, alive {q.PawnIsAlive}: {string.Join(" ", q.PlayerPawn.Value?.WeaponServices?.MyWeapons.Select(w => w.Value?.DesignerName.Replace("weapon_", "")) ?? Array.Empty<string>())}");
    Console.WriteLine($"[CaptureThrows] 1v1: draft {DraftOn}, ready {_ready.Count}, " + (_series is not { } x ? "no series" :
      $"{_phase} {Math.Max(0, _until - Ms) / 1000} s, warmup {InWarmup()}, paused {(Rules() ? _rules!.MatchWaitingForResume : false)}, freeze {(Rules() ? _rules!.FreezePeriod : false)}, "
      + $"{x.Names[0]} {x.Wins[0]} - {x.Wins[1]} {x.Names[1]}, sides {Duelist(0)?.Team} / {Duelist(1)?.Team}, on {x.Now?.Map.Title} ({x.At}), picks {string.Join(", ", x.Picks.Select(k => $"{k.Map.Title} by {k.By + 1}"))}; order {string.Join(", ", x.Order.Select(k => k.Map.Title))}; pictures {_pictures.Count} of {x.Pool.Count}, looking at {_look + 1}"));
  }
}
