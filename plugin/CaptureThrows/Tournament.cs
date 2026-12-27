using System.Globalization;
using System.Text.Json;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Commands;
using CounterStrikeSharp.API.Modules.Cvars;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>
/// A tournament in the Versus gamemode (cs2m_tournament 1): /join, /team and /leave sign up, and once everyone on the server
/// is in and has a full team it starts by itself (an admin's /start does not wait: everyone on a side plays, spectators who
/// did not sign up stay out). Each match is a versus series (Versus.cs); everyone else watches. A team is out after its
/// second loss. The manager holds the bracket (tournament.rs, GET and POST /api/tournament), so it outlasts a map change and
/// a server restart: this file sends it what happens and plays the match it says is next.
/// </summary>
public partial class CaptureThrowsPlugin
{
  public FakeConVar<string> TournamentCvar = new("cs2m_tournament", "Versus: a tournament with a losers' bracket (1/0; CS2 Manager sets it from the map list)", "0");
  private bool TournamentOn => DraftOn && CvarInt(TournamentCvar, 0) == 1;

  private sealed record TourTeam(string Name, (ulong Id, string Name)[] Players, int Losses);
  /// <summary>Teams: their numbers, which is also their seeding.</summary>
  private sealed record TourMatch(string Id, string Title, int[] Teams, int BestOf);
  private sealed record Tour(string State, bool Complete, bool RandomTeams, int Size, TourTeam[] Teams, (ulong Id, string Name)[] Solo, TourMatch? Now, (string Title, int[] Teams)? Then, int Champion)
  {
    public bool Has(ulong id) => Solo.Any(p => p.Id == id) || Teams.Any(t => t.Players.Any(p => p.Id == id));
    public int Players => Solo.Length + Teams.Sum(t => t.Players.Count(p => !IsBotNumber(p.Id)));
  }

  private const long StartMs = 15_000;      // from "everyone is in" to the start
  private const long SettleMs = 60_000;     // a player who is connected but still loading is waited for this long
  private const long RetryMs = 5_000;

  private Tour? _tour;
  private TourMatch? _tourMatch;                       // the match the series is
  private bool _tourFlip;                              // the coin turned the match's teams round for the series
  private long _tourAsked;                             // when the manager was last asked
  private long _tourStart;                             // sign-ups: when it starts by itself
  private bool _tourHold;                              // someone stopped that: not again until a sign-up changes
  private bool _tourPaused;                            // a match was stopped: /start goes on
  private bool _tourBusy;                              // an answer is on its way
  private long _gather;                                // a team of the next match is missing since
  private long _settle;                                // both teams are here since
  private string _announced = "";                      // the match that was announced
  private readonly HashSet<int> _tourAway = new();     // teams that lost by not being there: not waited for again
  private readonly Queue<string> _tourOut = new();     // results the manager does not have yet
  private long _tourOutAt;
  private bool _tourSending;
  private bool _tourDrawn;                             // the match on was skipped (two teams of bots)
  private bool _botsPlay;                              // console test: goes on with nobody on the server

  /// <summary>A tournament is under way: the maps are its business.</summary>
  private bool TourRunning => TournamentOn && _tour is { State: "running" };

