using System.Globalization;
using System.Text.Json;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Cvars;

namespace CaptureThrows;

/// <summary>
/// Map vote in chat, for gamemodes whose playlist says so (CS2 Manager: Maps, "players vote"). When the match ends, or
/// the manager says the time per map is up (css_cs2m_vote on the console), the next five maps in the queue (after the current one, in queue order, so maps just played come back
/// last) are offered; !1 to !5 votes (again to change it). Once everyone on the server has voted, or after cs2m_vote_seconds, the most voted map wins (a tie or no
/// votes: one of the tied, at random) and the manager changes to it, so its rotation stays right. The manager keeps
/// the end screen up for the vote (mp_match_restart_delay) and turns CS2's own vote off (it only offers its map group).
/// A panel in the middle of the screen was tried (0.25, 0.26): CS2's end-of-match cards cover it, and during the last
/// round it was in the way.
/// </summary>
public partial class CaptureThrowsPlugin
{
  public FakeConVar<string> VoteSecondsCvar = new("cs2m_vote_seconds", "How long the map vote runs (10-120 s)", "25");
  private float VoteSeconds => Math.Clamp(CvarInt(VoteSecondsCvar, 25), 10, 120);
  private List<(int index, string title)>? _voteMaps;
  private readonly Dictionary<ulong, int> _votes = new();

  private void LoadVote()
  {
    for (var n = 1; n <= PickCommands; n++)
    {
      var choice = n;
      AddCommand($"css_{n}", $"Map {n} in the map vote, or for a versus pick", (p, _) =>
      {
        if (p == null || !p.IsValid || PickNumber(p, choice) || _voteMaps == null) return;
        if (choice > _voteMaps.Count) { p.PrintToChat(Tag + $"Pick 1 to {_voteMaps.Count}."); return; }
        _votes[p.SteamID] = choice - 1;
        p.PrintToChat(Tag + $"Your vote: \u0004{_voteMaps[choice - 1].title}");
        // Everyone on the server has voted: no need to wait.
        var voters = Utilities.GetPlayers().Where(q => q is { IsValid: true, IsBot: false, IsHLTV: false } && q.Connected == PlayerConnectedState.Connected).Select(q => q.SteamID);
        if (voters.All(_votes.ContainsKey)) EndVote();
      });
    }
    AddCommand("css_0", "A random map, for a versus pick", (p, _) => { if (p is { IsValid: true }) PickNumber(p, 0); });
    RegisterEventHandler<EventCsWinPanelMatch>((_, _) => { Get("/api/server/playlist", b => StartVote(b, false)); return HookResult.Continue; });
    AddCommand("css_cs2m_vote", "CS2 Manager: the time on this map is up, vote for the next (server console only)", (p, _) => { if (p == null) Get("/api/server/playlist", b => StartVote(b, true)); });
    RegisterListener<Listeners.OnMapStart>(_ => { _voteMaps = null; _votes.Clear(); });
  }

  private void StartVote(string? body, bool timeUp)
  {
    if (_voteMaps != null) return;   // one is running already (time up during the end screen)
    JsonElement pl;
    try { if (body == null) return; pl = JsonDocument.Parse(body).RootElement.Clone(); } catch { return; }
    if (pl.ValueKind != JsonValueKind.Object || !pl.TryGetProperty("vote", out var v) || v.ValueKind != JsonValueKind.True) return;
    var current = pl.TryGetProperty("index", out var ix) && ix.TryGetInt32(out var c) ? c : -1;
    var titles = pl.GetProperty("maps").EnumerateArray()
      .Select(e => e.TryGetProperty("title", out var t) && t.GetString() is { Length: > 0 } s ? s : e.GetProperty("map").GetString() ?? "?")
      .ToList();
    // The next five in the queue after the current map, wrapping round; never the current one.
    var start = current < 0 ? 0 : current + 1;
    var next = Enumerable.Range(0, titles.Count).Select(k => (start + k) % titles.Count).Where(k => k != current).Take(5).ToList();
    if (next.Count == 0) return;
    // A /map vote on one map makes way for this one.
    if (_mapVote != null) { _mapVote.Timer?.Kill(); Server.PrintToChatAll(Tag + $"The vote for \u0004{_mapVote.Title}\u0001 stops here."); _mapVote = null; }
    _voteMaps = next.Select(k => (k, titles[k])).ToList();
    _votes.Clear();
    Server.PrintToChatAll(Tag + (timeUp ? "Time is up. " : "") + $"Vote for the next map: type \u0004!1\u0001 to \u0004!{_voteMaps.Count}\u0001 ({VoteSeconds:0} seconds)");
    for (var k = 0; k < _voteMaps.Count; k++) Server.PrintToChatAll($" \u0004!{k + 1}\u0001 {_voteMaps[k].title}");
    var maps = _voteMaps;
    AddTimer(Math.Max(5f, VoteSeconds - 5f), () => { if (_voteMaps == maps) Server.PrintToChatAll(Tag + "5 seconds left to vote."); });
    AddTimer(VoteSeconds, () => { if (_voteMaps == maps) EndVote(); });
  }

  private void EndVote()
  {
    if (_voteMaps == null) return;
    var maps = _voteMaps;
    var counts = new int[maps.Count];
    foreach (var c in _votes.Values) counts[c]++;
    var best = counts.Max();
    var tied = Enumerable.Range(0, maps.Count).Where(k => counts[k] == best).ToList();
    var win = tied[Random.Shared.Next(tied.Count)];
    _voteMaps = null;
    _votes.Clear();
    Server.PrintToChatAll(Tag + (best == 0 ? $"No votes: \u0004{maps[win].title}\u0001 it is." : $"Next map: \u0004{maps[win].title}\u0001 ({best} vote{(best == 1 ? "" : "s")})."));
    Post("/api/server/map", $"{{\"index\":{maps[win].index.ToString(CultureInfo.InvariantCulture)}}}");
  }
}
