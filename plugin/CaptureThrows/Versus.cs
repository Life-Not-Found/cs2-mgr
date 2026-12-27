using System.Text.Json;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Commands;
using CounterStrikeSharp.API.Modules.Cvars;
using CounterStrikeSharp.API.Modules.Timers;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>
/// The Versus gamemode: a best of 1, 3 or 5 (cs2m_best_of) between two teams of 1 to 5 players (cs2m_team_size), with
/// cs2m_draft 1: the map list says "the teams pick the maps". In the warmup the players type /ready: in 1v1 the first two
/// play, with more the first ones ready on each side are its team. A coin decides who picks first; the teams pick
/// maps from the gamemode's list by their Workshop pictures (A / D, USE) or by number (!3); teammates vote,
/// most votes win and a tie is drawn. A draw
/// decides the order (Series.cs has the rules). The manager changes the maps, so Workshop maps work like any other. On each
/// map the plugin waits for everyone, puts them on their sides, runs the gamemode's settings again (Workshop maps set their
/// own) and starts the match; it reads the winner at the match end. Everyone else watches. Someone who leaves has
/// cs2m_wait_minutes to come back; then the players vote: wait longer, play on without them, or give up. With
/// cs2m_random_maps the maps are drawn instead of picked. Tournament.cs plays series after series. /ready bot
/// fills the empty places with bots, to try it alone: a team of bots picks at random, and an admin's /skip win or /skip lose skips a map.
/// /fill puts bots in the free places of one side's team, cs2m_fill_teams in those of every team with a player in it. Such a bot
/// has no vote. With bots in it a series leaves out the maps they cannot play on.
/// CS2's own map veto was no way: it only takes names from a list of Valve's maps built into the server.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private enum Phase { Draft, Break, Changing, Waiting, Live, Over }

  private const int PickCommands = 20;   // !1 to !20
  private const long RevealMs = 5_000, OverMs = 5_000, TourOverMs = 3_000;   // the last two: after a series that did not end with a match
  private const long EndedMs = 30_000;      // CS2's own restart after a match is given this long
  private const long LoadMs = 240_000;     // for the server to get the map (a Workshop download)
  private const long JoinMs = 300_000;     // for the players to get it too
  private const long BotPickMs = 3_000;    // a bot takes this long to pick
  private const long NoBotMs = 20_000;     // no bot by then: the map has no navigation mesh
  private const long FillMs = 10_000;      // before bots take free places by themselves, while others are on who could play
  private const long GuardMs = 15_000;     // after a start (and 5 s into each round): put back what the map changes

  public FakeConVar<string> DraftCvar = new("cs2m_draft", "Versus: two teams pick their maps (1/0; CS2//MGR sets it from the map list)", "0");
  public FakeConVar<string> BestOfCvar = new("cs2m_best_of", "Versus: best of 1, 3 or 5 maps (from the next series on)", "3");
  private int BestOf => CvarInt(BestOfCvar, 3) is var n && n is 1 or 5 ? n : 3;
  public FakeConVar<string> TeamSizeCvar = new("cs2m_team_size", "Versus: players per team, 1 to 5 (from the next series on)", "1");
  private int TeamSize => Math.Clamp(CvarInt(TeamSizeCvar, 1), 1, 5);
  private bool DraftOn => CvarInt(DraftCvar, 0) == 1;
  public FakeConVar<string> RandomMapsCvar = new("cs2m_random_maps", "Versus: the maps are drawn, nobody picks (1/0)", "0");
  private bool RandomMaps => CvarInt(RandomMapsCvar, 0) == 1;
  public FakeConVar<string> FillCvar = new("cs2m_fill_teams", "Versus: bots take the free places of a team that is short of players (1/0)", "0");
  private bool FillTeams => TeamSize > 1 && CvarInt(FillCvar, 0) == 1;
  public FakeConVar<string> WaitCvar = new("cs2m_wait_minutes", "Versus: minutes to wait for a missing player, then the players vote (1 to 15)", "3");
  private long _waitTest;
  private long WaitMs => _waitTest > 0 ? _waitTest : Math.Clamp(CvarInt(WaitCvar, 3), 1, 15) * 60_000L;

  private Series? _series;
  private Phase _phase;
  private long _until;                                   // when the phase's time is up
  private bool _waitSaid;                                // Waiting: said who is missing
  private bool _ended;                                   // Over: the match was played to its end, CS2 restarts it by itself
  private bool _starting;                                // the map list is being fetched
  private int _bots;                                     // players who are bots
  private long _botSince;                                // Waiting: no bot yet since; -1 = told that none can join
  private readonly Dictionary<string, string> _pictures = new();   // a pool map -> the web address of its Workshop picture
  private int _look;                                     // the map of the pool on the screen while bots pick, and where players start to look
  private readonly Dictionary<ulong, int> _lookAt = new();       // the map each player looks at
  private readonly Dictionary<ulong, int> _pickVotes = new();        // this pick's votes of the team
  private bool _botsVote;                                // console test: bots do not pick by themselves, the console votes for them
  private readonly Dictionary<ulong, ulong> _pickKeys = new();   // the picking players' keys a tick ago
  private readonly List<ulong> _ready = new();
  private readonly HashSet<CsTeam> _fill = new();              // sides whose free places go to bots (/fill)
  private long _fillAt;                                  // when they go to bots by themselves
  private readonly Dictionary<ulong, long> _joined = new();   // fully in the game on this map, since
  private readonly Dictionary<ulong, string> _who = new();       // the players' names
  private readonly Dictionary<ulong, long> _gone = new();        // left in the match, when: the match waits for them
  private readonly Dictionary<ulong, int> _botIs = new();        // which bot (UserId) plays under a bot number
  private readonly HashSet<ulong> _without = new();              // did not come back in time: their team plays on without them
  private readonly CsTeam[] _side = new CsTeam[2];
  private Dictionary<string, float>? _matchRules;        // what the match started with, put back while the map may change it (_guardUntil)
  private long _guardUntil;
  private long _nextNag;
  private readonly HashSet<ulong> _told = new();      // was told how to take part

  /// Settings a Workshop map may set for its own game.
  private static readonly string[] MatchCvars =
  {
    "mp_maxrounds", "mp_overtime_enable", "mp_overtime_maxrounds", "mp_match_can_clinch", "mp_halftime", "mp_halftime_duration", "mp_min_halftime_duration", "mp_timelimit", "mp_winlimit",
    "mp_roundtime", "mp_roundtime_defuse", "mp_roundtime_hostage", "mp_freezetime", "mp_ignore_round_win_conditions",
    "mp_respawn_on_death_ct", "mp_respawn_on_death_t", "sv_cheats", "bot_quota",
  };

  private static long Ms => Environment.TickCount64;

  private void LoadVersus()
  {
    AddCommand("css_ready", "Versus: ready for a series (again: not ready); while one runs: the score", (p, i) => Cmd(p, i, () => Ready(p!, Arg(i).ToLowerInvariant())));
    AddCommand("css_fill", "Versus: bots in the free places of your team (again: without)", (p, i) => Cmd(p, i, () => Fill(p!)));
    AddCommand("css_skip", "Versus: skip a map or match with bots in it (admins)", (p, i) => Cmd(p, i, () => Skip(p!, Arg(i).ToLowerInvariant())));
    AddCommand("css_cs2m_series", "CS2//MGR: the versus series, for testing (server console only): bots [vote] | fill | vote <player 1-10> <n> | pick <n> | win 1|2|0 | stop | gone <n> | here <n> | real | watch | wait <s> | answer <n> <1-3> (bots as players who left or stay) | crowd (a watcher still loads) | html \"<centre text>\"", SeriesTest);
    AddCommandListener("jointeam", OnJoinTeam, HookMode.Pre);
    RegisterEventHandler<EventPlayerConnectFull>((e, _) => { if (e.Userid is { IsValid: true, IsBot: false } p) _joined[p.SteamID] = Ms; return HookResult.Continue; });
    RegisterEventHandler<EventPlayerDisconnect>((e, _) =>
    {
      if (e.Userid is { IsValid: true, IsBot: false } p) { _joined.Remove(p.SteamID); _ready.Remove(p.SteamID); _told.Remove(p.SteamID); _watching.Remove(p.SteamID); _roams.Remove(p.SteamID); }
      return HookResult.Continue;
    });
    RegisterEventHandler<EventCsWinPanelMatch>((_, _) => { MatchOver(); return HookResult.Continue; });
    // Maps that set their rules do it at the start of a round. What changed by the end of one was the manager, and stays.
    RegisterEventHandler<EventRoundStart>((_, _) => { RoundViews(); if (_phase == Phase.Live && _matchRules != null) _guardUntil = Math.Max(_guardUntil, Ms + 5000); return HookResult.Continue; });
    RegisterEventHandler<EventRoundEnd>((_, _) => { if (_series != null && _phase == Phase.Live && _matchRules != null && Ms > _guardUntil) KeepRules(); return HookResult.Continue; });
    LoadTournament();
    RegisterListener<Listeners.OnMapStart>(_ =>
    {
      _ask = null;
      _roomFor = 0;
      _joined.Clear();
      _watching.Clear();
      _roams.Clear();
      _viewSaid.Clear();
      _fill.Clear();
      if (_series == null) _told.Clear();   // a new gamemode, or the warmup: said again
      _ready.Clear();
      _botIs.Clear();
      // Workshop maps set their own rules as they load, bots included: the gamemode's again, for the warmup.
      if (DraftOn) AddTimer(1.5f, () => { if (DraftOn && _phase != Phase.Live) RunSettings(); }, TimerFlags.STOP_ON_MAPCHANGE);
      SeriesMapStarted();
    });
    AddTimer(1f, VersusTick, TimerFlags.REPEAT);
  }

  // ------------------------------------------------------------------ players

  /// <summary>Bots play under small numbers instead of a Steam ID (a tournament has more than one team of them).</summary>
  private static bool IsBotNumber(ulong id) => id is > 0 and <= 200;

  /// <summary>Console test: bots that count as players, here (true) or gone (false).</summary>
  private readonly Dictionary<ulong, bool> _acting = new();

  private bool IsBot(ulong id) => IsBotNumber(id) && !_acting.ContainsKey(id);

  private bool OnlyBots(int team) => _series != null && _series.Teams[team].All(IsBot);

  private IEnumerable<ulong> Everyone => _series?.Teams.SelectMany(t => t) ?? Array.Empty<ulong>();

  private string Who(ulong id) => _who.GetValueOrDefault(id, "A player");

  /// <summary>The gamemode's settings once more, and the bots of the series (the settings leave none).</summary>
  private void RunSettings()
  {
    Server.ExecuteCommand("exec cs2m/active.cfg");
    // The file's lines run after this frame's commands: its bot_quota 0 would undo ours.
    if (_series is { } s && _bots > 0) AddTimer(0.3f, () => { if (_series == s) AddBots(); }, TimerFlags.STOP_ON_MAPCHANGE);
  }

  private void AddBots()
  {
    if (Everyone.All(IsBot)) Server.ExecuteCommand("bot_join_after_player 0");   // a console test, nobody on
    Server.ExecuteCommand("bot_quota_mode normal");
    Server.ExecuteCommand($"bot_quota {_bots}");
  }

  /// <summary>A player of the series, when connected.</summary>
  private CCSPlayerController? Member(ulong id) => _acting.TryGetValue(id, out var here) && !here ? null : !IsBotNumber(id) ? Humans().FirstOrDefault(q => q.SteamID == id)
    : _botIs.TryGetValue(id, out var user) ? Bots().FirstOrDefault(q => q.UserId == user) : null;

  private static IEnumerable<CCSPlayerController> Bots() => Utilities.GetPlayers().Where(q => q is { IsValid: true, IsBot: true, IsHLTV: false });

  /// <summary>Gives each bot of the series a real one. The gamemode's settings kick them and new ones come: those take over
  /// the free places, on the side their team is on now.</summary>
  private void SeatBots()
  {
    if (_series == null || _bots == 0) return;
    for (var t = 0; t < 2; t++)
      foreach (var id in _series.Teams[t].Where(id => IsBotNumber(id) && _acting.GetValueOrDefault(id, true) && Member(id) == null))
      {
        if (Bots().FirstOrDefault(q => !_botIs.ContainsValue(q.UserId ?? -1)) is not { UserId: { } user } bot) return;
        var side = SideNow(t) ?? (SideNow(1 - t) is { } o ? Other(o) : _side[t]);
        _botIs[id] = user;
        if (_phase == Phase.Live && side != CsTeam.None && bot.Team != side) bot.SwitchTeam(side);
      }
  }

  /// <summary>Connected and done loading: a team change before that is lost.</summary>
  private CCSPlayerController? In(ulong id)
  {
    if (Member(id) is not { } p) return null;
    return IsBot(id) || p.Team is CsTeam.Terrorist or CsTeam.CounterTerrorist || (_joined.TryGetValue(p.SteamID, out var at) && Ms - at >= 1500) ? p : null;
  }

  /// <summary>The side a team is on now (they change at half time); null when nobody of it is on one.</summary>
  private CsTeam? SideNow(int team) => _series!.Teams[team].Select(Member).Where(p => p?.Team is CsTeam.Terrorist or CsTeam.CounterTerrorist)
    .GroupBy(p => p!.Team).OrderByDescending(g => g.Count()).FirstOrDefault()?.Key;

  private static CsTeam Other(CsTeam t) => t == CsTeam.Terrorist ? CsTeam.CounterTerrorist : CsTeam.Terrorist;

  private bool InSeries(CCSPlayerController p) => _series != null && !p.IsBot && _series.Team(p.SteamID) >= 0;

  /// <summary>Everyone who is not playing watches, also who just came in and still has the team menu open.</summary>
  private void OthersWatch()
  {
    foreach (var q in Humans().Where(q => !InSeries(q) && q.Team != CsTeam.Spectator && In(q.SteamID) != null).ToList()) q.ChangeTeam(CsTeam.Spectator);
  }

  private readonly Dictionary<ulong, uint> _watching = new();   // spectators who have had a player on their screen since the last (re)start of a round, and whom (his pawn)
  private readonly HashSet<ulong> _roams = new();      // and who left that view to fly around
  private readonly Dictionary<ulong, string> _viewSaid = new();
  private long _viewsSettle;   // flying around before this is not a choice: a round just (re)started
  private bool _newViews;      // a match starts: everyone gets a player's view, whatever the server believes they see

  /// <summary>A round that (re)starts may leave spectators at a fixed spot or in the air: they are looked at again.</summary>
  private void RoundViews()
  {
    if (!DraftOn) return;
    _watching.Clear();
    _viewsSettle = Ms + 4000;
    AddTimer(0.2f, () =>
    {
      if (!DraftOn) return;
      ShowSomeone(Humans(), _newViews);
      if (_phase == Phase.Live) _newViews = false;
    }, TimerFlags.STOP_ON_MAPCHANGE);
  }

  /// <summary>A new spectator stands at a fixed spot of the map until they press a key. They get a player's view to begin
  /// with, the match's players first. Who then chooses to fly around does so until they take a player's view again; CS2 also puts
  /// them in the air when the player they watch goes (the bots are kicked and join again as a match starts): that is no choice.</summary>
  private void ShowSomeone(IEnumerable<CCSPlayerController> all, bool anew = false)
  {
    foreach (var q in all)
    {
      if (q.Team != CsTeam.Spectator) { _watching.Remove(q.SteamID); _roams.Remove(q.SteamID); continue; }
      if (q.Pawn.Value is not { IsValid: true, ObserverServices: { } eyes } pawn) continue;
      var sees = $"mode {eyes.ObserverMode}, {(eyes.ObserverTarget.Value is { IsValid: true } ? "a target" : "no target")}";
      if (_viewSaid.GetValueOrDefault(q.SteamID) != sees) Console.WriteLine($"[CaptureThrows] spectator in slot {q.Slot}: {_viewSaid[q.SteamID] = sees}");
      if (!anew && eyes.ObserverMode is (byte)ObserverMode_t.OBS_MODE_IN_EYE or (byte)ObserverMode_t.OBS_MODE_CHASE && eyes.ObserverTarget.Value is { IsValid: true }) { _watching[q.SteamID] = eyes.ObserverTarget.Raw; _roams.Remove(q.SteamID); continue; }
      if (eyes.ObserverMode == (byte)ObserverMode_t.OBS_MODE_ROAMING && _watching.Remove(q.SteamID, out var had) && Ms > _viewsSettle
          && Utilities.GetPlayers().Any(x => x is { IsValid: true, PawnIsAlive: true } && x.PlayerPawn.Raw == had)) _roams.Add(q.SteamID);
      if (!anew && _roams.Contains(q.SteamID)) continue;
      var alive = Utilities.GetPlayers().Where(x => x is { IsValid: true, IsHLTV: false, PawnIsAlive: true } && OnASide(x) && x.PlayerPawn.IsValid).OrderBy(x => x.IsBot).ThenByDescending(InSeries).ToList();
      if (alive.Count == 0) continue;   // looked at again in a second
      Console.WriteLine($"[CaptureThrows] spectator in slot {q.Slot} without a view (mode {eyes.ObserverMode}, target {(eyes.ObserverTarget.Value is { IsValid: true } ? "set" : "none")}): shown slot {alive[0].Slot}");
      eyes.ObserverMode = (byte)ObserverMode_t.OBS_MODE_IN_EYE;
      eyes.ObserverLastMode = ObserverMode_t.OBS_MODE_IN_EYE;
      eyes.ObserverTarget.Raw = alive[0].PlayerPawn.Raw;
      Utilities.SetStateChanged(pawn, "CBasePlayerPawn", "m_pObserverServices");
    }
  }

  private HookResult OnJoinTeam(CCSPlayerController? p, CommandInfo i)
  {
    if (p is not { IsValid: true, IsBot: false } || !DraftOn || _series == null || (_phase is Phase.Draft && _tourMatch == null)) return HookResult.Continue;
    if (InSeries(p)) { p.PrintToChat(Tag + "The series puts you on your side."); return HookResult.Handled; }
    if (i.GetArg(1) == "1") return HookResult.Continue;
    p.PrintToChat(Tag + $"\u0004{_series.Names[0]}\u0001 and \u0004{_series.Names[1]}\u0001 are playing a best of {_series.BestOf}: you watch until it is over.");
    Server.NextFrame(() => { if (p.IsValid) p.ChangeTeam(CsTeam.Spectator); });
    return HookResult.Handled;
  }

  // ------------------------------------------------------------------ ready and the picks

  private void Ready(CCSPlayerController p, string arg = "")
  {
    if (!DraftOn) { p.PrintToChat(Tag + "No versus series in this gamemode."); return; }
    if (TournamentOn && _series == null)
    {
      if (arg == "bot") p.PrintToChat(Tag + "This gamemode plays a tournament: \u0004/start bots\u0001 fills it with bots.");
      else Join(p, "");
      return;
    }
    if (arg == "bot" && _series == null)
    {
      if (_starting) return;
      if (Humans().Count() > 1 && !IsAdmin(p)) { p.PrintToChat(Tag + "With others here only an admin starts a series with bots."); return; }
      if (TeamSize > 1 && !OnASide(p)) { p.PrintToChat(Tag + "Join a side first: that is your team."); return; }
      if (!_ready.Contains(p.SteamID)) _ready.Insert(0, p.SteamID);
      _botsVote = false;
      StartDraft(ReadyTeams(true)!);
      return;
    }
    if (_series != null) { SayStatus(p.PrintToChat); return; }
    if (_starting) return;
    if (_ready.Remove(p.SteamID))
    {
      if (ReadyOn(p.Team).Count == 0) _fill.Remove(p.Team);
      Server.PrintToChatAll(Tag + $"{p.PlayerName} is not ready any more.");
      return;
    }
    var size = TeamSize;
    if (size > 1 && !OnASide(p)) { p.PrintToChat(Tag + "Join a side first: the players ready on your side are your team."); return; }
    if (size > 1 && ReadyOn(p.Team).Count >= size) { p.PrintToChat(Tag + $"Your side has its {size} players: join the other one, or watch."); return; }
    _ready.Add(p.SteamID);
    ReadyNow(p);
  }

  /// <summary>Starts when both teams are complete, else says what is missing.</summary>
  private void ReadyNow(CCSPlayerController p)
  {
    if (ReadyTeams() is { } teams) { _botsVote = false; StartDraft(teams); return; }
    var size = TeamSize;
    string Of(CsTeam side) => $"{ReadyOn(side).Count} of {size}{(_fill.Contains(side) && ReadyOn(side).Count is var n && n < size ? $" and {size - n} bot{(size - n == 1 ? "" : "s")}" : "")}";
    var bot = Humans().Count() == 1 ? ", or alone against bots: \u0004/ready bot\u0001" : "";
    Server.PrintToChatAll(Tag + $"\u0004{p.PlayerName}\u0001 is ready for a best of {BestOf}. " + (size == 1 ? $"One more player: \u0004/ready\u0001{bot}"
      : $"T {Of(CsTeam.Terrorist)}, CT {Of(CsTeam.CounterTerrorist)}: \u0004/ready\u0001 on the side you want to play for{bot}"));
  }

  /// <summary>/fill: bots take the places nobody of the player's team has; again: without them. In a tournament that is the team they signed up with.</summary>
  private void Fill(CCSPlayerController p)
  {
    void Say(string t) => p.PrintToChat(Tag + t);
    if (!DraftOn) { Say("No versus series in this gamemode."); return; }
    if (TeamSize == 1) { Say("It is 1v1: there is no place to fill." + (_series == null && !TournamentOn ? " \u0004/ready bot\u0001 plays against a bot." : "")); return; }
    if (_series != null || _starting || TourRunning) { Say("The teams are set until this is over."); return; }
    if (TournamentOn)
    {
      TourDo(From(p, "fill"), (ok, message) => { if (ok) Server.PrintToChatAll(Tag + message + " " + SoFar()); else if (p.IsValid) p.PrintToChat(Tag + message); });
      return;
    }
    if (!OnASide(p)) { Say("Join a side first: that is your team."); return; }
    if (_fill.Remove(p.Team)) { Server.PrintToChatAll(Tag + $"No bots for the {(p.Team == CsTeam.Terrorist ? "T" : "CT")} side: it waits for players again."); return; }
    var ready = ReadyOn(p.Team);
    if (ready.Count >= TeamSize) { Say("Your team is full."); return; }
    if (!ready.Contains(p.SteamID)) _ready.Add(p.SteamID);
    _fill.Add(p.Team);
    Say("Bots take your team's free places. \u0004/fill\u0001 again: without them.");
    ReadyNow(p);
  }

  /// <summary>
  /// cs2m_fill_teams: when bots may take the free places. Both sides have a player and everyone on a side is ready; with
  /// others on the server who could still join they get ten seconds. Looked at every second.
  /// </summary>
  private bool FillNow()
  {
    CsTeam[] sides = { CsTeam.Terrorist, CsTeam.CounterTerrorist };
    var size = TeamSize;
    if (!FillTeams || sides.Any(x => ReadyOn(x).Count == 0) || sides.All(x => ReadyOn(x).Count >= size)
      || Humans().Any(q => OnASide(q) && !_ready.Contains(q.SteamID) && ReadyOn(q.Team).Count < size)) { _fillAt = 0; return false; }
    if (Humans().All(q => _ready.Contains(q.SteamID))) return true;
    if (_fillAt == 0)
    {
      _fillAt = Ms + FillMs;
      Server.PrintToChatAll(Tag + $"Bots take the free places in {FillMs / 1000} seconds. Want to play? Join a side and type \u0004/ready\u0001.");
    }
    return Ms >= _fillAt;
  }

  /// <summary>/skip win, /skip lose: an admin counts this map as won or lost when bots play in the match (a watching admin: for the players); between two teams of bots /skip draws the winner.</summary>
  private void Skip(CCSPlayerController p, string arg)
  {
    void Say(string t) => p.PrintToChat(Tag + t);
    if (!IsAdmin(p)) { Say("Only an admin can skip a match."); return; }
    if (_series is not { } s) { Say("Nothing to skip: no match is on."); return; }
    if (!AgainstBots) { Say("Only matches against a team of bots can be skipped."); return; }
    if (_phase == Phase.Changing) { Say("Once the map is loaded."); return; }
    if (_phase == Phase.Over) { Say("This match is over already."); return; }
    if (Everyone.All(IsBot)) { SkipBots(s); return; }
    var mine = OnlyBots(0) ? 1 : 0;
    if (arg is "win" or "lose") SkipMap(arg == "win" ? mine : 1 - mine, p.PlayerName, $"won by {s.Names[arg == "win" ? mine : 1 - mine]}");
    else Say($"\u0004/skip win\u0001 or \u0004/skip lose\u0001: this map counts as won or lost by {s.Names[mine]}.");
  }

  /// <summary>The map counts as won by this team. While maps are still picked, the missing picks and the order are drawn first.</summary>
  private void SkipMap(int winner, string who, string counts)
  {
    var s = _series!;
    if (s.Order.Count == 0) { s.PickAll(Random.Shared); s.Draw(Random.Shared); }
    MapDone(winner, $"{who} skips {s.Now?.Map.Title}, counted as {counts}");
  }

  /// <summary>A match between bots nobody wants to watch (any longer): the winner is drawn.</summary>
  private void SkipBots(Series s)
  {
    var won = Random.Shared.Next(2);
    s.Forfeit(1 - won);
    _tourDrawn = true;
    Server.PrintToChatAll(Tag + $"Skipped, the winner is drawn: \u0004{s.Names[won]}\u0001.");
    Server.ExecuteCommand("mp_unpause_match");
    SeriesOver(s);
  }

  /// <summary>One of the teams (or both) is only bots, so skipping takes nothing from anyone.</summary>
  private bool AgainstBots => OnlyBots(0) || OnlyBots(1);

  private static bool OnASide(CCSPlayerController p) => p.Team is CsTeam.Terrorist or CsTeam.CounterTerrorist;

  /// <summary>Who is ready on this side, first come first.</summary>
  private List<ulong> ReadyOn(CsTeam side) => _ready.Where(id => Member(id)?.Team == side).ToList();

  /// <summary>The two teams once enough players are ready: in 1v1 the first two, else the first ones on each side. With bots they take the empty places.</summary>
  private ulong[][]? ReadyTeams(bool bots = false)
  {
    var size = TeamSize;
    _ready.RemoveAll(id => Member(id) == null);
    var teams = size == 1 ? new[] { _ready.Take(1).ToList(), _ready.Skip(1).Take(1).ToList() }
      : new[] { ReadyOn(CsTeam.Terrorist).Take(size).ToList(), ReadyOn(CsTeam.CounterTerrorist).Take(size).ToList() };
    var fill = !bots && FillNow();
    var next = 1ul;
    for (var t = 0; t < 2; t++)
      if (bots || (size > 1 && teams[t].Count > 0 && (fill || _fill.Contains(t == 0 ? CsTeam.Terrorist : CsTeam.CounterTerrorist))))
        while (teams[t].Count < size) teams[t].Add(next++);
    return teams.All(t => t.Count == size) ? teams.Select(t => t.ToArray()).ToArray() : null;
  }

  /// <summary>A series between these teams; <paramref name="match"/>: it is that match of the tournament.</summary>
  private void StartDraft(ulong[][] teams, TourMatch? match = null)
  {
    _starting = true;
    _fillAt = 0;
    var bots = teams.Sum(t => t.Count(IsBot));
    _who.Clear();
    foreach (var id in teams.SelectMany(t => t)) _who[id] = IsBot(id) ? $"Bot {id}" : Member(id)?.PlayerName ?? (match != null ? TourName(id) : null) ?? "A player";
    // A team is called after its first player.
    var names = teams.Select((t, i) => t.All(IsBot) ? (teams.All(x => x.All(IsBot)) ? $"Bots {i + 1}" : t.Length == 1 ? "Bot" : "The bots")
      : t.Length == 1 ? _who[t[0]] : _who[t.First(id => !IsBot(id))] + "'s team").ToArray();
    if (match != null) names = match.Teams.Select(TourTeamName).ToArray();
    void Refuse(string why)
    {
      Server.PrintToChatAll(Tag + why);
      if (match != null) PauseTour();
    }
    Get("/api/server/playlist", body =>
    {
      _starting = false;
      if (_series != null || !DraftOn) return;
      List<Series.PoolMap> pool = new();
      List<string> noBots = new();
      try
      {
        if (body != null && JsonDocument.Parse(body).RootElement is { ValueKind: JsonValueKind.Object } pl)
        {
          // Bots cannot join a map without a navigation mesh (the manager looks into the maps the server has).
          bool NoBots(JsonElement e) => bots > 0 && e.TryGetProperty("bots", out var b) && b.ValueKind == JsonValueKind.False;
          var all = pl.GetProperty("maps").EnumerateArray().ToList();
          noBots = all.Where(NoBots).Select(Title).Distinct().ToList();
          pool = all.Where(e => !NoBots(e)).Select(e => new Series.PoolMap(e.GetProperty("map").GetString() ?? "", Title(e))).Where(m => m.Map != "").DistinctBy(m => m.Map).Take(PickCommands).ToList();
        }
      }
      catch (Exception e) { Console.WriteLine($"[CaptureThrows] versus: the map list: {e.Message}"); }
      _ready.Clear();
      _fill.Clear();
      var bestOf = match?.BestOf ?? BestOf;
      if (pool.Count < Series.MapsFor(bestOf))
      {
        Refuse((body == null ? "Could not reach CS2//MGR for the maps." : $"A best of {bestOf} needs at least {Series.MapsFor(bestOf)} maps in the gamemode's list, there are {pool.Count}{(noBots.Count > 0 ? $" bots can play on (not {string.Join(", ", noBots)})" : "")}."));
        return;
      }
      if (teams.Sum(t => t.Length) > Server.MaxPlayers)
      {
        Refuse($"{teams[0].Length}v{teams[1].Length} needs {teams.Sum(t => t.Length)} player slots, this gamemode has {Server.MaxPlayers} (Max players in its settings).");
        return;
      }
      var flip = Random.Shared.Next(2) == 1;
      if (flip) { Array.Reverse(teams); Array.Reverse(names); }
      (_tourMatch, _tourFlip, _tourDrawn) = (match, flip, false);
      (_series, _bots, _phase) = (new Series(teams, names, pool, bestOf), bots, Phase.Draft);
      ForgetGone();
      _botIs.Clear();
      GetPictures(pool);
      (_holdFor, _holdTries) = (-1, 0);
      if (bots > 0) AddBots();
      if (noBots.Count > 0) Server.PrintToChatAll(Tag + $"Left out, bots cannot play there: {string.Join(", ", noBots)}.");
      if (_mapVote != null) { _mapVote.Timer?.Kill(); _mapVote = null; }
      // Out of the warmup and held in the freeze time: the warmup text would cover the maps in the middle of the screen.
      // Both sides need someone for that; teams that chose their sides stay there.
      if (match != null) OthersWatch();
      if (teams[0].Length == 1 || match != null)
        for (var i = 0; i < 2; i++)
          foreach (var id in teams[i])
            if (Member(id) is { } p && p.Team != (i == 0 ? CsTeam.Terrorist : CsTeam.CounterTerrorist)) p.ChangeTeam(i == 0 ? CsTeam.Terrorist : CsTeam.CounterTerrorist);
      HoldMatch();
      if (RandomMaps)
      {
        Server.PrintToChatAll(Tag + $"{(match == null ? "" : match.Title + ", ")}{(match == null ? "Best" : "best")} of {bestOf}: \u0004{names[0]}\u0001 against \u0004{names[1]}\u0001. The maps are drawn.");
        SayTeams(names, teams, bots);
        _series.PickAll(Random.Shared);
        NextPick();
        return;
      }
      Server.PrintToChatAll(Tag + $"{(match == null ? "" : match.Title + ", ")}{(match == null ? "Best" : "best")} of {bestOf}: \u0004{names[0]}\u0001 against \u0004{names[1]}\u0001. The coin says \u0004{names[0]}\u0001 picks first" + bestOf switch { 1 => $", then {names[1]}: one map each.", 3 => $": one map, then {names[1]} two, then {names[0]} one.", _ => $": one map, then {names[1]} two, {names[0]} two, {names[1]} one." });
      SayTeams(names, teams, bots);
      for (var i = 0; i < pool.Count; i += 3)
        Server.PrintToChatAll(" " + string.Join("   ", Enumerable.Range(i, Math.Min(3, pool.Count - i)).Select(k => $"\u0004!{k + 1}\u0001 {Clip(pool[k].Title)}")));
      Server.PrintToChatAll(" \u0004!0\u0001 a random one");
      NextPick();
    });
  }

  private void SayTeams(string[] names, ulong[][] teams, int bots)
  {
    if (teams.Any(t => t.Length > 1))
      for (var i = 0; i < 2; i++) Server.PrintToChatAll($" \u0004{names[i]}:\u0001 {string.Join(", ", teams[i].Select(Who))}");
    if (!teams.Any(t => t.All(IsBot))) return;
    var only = teams.All(t => t.All(IsBot));
    if (only) Server.PrintToChatAll(Tag + "Only bots play this one: you watch.");
    foreach (var p in Humans().Where(IsAdmin)) p.PrintToChat(Tag + (only ? "Admins: \u0004/skip\u0001 draws the winner." : "Admins: \u0004/skip win\u0001 or \u0004/skip lose\u0001 skips a map against bots, now or while it is played."));
  }

  /// <summary>Out of the warmup and into a long freeze time (a pause puts CS2's own notice over the maps). Looked at every second while maps are picked: CS2 starts the warmup anew when a side gets its first player.</summary>
  private void HoldMatch()
  {
    if (!Rules()) return;
    var warmup = InWarmup();
    if (!warmup && _rules!.FreezePeriod)
    {
      _rules.RoundStartTime = Server.CurrentTime + HoldSeconds;   // the freeze ends then, and the clock counts to it
      _holdTries = 0;
      RulesChanged();
      return;
    }
    if (Ms < _holdAgain) return;
    _holdAgain = Ms + 3000;
    if (!warmup)
    {
      // No freeze time comes with nobody on either side (only spectators, on a map bots cannot join): every restart would only
      // put its notice on the screen. Tried twice for each number of players otherwise.
      var on = Utilities.GetPlayers().Count(q => q is { IsValid: true, Team: CsTeam.Terrorist or CsTeam.CounterTerrorist });
      if (on != _holdFor) (_holdFor, _holdTries) = (on, 0);
      if (on == 0 || ++_holdTries > 2) return;
    }
    Server.ExecuteCommand($"mp_freezetime {HoldSeconds}");   // RunSettings puts the gamemode's back
    Server.ExecuteCommand(warmup ? "mp_warmup_end" : "mp_restartgame 1");
  }

  private const int HoldSeconds = 60;   // CS2 takes no longer freeze time
  private long _holdAgain;
  private int _holdFor, _holdTries;

  private void NextPick()
  {
    var s = _series!;
    if (s.Turn >= 0)
    {
      _until = Ms + (long)VoteSeconds * 1000;
      // Bots have one map up from the start, which they pick. Keys held from before do not count as pressed.
      if (OnlyBots(s.Turn)) _look = s.AnyLeft(Random.Shared);
      else if (s.Taken(_look)) _look = Next(s, _look, 1);
      foreach (var id in _lookAt.Keys.ToList()) if (s.Taken(_lookAt[id])) _lookAt[id] = Next(s, _lookAt[id], 1);
      _pickVotes.Clear();
      _pickKeys.Clear();
      Server.PrintToChatAll(Tag + $"\u0004{s.Names[s.Turn]}\u0001, pick map {s.Picks.Count + 1} of {s.Maps}: \u0004A\u0001 / \u0004D\u0001 to look, \u0004USE\u0001 to {(Voters(s.Turn).Count > 1 ? "vote" : "pick")}, or type its number, e.g. \u0004!{s.AnyLeft(Random.Shared) + 1}\u0001 ({VoteSeconds:0} seconds)" + (Voters(s.Turn).Count > 1 ? ". Most votes win, a tie is drawn." : ""));
      return;
    }
    s.Draw(Random.Shared);
    Server.PrintToChatAll(Tag + "The draw decided the order " + (s.BestOf == 1 ? "(one map decides it):" : $"(first to {s.Needed} maps wins):"));
    for (var i = 0; i < s.Order.Count; i++)
      Server.PrintToChatAll($" \u0004{(i < s.BestOf ? $"{i + 1}." : "Spare:")}\u0001 {s.Order[i].Map.Title}" + (s.Drawn ? "" : $"  \u0008(picked by {s.Names[s.Order[i].By]})"));
    (_phase, _until) = (Phase.Break, Ms + RevealMs);
  }

  /// <summary>!1 to !20 (and !0, a random one) while maps are picked, !1 to !3 while the players vote about someone missing. False when that is not what the number is for.</summary>
  private bool PickNumber(CCSPlayerController p, int n)
  {
    if (AnswerAsk(p.SteamID, n, p.PrintToChat)) return true;
    if (_series is not { } s || _phase != Phase.Draft) return false;
    if (!InSeries(p)) return true;
    if (s.Team(p.SteamID) != s.Turn) p.PrintToChat(Tag + $"It is {s.Names[s.Turn]}'s turn.");
    else if (n > s.Pool.Count) p.PrintToChat(Tag + $"Pick 1 to {s.Pool.Count}.");
    else if (n == 0) Vote(p.SteamID, s.RandomChoice);
    else if (s.Taken(n - 1)) p.PrintToChat(Tag + $"\u0004{s.Pool[n - 1].Title}\u0001 is picked already.");
    else Vote(p.SteamID, n - 1);
    return true;
  }

  /// <summary>Who of the team votes: its players, not its bots.</summary>
  private List<ulong> Voters(int team) => _series!.Teams[team].Where(id => IsBot(id) ? _botsVote : Member(id) != null).ToList();

  /// <summary>A player of the team whose turn it is wants this map: that is the pick when they are alone, else their vote (a later one replaces it).</summary>
  private void Vote(ulong id, int map)
  {
    var s = _series!;
    var voters = Voters(s.Turn);
    if (voters.Count < 2) { TakePick(map); return; }
    if (_pickVotes.TryGetValue(id, out var had) && had == map) return;
    _pickVotes[id] = map;
    foreach (var v in voters)
      if (!IsBot(v)) Member(v)?.PrintToChat(Tag + $"{Who(id)} votes for \u0004{ChoiceTitle(s, map)}\u0001 ({_pickVotes.Count} of {voters.Count} voted).");
    CountVotes(false);
  }

  /// <summary>Takes the map with the most votes once that is certain, or with what there is when the time is up.</summary>
  private void CountVotes(bool late)
  {
    var s = _series!;
    var voters = Voters(s.Turn).Count;
    if (!late && !Series.Decided(_pickVotes.Values, voters)) return;
    var name = s.Names[s.Turn];
    var lead = Series.Leading(_pickVotes.Values);
    var map = lead.Count > 0 ? lead[Random.Shared.Next(lead.Count)] : s.AnyLeft(Random.Shared);
    var title = $"\u0004{ChoiceTitle(s, map)}\u0001";
    TakePick(map, lead.Count switch
    {
      0 => $"{name} ran out of time: {title} at random.",
      1 => $"{name} picked {title} ({_pickVotes.Values.Count(v => v == map)} of {voters} votes).",
      _ => $"{name}'s vote is tied between {string.Join(", ", lead.Select(m => ChoiceTitle(s, m)))}: the draw says {title}.",
    });
  }

  private void TakePick(int map, string? how = null)
  {
    var s = _series!;
    var name = s.Names[s.Turn];
    var random = map == s.RandomChoice;
    if (random) map = s.AnyLeft(Random.Shared);
    if (!s.Pick(map)) return;
    Server.PrintToChatAll(Tag + (how ?? $"{name} picked \u0004{(random ? "a random map" : s.Pool[map].Title)}\u0001.") + (random ? $" It is \u0004{s.Pool[map].Title}\u0001." : ""));
    NextPick();
  }

  private static string ChoiceTitle(Series s, int map) => map == s.RandomChoice ? "a random map" : s.Pool[map].Title;

  // ------------------------------------------------------------------ the maps

  private string MapNo(Series s) => s.At < s.BestOf ? $"map {s.At + 1} of {s.BestOf}" : "the spare map";

  private void ChangeToMap()
  {
    if (_series is not { Now: { } now } s) return;
    (_phase, _until) = (Phase.Changing, Ms + LoadMs);
    // The manager knows which map is on (a Workshop map by its number, the game only by its file name).
    Get("/api/server/playlist", body =>
    {
      if (_series != s || _phase != Phase.Changing) return;
      string? on = null;
      try { if (body != null) on = JsonDocument.Parse(body).RootElement.GetProperty("map").GetString(); } catch (Exception) { /* load it */ }
      // A bot that is missing gets another chance with a load.
      if (on == now.Map.Map && Everyone.All(id => !IsBot(id) || Member(id) != null)) StayOnMap(s, now.Map.Title); else LoadMap(s, now);
    });
  }

  /// <summary>The next map is the one that is on already: nothing to load, the match starts here.</summary>
  private void StayOnMap(Series s, string title)
  {
    Server.PrintToChatAll(Tag + $"{char.ToUpperInvariant(MapNo(s)[0])}{MapNo(s)[1..]}, \u0004{title}\u0001, is on already: here we go.");
    (_waitSaid, _botSince, _matchRules) = (false, 0, null);
    (_phase, _until) = (Phase.Waiting, Ms + Math.Max(JoinMs, WaitMs));
    ForgetGone();   // still in the picks' freeze time: WaitForAll puts everyone on their side and restarts into the match
  }

  private void LoadMap(Series s, Series.Picked now)
  {
    Server.PrintToChatAll(Tag + $"Loading {MapNo(s)}: \u0004{now.Map.Title}\u0001...");
    Post("/api/server/map", JsonSerializer.Serialize(new { map = now.Map.Map }), status => Server.NextFrame(() =>
    {
      if (_series == s && status is < 200 or >= 300) EndSeries("CS2//MGR could not change the map, the series stops here.");
    }));
  }

  private void SeriesMapStarted()
  {
    (_waitSaid, _botSince, _matchRules) = (false, 0, null);
    if (_series is not { } s) { _phase = Phase.Draft; return; }
    var expected = _phase == Phase.Changing;
    if (_phase is Phase.Draft or Phase.Break or Phase.Over) { (_series, _phase, _tourMatch) = (null, Phase.Draft, null); return; }
    (_phase, _until) = (Phase.Waiting, Ms + Math.Max(JoinMs, WaitMs));
    ForgetGone();
    // Someone else's map change (the manager, /map -f) ends the series; the same map once more plays it again.
    AddTimer(2f, () => Get("/api/server/playlist", body =>
    {
      if (_series != s || _phase != Phase.Waiting) return;
      try
      {
        if (body == null || JsonDocument.Parse(body).RootElement.GetProperty("map").GetString() is not { } on || on == s.Now?.Map.Map) return;
        Console.WriteLine($"[CaptureThrows] versus: {(expected ? "expected" : "was on")} {s.Now?.Map.Map}, the server is on {on}");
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

  private void VersusTick()
  {
    if (!DraftOn)
    {
      _ready.Clear();
      if (_series != null) EndSeries("This gamemode has no versus series any more, the series stops here.");
      return;
    }
    if (TournamentOn) SeeCrowd();
    if (!_entitiesReady && _phase != Phase.Changing) return;
    if (_roomFor != TeamSize && DraftOn && Rules()) RoomForTeams(_roomFor = TeamSize);
    SpawnInWarmup();
    Greet();
    ShowSomeone(Humans());
    TourSend();
    if (_series == null && TournamentOn) { TournamentTick(Ms); return; }
    if (_series is not { } s)
    {
      // Someone who is ready may have changed sides.
      if (_ready.Count > 1 && !_starting && ReadyTeams() is { } teams) StartDraft(teams);
      else Nag();
      return;
    }
    var now = Ms;
    SeatBots();
    // Also while someone is missing for a match on the map the picks were made on (a loaded one waits in the warmup).
    if (VersusShown || _phase == Phase.Waiting && Rules() && !InWarmup() && _rules!.FreezePeriod) HoldMatch();
    if (_tourMatch != null && _phase != Phase.Changing) OthersWatch();   // in a tournament from the picks on
    switch (_phase)
    {
      case Phase.Draft:
        foreach (var id in Everyone)
          if (_tourMatch == null && !IsBot(id) && Member(id) == null) { EndSeries($"{Who(id)} left. \u0004/ready\u0001 starts again."); return; }
        if (OnlyBots(s.Turn) && !_botsVote && now >= _until - (long)VoteSeconds * 1000 + BotPickMs) TakePick(s.Taken(_look) ? s.AnyLeft(Random.Shared) : _look);
        else if (now >= _until) CountVotes(true);
        break;
      case Phase.Break:
        if (now >= _until) ChangeToMap();
        break;
      case Phase.Changing:
        if (now >= _until) MapDone(-1, $"{s.Now?.Map.Title} did not load");
        break;
      case Phase.Waiting: WaitForAll(s, now); break;
      case Phase.Live: WatchMatch(s, now); break;
    }
  }

  /// <summary>
  /// Every tick: after a series, on the map just played, the tournament's next two pick at once, else it is the warmup.
  /// A match played to its end leaves CS2 in its end state until its own restart (mp_match_restart_delay): no keys arrive,
  /// no bot gets in and a freeze time never ends. A warmup or restart of ours before that would keep it there.
  /// </summary>
  private void AfterSeries()
  {
    if (_phase != Phase.Over || _series == null || !_entitiesReady) return;
    if (_ended && !MatchEnded)
    {
      CloseEndScreen();
      (_ended, _until) = (false, Ms + 250);   // CS2 is done with its restart by then
    }
    if (Ms < _until) return;
    (_series, _tourMatch, _matchRules, _phase) = (null, null, null, Phase.Draft);
    if (_ended) { Console.WriteLine("[CaptureThrows] versus: CS2 did not restart after the match, loading the map again"); ReloadMap(); return; }
    // Straight to the picks: the gamemode's settings in between would send the bots away. They run when the match starts.
    if (TournamentOn) TournamentTick(Ms);
    if (!_starting) BackToWarmup();
  }

  /// <summary>In the warmup on a new map: everyone on their side, then the match at once.</summary>
  private void WaitForAll(Series s, long now)
  {
    OthersWatch();
    if (_bots > 0 && WaitForBots(now)) return;
    var moved = PutOnSides();
    var missing = Everyone.Where(id => In(id) == null).ToList();
    if (missing.Count > 0)
    {
      if (!_waitSaid && Everyone.Any(id => !IsBot(id) && In(id) != null))
      {
        _waitSaid = true;
        Server.PrintToChatAll(Tag + $"Waiting for \u0004{string.Join(", ", missing.Select(Who))}\u0001: the match starts as soon as everyone is in.");
      }
      if (now < _until) return;
      switch (AskAbout(s.Teams, s.Names, missing, now))
      {
        case Verdict.None: return;
        case Verdict.Wait: _until = now + WaitMs; return;
        case Verdict.GiveUp: GiveUp(s); return;
      }
    }
    else _ask = null;
    if (moved) return;   // the change shows a moment later
    if (_tourMatch != null && missing.Count == 0 && WaitForCrowd(now)) return;
    if (missing.Count > 0) Server.PrintToChatAll(Tag + $"Starting without {string.Join(", ", missing.Select(Who))}.");
    Server.PrintToChatAll(Tag + $"{char.ToUpperInvariant(MapNo(s)[0])}{MapNo(s)[1..]}: \u0004{s.Now!.Map.Title}\u0001. {s.Names[s.StartsCt]} starts as CT.");
    var few = Spawns().GroupBy(x => x.Team).Select(g => g.Count()).DefaultIfEmpty(0).Min();
    if (few > 0 && few < s.Teams.Max(t => t.Length)) Server.PrintToChatAll(Tag + $"This map has only {few} spawns on a side: some of you may not spawn.");
    StartMatch(s);
    _without.UnionWith(missing);
  }

  /// <summary>Everyone who is in goes to their team's side for this map; true when someone had to move.</summary>
  private bool PutOnSides()
  {
    var moved = false;
    for (var t = 0; t < 2; t++)
    {
      _side[t] = Side(t);
      foreach (var id in _series!.Teams[t])
        if (In(id) is { } p && p.Team != _side[t]) { p.ChangeTeam(_side[t]); moved = true; }
    }
    return moved;
  }

  /// <summary>True while a bot is missing. Bots cannot join a map without a navigation mesh: the players look around there and skip it, between bots alone it is drawn.</summary>
  private bool WaitForBots(long now)
  {
    if (Everyone.All(id => !IsBot(id) || In(id) != null)) { _botSince = 0; return false; }
    PutOnSides();
    if (_botSince == 0) _botSince = now;
    var playing = Everyone.Any(id => !IsBot(id));
    var here = !playing || Everyone.Any(id => !IsBot(id) && In(id) != null);
    if (now >= _until && !here) { EndSeries("Nobody came back, the series stops here."); return true; }
    if (_botSince < 0 || now - _botSince < NoBotMs || !here) return true;
    if (!playing && _tourMatch != null && WaitForCrowd(now)) return true;
    _botSince = -1;
    if (!playing)
    {
      var won = Random.Shared.Next(2);
      MapDone(won, $"Bots cannot play on {_series!.Now?.Map.Title} (it has no navigation mesh), so it is drawn: \u0004{_series.Names[won]}\u0001 wins it");
      return true;
    }
    if (!AgainstBots || !Humans().Any(IsAdmin)) { MapDone(-1, $"Bots cannot play on {_series!.Now?.Map.Title} (it has no navigation mesh), so it counts for nobody"); return true; }
    Server.PrintToChatAll(Tag + "Bots cannot play on this map (it has no navigation mesh; players can). Look around, an admin's \u0004/skip win\u0001 or \u0004/skip lose\u0001 goes on.");
    return true;
  }

  private void ForgetGone()
  {
    _gone.Clear();
    _without.Clear();
  }

  private CsTeam Side(int i) => _series?.StartsCt == i ? CsTeam.CounterTerrorist : CsTeam.Terrorist;

  private void StartMatch(Series s)
  {
    _phase = Phase.Live;
    _newViews = true;
    _roams.Clear();
    ForgetGone();
    RunSettings();
    Server.ExecuteCommand("mp_timelimit 0");
    Server.ExecuteCommand("mp_winlimit 0");
    AddTimer(0.6f, () =>
    {
      if (_series != s || _phase != Phase.Live) return;
      SeatBots();
      KeepRules();
      _guardUntil = Ms + GuardMs;
      Server.ExecuteCommand(InWarmup() ? "mp_warmup_end" : "mp_restartgame 1");
      Server.PrintToChatAll(Tag + $"\u0004{s.Names[0]} {s.Wins[0]} - {s.Wins[1]} {s.Names[1]}\u0001: good luck!");
      TourLive(s);
    }, TimerFlags.STOP_ON_MAPCHANGE);
  }

  private void KeepRules() => _matchRules = MatchCvars.Select(n => (n, v: CvarNumber(n))).Where(x => x.v != null).ToDictionary(x => x.n, x => x.v!.Value);

  private void WatchMatch(Series s, long now)
  {
    if (_matchRules != null && now < _guardUntil)
    {
      foreach (var (n, v) in _matchRules)
        if (Changed(n, v) is { } theirs) { SetNumber(n, v); Console.WriteLine($"[CaptureThrows] versus: the map set {n} to {Num(theirs)}, back to {Num(v)}"); }
    }
    OthersWatch();
    List<ulong> late = new();
    for (var t = 0; t < 2; t++)
      foreach (var id in s.Teams[t])
      {
        var p = In(id);
        if (p != null && OnASide(p))
        {
          _side[t] = p.Team;
          if (!_gone.Remove(id) && !_without.Remove(id)) continue;
          Server.PrintToChatAll(Tag + $"{Who(id)} is back.");
          if (_gone.Count == 0) Server.ExecuteCommand("mp_unpause_match");
        }
        else if (p != null) p.ChangeTeam(SideNow(t) ?? (SideNow(1 - t) is { } o ? Other(o) : _side[t]));
        else if (IsBot(id)) { if (now / 1000 % 5 == 0) AddBots(); }
        else if (_without.Contains(id)) continue;
        else if (!_gone.TryGetValue(id, out var since))
        {
          _gone[id] = now;
          Server.ExecuteCommand("mp_pause_match");
          Server.PrintToChatAll(Tag + $"{Who(id)} left: the match pauses after this round, {Minutes(WaitMs)} to come back.");
        }
        else if (now - since >= WaitMs) late.Add(id);
      }
    if (late.Count == 0) { _ask = null; return; }
    switch (AskAbout(s.Teams, s.Names, late, now))
    {
      case Verdict.Wait:
        foreach (var id in late) _gone[id] = now;
        break;
      case Verdict.GiveUp: GiveUp(s); break;
      case Verdict.Play:
        foreach (var id in late) { _gone.Remove(id); _without.Add(id); }
        Server.PrintToChatAll(Tag + $"The match goes on without {string.Join(", ", late.Select(Who))}.");
        if (_gone.Count == 0) Server.ExecuteCommand("mp_unpause_match");
        break;
    }
  }

  // ------------------------------------------------------------------ someone is missing

  private enum Verdict { None, Wait, Play, GiveUp }

  /// <summary>The vote about someone who did not come back. Short: the team that misses someone, -1 when both do.</summary>
  private sealed record Ask(ulong[][] Teams, long Until, int Short, bool Nobody)
  {
    public readonly Dictionary<ulong, int> Votes = new();
  }

  private Ask? _ask;
  private const long AskMs = 30_000;

  private static string Minutes(long ms) => ms / 60000 is var m && m == 1 ? "1 minute" : $"{ms / 60000} minutes";

  /// <summary>Playing: a bot, or connected and done loading.</summary>
  private bool Here(ulong id) => IsBot(id) || In(id) != null;

  /// <summary>Someone of the team is here. Bots that fill a team do not play for it alone; a team of bots is always here.</summary>
  private bool Present(ulong[] team) => team.All(IsBot) || team.Any(id => !IsBot(id) && In(id) != null);

  /// <summary>
  /// The time to wait is up: those who are here vote, !1 wait as long again, !2 play on without them, !3 give up. Only the
  /// short team itself can give up while anyone of it is here, so nobody is voted out by the other side; with nobody of it
  /// here the others decide between waiting and taking the win. Without a vote the match goes on. Called every second until
  /// it says something.
  /// </summary>
  private Verdict AskAbout(ulong[][] teams, string[] names, List<ulong> missing, long now)
  {
    var here = teams.Select(t => t.Where(Here).ToList()).ToArray();
    var voters = here.SelectMany(t => t).Where(id => !IsBot(id)).ToList();
    var away = teams.Select(t => !Present(t)).ToArray();
    var nobody = away.Any(x => x);
    if (voters.Count == 0) { _ask = null; return nobody ? Verdict.GiveUp : Verdict.Play; }
    if (_ask != null && _ask.Nobody != nobody) _ask = null;   // the last one of a team left meanwhile
    if (_ask == null)
    {
      var gone = Enumerable.Range(0, 2).Where(t => nobody ? away[t] : missing.Any(teams[t].Contains)).ToList();
      _ask = new(teams, now + AskMs, gone.Count == 1 ? gone[0] : -1, nobody);
      var who = nobody ? $"Nobody of {names[_ask.Short]} is here" : $"{string.Join(", ", missing.Select(id => _who.GetValueOrDefault(id) ?? TourName(id) ?? "A player"))} did not come back";
      Server.PrintToChatAll(Tag + $"{who}. The players of this match vote ({AskMs / 1000} seconds):");
      Server.PrintToChatAll($" \u0004!1\u0001 wait {Minutes(WaitMs)} more" + (nobody ? "" : "   \u0004!2\u0001 play on without them")
        + (_ask.Short < 0 ? "" : nobody ? $"   \u0004!3\u0001 {names[_ask.Short]} loses this match" : $"   \u0004!3\u0001 {names[_ask.Short]} gives up (only they can vote for that)"));
      return Verdict.None;
    }
    var votes = voters.Where(_ask.Votes.ContainsKey).Select(id => (Id: id, Vote: _ask.Votes[id])).ToList();
    if (votes.Count < voters.Count && now < _ask.Until) return Verdict.None;
    int Count(int n) => votes.Count(v => v.Vote == n);
    var own = _ask.Short < 0 || nobody ? 0 : here[_ask.Short].Count(id => !IsBot(id));
    var result = votes.Count == 0 ? nobody ? Verdict.GiveUp : Verdict.Play
      : nobody ? Count(3) > Count(1) ? Verdict.GiveUp : Verdict.Wait
      : own > 0 && Count(3) * 2 > own ? Verdict.GiveUp
      : Count(1) > 0 && Count(1) >= Count(2) ? Verdict.Wait : Verdict.Play;
    _ask = null;
    if (result == Verdict.Wait) Server.PrintToChatAll(Tag + $"Waiting {Minutes(WaitMs)} more.");
    return result;
  }

  private bool AnswerAsk(ulong id, int n, Action<string> say)
  {
    if (_ask is not { } a || n is < 0 or > 3 || Array.FindIndex(a.Teams, t => t.Contains(id)) is not (>= 0 and var team)) return false;
    if (n == 0 || (n == 2 && a.Nobody) || (n == 3 && a.Short < 0)) { say(Tag + "Not one of the choices."); return true; }
    if (n == 3 && !a.Nobody && team != a.Short) { say(Tag + "Only their own team can give up: \u0004!1\u0001 or \u0004!2\u0001."); return true; }
    a.Votes[id] = n;
    say(Tag + $"Your vote: \u0004{n switch { 1 => "wait", 2 => "play on", _ => a.Nobody ? "take the win" : "give up" }}\u0001.");
    return true;
  }

  /// <summary>The team that is not there (or voted for it) loses the series.</summary>
  private void GiveUp(Series s)
  {
    var here = s.Teams.Select(Present).ToArray();
    if (!here[0] && !here[1])
    {
      if (_tourMatch == null) { EndSeries("Nobody came back, the series stops here."); return; }
      Forfeit(s, WorseSeed(), "and the others are not here: the better seed goes on");
      return;
    }
    if (here[0] && here[1]) Forfeit(s, Enumerable.Range(0, 2).First(t => s.Teams[t].Any(id => !Here(id))), "gives up");
    else Forfeit(s, here[0] ? 1 : 0, "did not come back");
  }

  private void MatchOver()
  {
    if (_series is not { } s || _phase != Phase.Live) return;
    var score = Utilities.FindAllEntitiesByDesignerName<CCSTeam>("cs_team_manager").Where(t => t.TeamNum is 2 or 3).ToDictionary(t => (CsTeam)t.TeamNum, t => t.Score);
    var side = new[] { SideNow(0) ?? CsTeam.None, SideNow(1) ?? CsTeam.None };
    if (side[0] == CsTeam.None) side[0] = side[1] == CsTeam.None ? _side[0] : Other(side[1]);
    side[1] = Other(side[0]);
    var (a, b) = (score.GetValueOrDefault(side[0]), score.GetValueOrDefault(side[1]));
    var title = s.Now?.Map.Title;
    Console.WriteLine($"[CaptureThrows] versus: {title} over: CT {score.GetValueOrDefault(CsTeam.CounterTerrorist)}, T {score.GetValueOrDefault(CsTeam.Terrorist)}; team 1 ends as {side[0]}: {a} - {b}");
    if (a == b) MapDone(-1, $"{title} ended level, {a}-{b}");
    else MapDone(a > b ? 0 : 1, $"\u0004{s.Names[a > b ? 0 : 1]}\u0001 wins {title} {Math.Max(a, b)}-{Math.Min(a, b)}");
  }

  /// <summary>The map is decided (<paramref name="winner"/> -1: it counts for nobody): the next one, or the result.</summary>
  private void MapDone(int winner, string what)
  {
    var s = _series!;
    var over = s.MapDone(winner);
    Server.PrintToChatAll(Tag + what + $". Maps: \u0004{s.Names[0]} {s.Wins[0]} - {s.Wins[1]} {s.Names[1]}\u0001.");
    TourLive(s);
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
    _ask = null;
    if (_tourMatch != null) TourSeriesOver(s);
    else Server.PrintToChatAll(Tag + (s.Leader < 0 ? "The series ends level." : $"\u0004{s.Names[s.Leader]}\u0001 wins the best of {s.BestOf}!") + " Back to the warmup in a moment: \u0004/ready\u0001 for a new one.");
    _ended = MatchEnded;
    (_phase, _until) = (Phase.Over, Ms + (_ended ? EndedMs : _tourMatch != null ? TourOverMs : OverMs));
  }

  /// <summary>Stops the series where it is: back to the warmup.</summary>
  private void EndSeries(string why)
  {
    (_series, _matchRules, _phase, _ask) = (null, null, Phase.Draft, null);
    Server.PrintToChatAll(Tag + why);
    if (_tourMatch != null) { _tourMatch = null; PauseTour(); }
    BackToWarmup();
  }

  /// <summary>A match was played to its end and CS2 has not restarted since.</summary>
  private bool MatchEnded => Rules() && _rules!.GamePhase == 5;

  private void ReloadMap() => Get("/api/server/playlist", body =>
  {
    try { if (body != null && JsonDocument.Parse(body).RootElement.GetProperty("map").GetString() is { } map) Post("/api/server/map", JsonSerializer.Serialize(new { map }), _ => { }); }
    catch (Exception e) { Console.WriteLine($"[CaptureThrows] versus: {e.Message}"); }
  });

  /// <summary>Out of a match, or its end screen, without loading a map.</summary>
  private void BackToWarmup()
  {
    Server.ExecuteCommand("mp_unpause_match");
    if (!DraftOn) return;
    RunSettings();
    if (!InWarmup()) Server.ExecuteCommand("mp_warmup_start");
    AddTimer(0.3f, CloseEndScreen, TimerFlags.STOP_ON_MAPCHANGE);
  }

  /// <summary>CS2's end screen stays on the players' screens through any restart: their game closes it only on this event (or
  /// with a map change), and the server never sends it by itself.</summary>
  private static void CloseEndScreen() => new EventCsMatchEndRestart(true).FireEvent(false);

  /// <summary>/c: an admin stops the series, its players only while they pick; someone who is ready is not any more.</summary>
  private bool CancelSeries(CCSPlayerController p)
  {
    if (_series == null)
    {
      if (CancelTourStart(p)) return true;
      if (!_ready.Contains(p.SteamID)) return false;
      Ready(p);
      return true;
    }
    if (_phase == Phase.Over) return false;
    if (!IsAdmin(p) && !(_phase == Phase.Draft && InSeries(p) && _tourMatch == null))
    {
      if (!InSeries(p)) return false;
      p.PrintToChat(Tag + "Only an admin can stop the series now.");
      return true;
    }
    EndSeries($"{p.PlayerName} stopped the series." + (_tourMatch == null ? " \u0004/ready\u0001 starts a new one." : ""));
    return true;
  }

  // ------------------------------------------------------------------ what the players see

  private static string Clip(string t) => t.Length > 22 ? t[..21] + "…" : t;

  private void Nag()
  {
    if (Ms < _nextNag) return;
    var here = Humans().Count();
    _nextNag = Ms + (here > 1 ? 45_000 : 120_000);
    if (here > 0 && _ready.Count == 0) Server.PrintToChatAll(Tag + HowToPlay());
  }

  private string HowToPlay() => $"Best of {BestOf}: " + (TeamSize == 1 ? "two players type \u0004/ready\u0001, then pick the maps." : $"{TeamSize}v{TeamSize}. Join a side, that is your team, and type \u0004/ready\u0001. {(FillTeams ? "Bots take the free places." : "\u0004/fill\u0001 puts bots in your team's free places.")}") + (Humans().Count() == 1 ? " Alone: \u0004/ready bot\u0001." : "");

  /// <summary>Tells each player who comes in how to take part, or what is on. Chat from before they are in the game is lost on
  /// them, so it waits until they have loaded and closed the team menu (15 seconds at most).</summary>
  private void Greet()
  {
    if (TournamentOn && _tour == null) return;
    foreach (var p in Humans().Where(q => !_told.Contains(q.SteamID)).ToList())
    {
      if (!_joined.TryGetValue(p.SteamID, out var at) || Ms - at < (p.Team == CsTeam.None ? 15_000 : 2_000)) continue;
      _told.Add(p.SteamID);
      _nextNag = Math.Max(_nextNag, Ms + 45_000);   // the reminder for everyone would say it twice
      if (InSeries(p)) continue;
      if (TournamentOn) GreetTour(p);
      else if (_series != null) SayStatus(p.PrintToChat);
      else p.PrintToChat(Tag + HowToPlay());
    }
  }

  private void SayStatus(Action<string> say)
  {
    var s = _series!;
    say(Tag + $"Best of {s.BestOf}: \u0004{s.Names[0]} {s.Wins[0]} - {s.Wins[1]} {s.Names[1]}\u0001" + (_phase == Phase.Draft ? $", {s.Names[s.Turn]} picks map {s.Picks.Count + 1} of {s.Maps}." : "."));
    if (s.Teams[0].Length > 1) for (var t = 0; t < 2; t++) say($" \u0004{s.Names[t]}:\u0001 {string.Join(", ", s.Teams[t].Select(Who))}");
    for (var i = 0; i < s.Order.Count; i++)
      say($" \u0004{(i < s.BestOf ? $"{i + 1}." : "Spare:")}\u0001 {s.Order[i].Map.Title}" + (i == s.At && !s.Over ? "  (now)" : ""));
  }

  /// <summary>While maps are picked and after the draw. Not after a map: centre text brings CS2's round panel up behind the podium.</summary>
  private bool VersusShown => _series is { At: 0 } && _phase is Phase.Draft or Phase.Break;

  /// <summary>The pictures of the maps, from the manager: Steam's for Workshop maps, the repository's for CS2's own. Without one the names do.</summary>
  private void GetPictures(List<Series.PoolMap> pool)
  {
    _look = 0;
    _lookAt.Clear();
    _pictures.Clear();
    var ids = pool.Select(m => m.Map.Split('@')[0]).Distinct().ToList();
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
      catch (Exception e) { Console.WriteLine($"[CaptureThrows] versus: the pictures: {e.Message}"); }
    });
  }

  /// <summary>The picture as centre text: that draws it at its own size, so Steam is asked for the size it should have.
  /// CS2 gives it about 28 less height than it has, whatever its size, so the text below would be behind it: an empty line of normal text makes up for that.</summary>
  private string Picture(string map, int w, int h) =>
    _pictures.TryGetValue(map.Split('@')[0], out var url) ? $"<img src='{url}?imw={w}&imh={h}&ima=fit&impolicy=Letterbox&letterbox=true'><br>&nbsp;<br>" : "";

  /// <summary>The next map nobody picked yet, forwards or back.</summary>
  private static int Next(Series s, int from, int step)
  {
    var n = s.Pool.Count + 1;   // and a random one
    do from = ((from + step) % n + n) % n; while (s.Taken(from));
    return from;
  }

  private int LookOf(ulong id) => _lookAt.GetValueOrDefault(id, _look);

  /// <summary>Every tick: A and D look through the maps, USE (E unless rebound; a server cannot see a player's keys) picks the one on their screen, or votes for it (once per press). Everyone of the team looks on their own.</summary>
  private void PickByKeys(Series s)
  {
    if (_phase != Phase.Draft || s.Turn < 0) return;
    foreach (var id in s.Teams[s.Turn])
    {
      if (IsBot(id) || Member(id) is not { } p) continue;
      var keys = (ulong)p.Buttons;
      var pressed = keys & ~_pickKeys.GetValueOrDefault(id, ulong.MaxValue);
      _pickKeys[id] = keys;
      if ((pressed & (ulong)PlayerButtons.Use) != 0 && !s.Taken(LookOf(id)))
      {
        var at = s.Picks.Count;
        Vote(id, LookOf(id));
        if (s.Picks.Count != at) return;   // the next pick
      }
      if ((pressed & (ulong)PlayerButtons.Moveleft) != 0) _lookAt[id] = Next(s, LookOf(id), -1);
      else if ((pressed & (ulong)PlayerButtons.Moveright) != 0) _lookAt[id] = Next(s, LookOf(id), 1);
    }
  }

  /// <summary>Every tick; the middle of the screen while maps are picked and drawn, 8 times a second.</summary>
  private void VersusHud()
  {
    AfterSeries();
    if (!VersusShown || _series is not { } s) return;
    PickByKeys(s);
    if (_hudTicks % 8 != 0) return;
    var left = Math.Max(0, (_until - Ms + 999) / 1000);
    const string small = "<font class='fontSize-s'>", grey = "<font class='fontSize-s' color='#aaa'>";
    // CS2 cuts the panel off at about 180 high: a 192x108 picture leaves room for a line above and two small ones below.
    if (_phase == Phase.Draft && s.Turn >= 0)
    {
      var voters = Voters(s.Turn);
      var top = $"<font class='fontSize-s' color='#ffb000'>{Html(Clip(s.Names[s.Turn]))}</font>{small} picks map {s.Picks.Count + 1} of {s.Maps}</font> {grey}{left}</font><br>";
      // The others see the map with the most votes, or what the team's first player looks at.
      var shown = _pickVotes.Count > 0 ? Series.Leading(_pickVotes.Values)[0] : voters.Count > 0 ? LookOf(voters[0]) : _look;
      foreach (var p in Humans())
      {
        var mine = voters.Contains(p.SteamID);
        var k = mine ? LookOf(p.SteamID) : shown;
        var votes = _pickVotes.Values.Count(v => v == k);
        var hint = !mine ? $"{s.Pool.Count - s.Picks.Count} maps left"
          : voters.Count == 1 ? "[A] [D] look &nbsp; [USE] pick"
          : _pickVotes.TryGetValue(p.SteamID, out var my) ? $"Your vote: !{(my == s.RandomChoice ? 0 : my + 1)} &nbsp; {_pickVotes.Count} of {voters.Count} voted" : $"[A] [D] look &nbsp; [USE] vote &nbsp; {_pickVotes.Count} of {voters.Count} voted";
        p.PrintToCenterHtml(top + (k == s.RandomChoice ? "<font class='fontSize-xxl' color='#ffb000'>?</font><br>" : Picture(s.Pool[k].Map, 192, 108))
          + $"<font class='fontSize-s' color='#9f9'>!{(k == s.RandomChoice ? 0 : k + 1)}</font> {small}{Html(Clip(ChoiceTitle(s, k)))}</font>"
          + (votes > 0 ? $" <font class='fontSize-s' color='#ffb000'>{votes} vote{(votes > 1 ? "s" : "")}</font>" : "") + $"<br>{grey}{hint}</font>", 1);
      }
      return;
    }
    if (s.Now is not { } next) return;
    var text = $"<font color='#ffb000'>Map 1: {Html(Clip(next.Map.Title))}</font> <font color='#aaa'>{left}</font><br>" + Picture(next.Map.Map, 192, 108)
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
    if (arg == "fill" && _series == null && !_starting && TeamSize > 1)   // as if one player a side had said /ready, and /fill
    {
      _botsVote = false;
      var teams = new[] { Enumerable.Range(1, TeamSize).Select(k => (ulong)k).ToArray(), Enumerable.Range(TeamSize + 1, TeamSize).Select(k => (ulong)k).ToArray() };
      StartDraft(teams);
      AddTimer(3f, () => _acting[1] = _acting[(ulong)TeamSize + 1] = true);   // once the bots are on
    }
    else if (arg == "bots" && _series == null && !_starting)
    {
      _botsVote = i.GetArg(2) == "vote";
      StartDraft(ReadyTeams(true)!);
    }
    else if (arg == "watch")   // a bot as a spectator: which view it gets
    {
      var b = Bots().LastOrDefault();
      if (b == null) return;
      if (b.Team != CsTeam.Spectator) b.ChangeTeam(CsTeam.Spectator);
      _watching.Clear();
      AddTimer(0.8f, () => { if (b.IsValid && b.Pawn.Value?.ObserverServices is { } e) { e.ObserverMode = (byte)ObserverMode_t.OBS_MODE_FIXED; e.ObserverTarget.Raw = uint.MaxValue; } });
      var (last, t0) = ("", Ms);   // every change of its view for 20 s
      var trace = AddTimer(0.02f, () =>
      {
        if (!b.IsValid || b.Pawn.Value?.ObserverServices is not { } e) return;
        var at = $"team {b.Team}, mode {e.ObserverMode}, target {e.ObserverTarget.Value?.DesignerName ?? "-"} #{e.ObserverTarget.Value?.Index}";
        if (at != last) Console.WriteLine($"[CaptureThrows] watch +{Ms - t0} ms: {last = at}");
      }, TimerFlags.REPEAT | TimerFlags.STOP_ON_MAPCHANGE);
      AddTimer(20f, () => trace.Kill(), TimerFlags.STOP_ON_MAPCHANGE);
      void Look(string when) { if (b.IsValid && b.Pawn.Value?.ObserverServices is { } e) Console.WriteLine($"[CaptureThrows] watch, {when}: mode {e.ObserverMode}, target {e.ObserverTarget.Value?.DesignerName ?? "-"} #{e.ObserverTarget.Value?.Index}"); }
      AddTimer(1f, () => { Look("before"); ShowSomeone(new[] { b }); Look("set"); AddTimer(2f, () => { Look("2 s later"); ShowSomeone(new[] { b }); Console.WriteLine($"[CaptureThrows] watch: done {_watching.Count}");
        // In the air because the one watched is gone: shown someone. By choice: left alone.
        void Fly(uint had) { if (b.Pawn.Value?.ObserverServices is { } e) { e.ObserverMode = (byte)ObserverMode_t.OBS_MODE_ROAMING; e.ObserverTarget.Raw = uint.MaxValue; _watching[b.SteamID] = had; _roams.Clear(); _viewsSettle = 0; } }
        Fly(12345); ShowSomeone(new[] { b }); Look("after his player left");
        if (Bots().FirstOrDefault(x => x.PawnIsAlive) is { } other) { Fly(other.PlayerPawn.Raw); ShowSomeone(new[] { b }); Look("by choice"); ShowSomeone(new[] { b }, true); Look("as a match starts"); } }); });
    }
    else if (arg is "gone" or "here" && n > 0) _acting[(ulong)n] = arg == "here";
    else if (arg == "real") _acting.Clear();
    else if (arg == "wait") _waitTest = n * 1000L;
    else if (arg == "crowd") { _crowd.Add(1); _crowdUntil = Ms + CrowdMs; }   // as if someone who watches were still loading
    else if (arg == "answer") AnswerAsk((ulong)n, int.TryParse(i.GetArg(3), out var a) ? a : 0, Console.WriteLine);
    else if (_series is { } s)
    {
      if (arg == "vote" && _phase == Phase.Draft && s.Team((ulong)n) == s.Turn && int.TryParse(i.GetArg(3), out var m) && m >= 1 && m <= s.Pool.Count && !s.Taken(m - 1)) Vote((ulong)n, m - 1);
      if (arg == "pick" && _phase == Phase.Draft && n >= 1 && n <= s.Pool.Count && !s.Taken(n - 1)) TakePick(n - 1);
      else if (arg == "win" && _phase is not (Phase.Changing or Phase.Over)) SkipMap(n - 1, "Test", n is 1 or 2 ? $"won by {s.Names[n - 1]}" : "level");
      else if (arg == "stop") EndSeries("Test: stopped.");
    }
    foreach (var q in Utilities.GetPlayers().Where(q => q is { IsValid: true, IsHLTV: false, Team: CsTeam.Spectator } && q.Pawn.Value?.ObserverServices != null))
      Console.WriteLine($"[CaptureThrows] watching: slot {q.Slot}, bot {q.IsBot}, mode {q.Pawn.Value!.ObserverServices!.ObserverMode}, target {q.Pawn.Value.ObserverServices.ObserverTarget.Value?.DesignerName ?? "-"}, {(_roams.Contains(q.SteamID) ? "flies around" : _watching.ContainsKey(q.SteamID) ? "had a view" : "none yet")}");
    foreach (var q in Utilities.GetPlayers().Where(q => q is { IsValid: true, IsBot: true, IsHLTV: false }))
      Console.WriteLine($"[CaptureThrows] versus: slot {q.Slot} {q.Team}, alive {q.PawnIsAlive}: {string.Join(" ", q.PlayerPawn.Value?.WeaponServices?.MyWeapons.Select(w => w.Value?.DesignerName.Replace("weapon_", "")) ?? Array.Empty<string>())}");
    Console.WriteLine($"[CaptureThrows] versus: draft {DraftOn}, ready {_ready.Count}, " + (_series is not { } x ? "no series" :
      $"{_phase} {Math.Max(0, _until - Ms) / 1000} s, warmup {InWarmup()}, game phase {(Rules() ? _rules!.GamePhase : -1)}, paused {(Rules() ? _rules!.MatchWaitingForResume : false)}, freeze {(Rules() ? _rules!.FreezePeriod : false)}, "
      + $"gone {string.Join(" ", _gone.Keys)}, without {string.Join(" ", _without)}, asking {_ask != null}, {x.Names[0]} {x.Wins[0]} - {x.Wins[1]} {x.Names[1]}, sides {SideNow(0)} / {SideNow(1)}, on {x.Now?.Map.Title} ({x.At}), picks {string.Join(", ", x.Picks.Select(k => $"{k.Map.Title} by {k.By + 1}"))}; order {string.Join(", ", x.Order.Select(k => k.Map.Title))}; pictures {_pictures.Count} of {x.Pool.Count}, looking at {_look + 1}; turn {x.Turn + 1} of {string.Join("+", x.Teams[0])}/{string.Join("+", x.Teams[1])}, votes {string.Join(" ", _pickVotes.Select(v => $"{v.Key}:{v.Value + 1}"))}"));
  }
}