  private void LoadTournament()
  {
    AddCommand("css_join", "Tournament: sign up, or join a team", (p, i) => Cmd(p, i, () => Join(p!, Arg(i))));
    AddCommand("css_team", "Tournament: make a team", (p, i) => Cmd(p, i, () => MakeTeam(p!, Arg(i))));
    AddCommand("css_leave", "Tournament: take your sign-up back", (p, i) => Cmd(p, i, () => Leave(p!)));
    AddCommand("css_bracket", "Tournament: how it stands", (p, i) => Cmd(p, i, () => SayBracket(p!.PrintToChat)));
    AddCommand("css_start", "Tournament: start without waiting for the rest (admins)", (p, i) => Cmd(p, i, () => StartTour(p!, Arg(i).ToLowerInvariant())));
    AddCommand("css_cs2m_tournament", "CS2 Manager: the tournament changed (server console only); start | bots [n] [play], for testing", (p, i) =>
    {
      if (p != null) return;
      if (i.GetArg(1) == "start") ForceStart(Server.PrintToChatAll);
      else if (i.GetArg(1) == "bots") { _botsPlay = i.GetArg(3) == "play"; TourDo(new() { ["do"] = "bots", ["count"] = int.TryParse(i.GetArg(2), out var n) ? n : 4 }, (_, m) => { Console.WriteLine($"[CaptureThrows] tournament: {m}"); ForceStart(t => Console.WriteLine("[CaptureThrows] " + t)); }); }
      else FetchTour();
      Console.WriteLine($"[CaptureThrows] tournament: on {TournamentOn}, {_tour?.State ?? "unknown"}, {_tour?.Teams.Length ?? 0} teams, now {_tour?.Now?.Id ?? "-"} {_tour?.Now?.Title}, playing {_tourMatch?.Id ?? "-"}, paused {_tourPaused}, unsent {_tourOut.Count}");
    });
    RegisterListener<Listeners.OnMapStart>(_ => { (_gather, _settle, _tourStart, _tourBusy, _crowdSaid) = (0, 0, 0, false, false); _announced = ""; _crowdUntil = Ms + CrowdMs; });
    RegisterListener<Listeners.OnMapEnd>(() =>
    {
      var on = _seen.Where(x => Ms - x.Value < 5_000 && _tour?.Has(x.Key) == true).Select(x => x.Key).ToList();
      _seen.Clear();
      if (on.Count == 0) return;   // the map ended twice (a Workshop map is left through another one): still the same people
      _crowd.Clear();
      _crowd.UnionWith(on);
    });
  }

  // ------------------------------------------------------------------ those who watch

  private readonly Dictionary<ulong, long> _seen = new();   // who is on the server, and when last
  private readonly HashSet<ulong> _crowd = new();           // the tournament's players who were on when the map changed and are not in yet
  private long _crowdUntil;
  private bool _crowdSaid;
  /// <summary>The time to wait for a missing player, but never under 3 minutes: a Workshop map takes some that long to get.</summary>
  private long CrowdMs => _waitTest > 0 ? _waitTest : Math.Max(WaitMs, 180_000);

  /// <summary>Every second.</summary>
  private void SeeCrowd()
  {
    foreach (var q in Humans())
    {
      _seen[q.SteamID] = Ms;
      if (In(q.SteamID) != null) _crowd.Remove(q.SteamID);
    }
  }

  /// <summary>
  /// True while a player of the tournament who only watches this match is still loading the map: nobody should miss the start of
  /// it. Who left before the map changed is not waited for, and an admin's /start does not wait.
  /// </summary>
  private bool WaitForCrowd(long now)
  {
    if (_crowd.Count == 0) return false;
    var names = string.Join(", ", _crowd.Select(id => TourName(id) ?? "a player"));
    if (now >= _crowdUntil)
    {
      _crowd.Clear();
      Server.PrintToChatAll(Tag + $"Going on without {names}.");
      return false;
    }
    if (!_crowdSaid && Humans().Any(q => In(q.SteamID) != null))
    {
      _crowdSaid = true;
      Server.PrintToChatAll(Tag + $"Waiting for \u0004{names}\u0001 to load the map, {Minutes(CrowdMs)} at most. An admin's \u0004/start\u0001 does not wait.");
    }
    return true;
  }

  // ------------------------------------------------------------------ the manager

  private static Tour? ReadTour(JsonElement j)
  {
    try
    {
      (ulong, string)[] People(JsonElement a) => a.EnumerateArray().Select(p => (ulong.TryParse(p.GetProperty("steamid").GetString(), out var id) ? id : 0, p.GetProperty("name").GetString() ?? "?")).ToArray();
      static int[] Two(JsonElement a) => a.EnumerateArray().Select(t => t.GetInt32()).ToArray();
      var set = j.GetProperty("settings");
      var on = set.ValueKind == JsonValueKind.Object;
      var now = j.GetProperty("current");
      var then = j.GetProperty("then");
      return new(j.GetProperty("state").GetString() ?? "", j.GetProperty("complete").GetBoolean(), on && set.GetProperty("randomTeams").GetBoolean(), on ? set.GetProperty("teamSize").GetInt32() : 1,
        j.GetProperty("teams").EnumerateArray().Select(t => new TourTeam(t.GetProperty("name").GetString() ?? "?", People(t.GetProperty("players")), t.GetProperty("losses").GetInt32())).ToArray(),
        People(j.GetProperty("solo")),
        now.ValueKind != JsonValueKind.Object ? null : new(now.GetProperty("id").GetString()!, now.GetProperty("title").GetString() ?? "", Two(now.GetProperty("teams")), now.GetProperty("bestOf").GetInt32()),
        then.ValueKind != JsonValueKind.Object ? null : (then.GetProperty("title").GetString() ?? "", Two(then.GetProperty("teams"))),
        j.GetProperty("champion").ValueKind == JsonValueKind.Number ? j.GetProperty("champion").GetInt32() : -1);
    }
    catch (Exception e) { Console.WriteLine($"[CaptureThrows] tournament: {e.Message}"); return null; }
  }

  private void TakeTour(Tour? t)
  {
    if (t == null) return;
    // The page ended it, or put a result right, while its match was being played.
    if (_tourMatch != null && _series != null && _phase != Phase.Over && t.Now?.Id != _tourMatch.Id && _tourOut.Count == 0)
    {
      _tourMatch = null;
      EndSeries("This match was decided in CS2 Manager.");
    }
    if (t.State != "running") { _tourPaused = false; _tourAway.Clear(); }
    if (_tour is { State: "running" } && t.State == "done" && t.Champion >= 0) Server.PrintToChatAll(Tag + $"\u0004{t.Teams[t.Champion].Name}\u0001 wins the tournament!");
    _tour = t;
  }

  private void FetchTour()
  {
    _tourAsked = Ms;
    Get("/api/tournament", body =>
    {
      try { if (body != null && _tourOut.Count == 0) TakeTour(ReadTour(JsonDocument.Parse(body).RootElement)); }
      catch (JsonException) { /* asked again */ }
    });
  }

  /// <summary>One action; <paramref name="then"/> gets whether it worked and what to say about it, on the game's thread.</summary>
  private void TourDo(Dictionary<string, object?> what, Action<bool, string>? then = null)
  {
    what["game"] = true;
    Post("/api/tournament", JsonSerializer.Serialize(what), (status, body) => Server.NextFrame(() =>
    {
      var (ok, message) = (status is >= 200 and < 300, status == 0 ? "Could not reach CS2 Manager." : "That did not work.");
      try
      {
        var j = JsonDocument.Parse(body).RootElement;
        if (ok) { message = j.GetProperty("message").GetString() ?? ""; _tourHold = false; TakeTour(ReadTour(j.GetProperty("tournament"))); }
        else if (j.TryGetProperty("error", out var e)) message = e.GetString() ?? message;
      }
      catch (Exception) { ok = false; }
      then?.Invoke(ok, message);
    }));
  }

  /// <summary>Results go out in order and again until the manager has them; the next match waits for that.</summary>
  private void TourSend()
  {
    if (_tourOut.Count == 0 || _tourSending || Ms < _tourOutAt) return;
    _tourSending = true;
    _tourOutAt = Ms + RetryMs;
    Post("/api/tournament", _tourOut.Peek(), (status, body) => Server.NextFrame(() =>
    {
      _tourSending = false;
      if (status is 0 or >= 500) return;   // tried again
      _tourOut.Dequeue();
      if (status >= 300) { Console.WriteLine($"[CaptureThrows] tournament: the manager refused a result: {body}"); FetchTour(); return; }
      try { TakeTour(ReadTour(JsonDocument.Parse(body).RootElement.GetProperty("tournament"))); } catch (Exception) { FetchTour(); return; }
      SayNext();
    }));
  }

  /// <summary><paramref name="winner"/>: its place in the match, 0 or 1; maps in the same order.</summary>
  private void SendResult(TourMatch m, int winner, int[] maps, string why = "")
  {
    _tourOut.Enqueue(JsonSerializer.Serialize(new { @do = "result", game = true, match = m.Id, winner, maps, why }));
    (_gather, _settle, _announced) = (0, 0, "");
    TourSend();
  }

  // ------------------------------------------------------------------ signing up

  private string TourTeamName(int team) => _tour is { } t && team >= 0 && team < t.Teams.Length ? t.Teams[team].Name : "?";

  private string? TourName(ulong id) => _tour?.Teams.SelectMany(t => t.Players).FirstOrDefault(p => p.Id == id).Name;

  private bool SignUp(CCSPlayerController p)
  {
    if (!TournamentOn) p.PrintToChat(Tag + (DraftOn ? "No tournament in this gamemode: \u0004/ready\u0001 for a versus series." : "No tournament in this gamemode."));
    return TournamentOn;
  }

  private Dictionary<string, object?> From(CCSPlayerController p, string what) => new() { ["do"] = what, ["steamid"] = p.SteamID.ToString(CultureInfo.InvariantCulture), ["name"] = p.PlayerName };

  private void Join(CCSPlayerController p, string team)
  {
    if (!SignUp(p)) return;
    var b = From(p, "enter");
    b["team"] = team;
    var had = _tour?.Has(p.SteamID) == true;
    if (had && team == "" && _tour is { State: "signup" }) { SayBracket(p.PrintToChat); return; }
    TourDo(b, (ok, message) =>
    {
      if (!ok) { if (p.IsValid) p.PrintToChat(Tag + message); return; }
      Server.PrintToChatAll(Tag + message + " " + SoFar());
      if (p.IsValid && team == "" && _tour is { Size: > 1, RandomTeams: false })
      {
        p.PrintToChat(Tag + "\u0004/team <name>\u0001 makes a team, \u0004/join <team>\u0001 joins one, \u0004/fill\u0001 puts bots in your team's free places. Without a team you get a free place at the start.");
        SayTourTeams(p.PrintToChat);
      }
    });
  }

  private void MakeTeam(CCSPlayerController p, string name)
  {
    if (!SignUp(p)) return;
    var b = From(p, "team");
    b["team"] = name;
    TourDo(b, (ok, message) => { if (ok) Server.PrintToChatAll(Tag + message + $" \u0004/join {(_tour?.Teams.Length ?? 1)}\u0001 joins it."); else if (p.IsValid) p.PrintToChat(Tag + message); });
  }

  private void Leave(CCSPlayerController p)
  {
    if (!SignUp(p)) return;
    TourDo(From(p, "leave"), (ok, message) => { if (ok) Server.PrintToChatAll(Tag + message + " " + SoFar()); else if (p.IsValid) p.PrintToChat(Tag + message); });
  }

  private string SoFar() => _tour is not { } t ? "" : t.Size == 1 ? $"{t.Players} so far." : $"{t.Players} player{(t.Players == 1 ? "" : "s")} so far.";

  private void SayTourTeams(Action<string> say)
  {
    if (_tour is not { } t) return;
    for (var i = 0; i < t.Teams.Length; i++) say($" \u0004{i + 1}. {t.Teams[i].Name}\u0001" + (t.Size > 1 ? $" ({t.Teams[i].Players.Length} of {t.Size}): {string.Join(", ", t.Teams[i].Players.Select(q => q.Name))}" : ""));
    if (t.Solo.Length > 0) say($" \u0008No team yet: {string.Join(", ", t.Solo.Select(q => q.Name))}");
  }

  private void StartTour(CCSPlayerController p, string arg)
  {
    if (!SignUp(p)) return;
    if (TourRunning)
    {
      if (_crowd.Count > 0 && (IsAdmin(p) || Humans().Count() == 1)) _crowdUntil = 0;
      else if (!_tourPaused) p.PrintToChat(Tag + "It is running already: \u0004/bracket\u0001.");
      else { _tourPaused = false; Server.PrintToChatAll(Tag + "The tournament goes on."); }
      return;
    }
    var alone = Humans().Count() == 1;
    if (!IsAdmin(p) && !alone) { p.PrintToChat(Tag + "It starts by itself once everyone on the server is in. Only an admin starts it without the rest."); return; }
    _botsPlay = false;
    if (arg is "bots" or "bot")
    {
      void Fill() => TourDo(new() { ["do"] = "bots" }, (ok, message) => { if (ok) ForceStart(p.PrintToChat); else if (p.IsValid) p.PrintToChat(Tag + message); });
      if (_tour?.Has(p.SteamID) == true) Fill(); else TourDo(From(p, "enter"), (_, _) => Fill());
    }
    else ForceStart(p.PrintToChat);
  }

  /// <summary>Everyone on a side plays, signed up or not; spectators only when they signed up.</summary>
  private void ForceStart(Action<string> refused)
  {
    var players = Humans().Where(OnASide).Select(q => new { steamid = q.SteamID.ToString(CultureInfo.InvariantCulture), name = q.PlayerName }).ToList();
    BeginTour(new() { ["do"] = "start", ["force"] = true, ["players"] = players }, refused);
  }

  private void BeginTour(Dictionary<string, object?> start, Action<string> refused)
  {
    _tourStart = 0;
    _tourBusy = true;
    TourDo(start, (ok, message) =>
    {
      _tourBusy = false;
      if (!ok) { _tourHold = true; refused(Tag + message); return; }
      _ready.Clear();
      _tourAway.Clear();
      (_tourPaused, _gather, _settle, _announced) = (false, 0, 0, "");
      Server.PrintToChatAll(Tag + message + " A team is out after its second loss. \u0004/bracket\u0001 shows how it stands.");
      if (_tour is { Size: > 1 }) SayTourTeams(Server.PrintToChatAll);
    });
  }

  /// <summary>/c while it is about to start.</summary>
  private bool CancelTourStart(CCSPlayerController p)
  {
    if (!TournamentOn || _tourStart == 0) return false;
    (_tourStart, _tourHold) = (0, true);
    Server.PrintToChatAll(Tag + $"{p.PlayerName} stopped the start. An admin's \u0004/start\u0001 starts it, or the next sign-up.");
    return true;
  }

  // ------------------------------------------------------------------ match after match

  /// <summary>Every second while no series runs.</summary>
  private void TournamentTick(long now)
  {
    if (_tourOut.Count > 0 || _tourBusy || _starting) return;
    if (now - _tourAsked > (_tour == null ? RetryMs : 30_000)) FetchTour();
    if (_tour is not { } t) return;
    if (t.State != "running") { SignUps(t, now); return; }
    if (_tourPaused || t.Now is not { } m) return;
    var teams = m.Teams.Select(i => t.Teams[i].Players.Select(p => p.Id).ToArray()).ToArray();
    // Nobody of the tournament is on (a restarted server): no clock runs.
    if (!_botsPlay && !Humans().Any(q => t.Has(q.SteamID))) { (_gather, _settle) = (0, 0); return; }
    if (_announced != m.Id) { _announced = m.Id; SayNext(); }
    var names = m.Teams.Select(TourTeamName).ToArray();
    var here = teams.Select(Present).ToArray();
    for (var i = 0; i < 2; i++) if (here[i]) _tourAway.Remove(m.Teams[i]);
    if (here[0] && here[1])
    {
      (_ask, _gather) = (null, 0);
      if (_settle == 0) _settle = now;
      // Someone still loading is waited for; someone who is not on the server is not (the match itself asks about them).
      if (now - _settle < SettleMs && teams.SelectMany(x => x).Any(id => !IsBot(id) && Member(id) != null && In(id) == null)) return;
      if (WaitForCrowd(now)) return;
      _settle = 0;
      _botsVote = false;
      StartDraft(teams, m);
      return;
    }
    _settle = 0;
    var gone = here[0] ? 1 : here[1] ? 0 : -1;
    if (gone >= 0 && _tourAway.Contains(m.Teams[gone])) { WalkOver(m, gone); return; }
    if (_gather == 0)
    {
      _gather = now;
      Server.PrintToChatAll(Tag + (gone < 0 ? $"Nobody of {names[0]} and {names[1]} is here" : $"Nobody of \u0004{names[gone]}\u0001 is here") + $": waiting {Minutes(WaitMs)}.");
    }
    if (now - _gather < WaitMs) return;
    switch (AskAbout(teams, names, teams.SelectMany(x => x).Where(id => !Here(id)).ToList(), now))
    {
      case Verdict.Wait: _gather = now; break;
      case Verdict.GiveUp: WalkOver(m, gone >= 0 ? gone : m.Teams[0] > m.Teams[1] ? 0 : 1); break;
    }
  }

  /// <summary>One side is not there: the match goes to the other.</summary>
  private void WalkOver(TourMatch m, int loser)
  {
    _tourAway.Add(m.Teams[loser]);
    Server.PrintToChatAll(Tag + $"{m.Title}: {TourTeamName(m.Teams[loser])} is not here, \u0004{TourTeamName(m.Teams[1 - loser])}\u0001 goes on.");
    SendResult(m, 1 - loser, new[] { 0, 0 }, "not there");
  }

  private void SignUps(Tour t, long now)
  {
    var humans = Humans().ToList();
    var missing = humans.Where(q => !t.Has(q.SteamID)).ToList();
    if (t.State == "signup" && t.Complete && humans.Count > 0 && missing.Count == 0 && !_tourHold)
    {
      if (_tourStart == 0)
      {
        _tourStart = now + StartMs;
        Server.PrintToChatAll(Tag + $"Everyone is in: the tournament starts in {StartMs / 1000} seconds. \u0004/c\u0001 stops that.");
      }
      else if (now >= _tourStart) BeginTour(new() { ["do"] = "start" }, Server.PrintToChatAll);
      return;
    }
    if (_tourStart != 0) { _tourStart = 0; Server.PrintToChatAll(Tag + "The start is off: not everyone is in any more."); }
    if (now < _nextNag || humans.Count == 0) return;
    _nextNag = now + 60_000;
    Server.PrintToChatAll(Tag + HowToJoin(t)
      + (humans.Count == 1 ? " Alone: \u0004/start bots\u0001." : missing.Count is > 0 and <= 5 && t.Players > 0 ? $" Not in yet: {string.Join(", ", missing.Select(q => q.PlayerName))}." : ""));
  }

  private string HowToJoin(Tour t) => $"Tournament, {t.Size}v{t.Size}, out after two losses: "
    + (t.Size == 1 ? "\u0004/join\u0001 to play" : t.RandomTeams ? "\u0004/join\u0001 to play, the teams are drawn" : "\u0004/team <name>\u0001 makes a team, \u0004/join\u0001 joins one") + "." + (t.State == "signup" ? " " + SoFar() : "");

  /// <summary>For one player who just came in: how to sign up, or what is being played.</summary>
  private void GreetTour(CCSPlayerController p)
  {
    if (_tour is not { } t) return;
    if (t.State == "running")
    {
      SayBracket(p.PrintToChat);
      if (!t.Has(p.SteamID)) p.PrintToChat(Tag + "Sign-ups are closed until this tournament is over: you watch.");
    }
    else if (t.Has(p.SteamID) && t.State == "signup") p.PrintToChat(Tag + $"You are in the tournament. {SoFar()} \u0004/bracket\u0001 shows who else.");
    else
    {
      p.PrintToChat(Tag + HowToJoin(t) + (Humans().Count() == 1 ? " Alone: \u0004/start bots\u0001." : ""));
      if (t.Size > 1 && !t.RandomTeams && t.State == "signup") SayTourTeams(p.PrintToChat);
    }
  }

  /// <summary>What is played now and after it.</summary>
  private void SayNext()
  {
    if (_tour is not { State: "running", Now: { } m } t) return;
    _announced = m.Id;
    Server.PrintToChatAll(Tag + $"Next, {m.Title}: \u0004{TourTeamName(m.Teams[0])}\u0001 against \u0004{TourTeamName(m.Teams[1])}\u0001, best of {m.BestOf}."
      + (t.Then is { } n ? $" After that: {TourTeamName(n.Teams[0])} against {TourTeamName(n.Teams[1])}." : ""));
  }

  private void SayBracket(Action<string> say)
  {
    if (!TournamentOn) { say(Tag + "No tournament in this gamemode."); return; }
    if (_tour is not { } t) { say(Tag + "Asking CS2 Manager, try again in a moment."); FetchTour(); return; }
    if (t.State == "signup")
    {
      say(Tag + $"Sign-ups are open, {t.Size}v{t.Size}. {SoFar()} It starts once everyone on the server is in.");
      SayTourTeams(say);
      return;
    }
    if (t.Champion >= 0) say(Tag + $"\u0004{TourTeamName(t.Champion)}\u0001 won the tournament. \u0004/join\u0001 opens the next one.");
    else if (_tourMatch is { } on && _series is { } s) say(Tag + $"Now, {on.Title}: \u0004{s.Names[0]} {s.Wins[0]} - {s.Wins[1]} {s.Names[1]}\u0001, best of {s.BestOf}.");
    else if (t.Now is { } m) say(Tag + $"Next, {m.Title}: \u0004{TourTeamName(m.Teams[0])}\u0001 against \u0004{TourTeamName(m.Teams[1])}\u0001.{(_tourPaused ? " Stopped: \u0004/start\u0001 goes on." : "")}");
    if (t.Champion < 0 && t.Then is { } n) say($" After that: {TourTeamName(n.Teams[0])} against {TourTeamName(n.Teams[1])}");
    var final = t.Champion >= 0;
    foreach (var (label, list) in new[] { ("No loss", t.Teams.Where(x => x.Losses == 0)), ("One loss", t.Teams.Where(x => x.Losses == 1)), ("Out", t.Teams.Where(x => x.Losses > 1)) })
      if (list.Select(x => x.Name).ToList() is { Count: > 0 } l && !final) say($" \u0004{label}:\u0001 {string.Join(", ", l)}");
  }

  // ------------------------------------------------------------------ from the series

  /// <summary>The series' order of the teams back to the match's.</summary>
  private int[] TourMaps(Series s) => _tourFlip ? new[] { s.Wins[1], s.Wins[0] } : new[] { s.Wins[0], s.Wins[1] };

  /// <summary>Which team of the series is seeded lower.</summary>
  private int WorseSeed() => _tourMatch is { } m && (m.Teams[0] > m.Teams[1]) != _tourFlip ? 0 : 1;

  /// <summary>For the page: how the match stands.</summary>
  private void TourLive(Series s)
  {
    if (_tourMatch is { } m) TourDo(new() { ["do"] = "live", ["match"] = m.Id, ["maps"] = TourMaps(s), ["map"] = s.Now?.Map.Title ?? "" });
  }

  private void TourSeriesOver(Series s)
  {
    if (_tourMatch is not { } m) return;
    if (s.Leader < 0) { Server.PrintToChatAll(Tag + "It ended level: this match is played again."); return; }
    for (var i = 0; i < 2; i++) if (!Present(s.Teams[i])) _tourAway.Add(m.Teams[_tourFlip ? 1 - i : i]);
    Server.PrintToChatAll(Tag + $"\u0004{s.Names[s.Leader]}\u0001 wins the {m.Title.ToLowerInvariant()}!");
    SendResult(m, _tourFlip ? 1 - s.Leader : s.Leader, TourMaps(s), _tourDrawn ? "drawn" : s.Wins.Max() >= s.Needed && s.At > 0 ? "" : "given up");
  }

  private void PauseTour()
  {
    if (!TourRunning) return;
    _tourPaused = true;
    Server.PrintToChatAll(Tag + "The tournament waits here: \u0004/start\u0001 plays this match from the beginning.");
  }
}
