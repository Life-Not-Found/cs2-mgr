using System.Net.Http.Headers;
using System.Text.Json;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;

namespace CaptureThrows;

/// <summary>
/// The gamemode's map playlist, run by CS2 Manager. /map lists it; /map N, /map <name> (mirage, kitsune) or /map next starts a vote (!yes / !no,
/// 20 s; it passes with more yes than no, at once when more than half the players said yes); alone on the server the
/// map just changes. /map N -f (full admins) changes at once. The proposer or an admin cancels with /c. Map changes go
/// through the manager so its rotation stays right. The end of a match is reported to the manager, which changes map
/// then if the gamemode asks for it.
/// </summary>
public partial class CaptureThrowsPlugin
{
    private sealed class MapVote
    {
        public ulong By;
        public string Body = "{}";
        public string Title = "";
        public readonly HashSet<ulong> Yes = new(), No = new();
        public float Ends;
        public CounterStrikeSharp.API.Modules.Timers.Timer? Timer;
    }

    private const float MapVoteSeconds = 20f;
    private MapVote? _mapVote;

    private void LoadMaps()
    {
        AddCommand("css_map", "The map playlist; /map <number>, /map <name> or /map next starts a vote (-f: change now, full admins)", (p, i) => Cmd(p, i, () => MapCommand(p!, Arg(i))));
        foreach (var (cmd, yes) in new[] { ("css_yes", true), ("css_y", true), ("css_no", false) })
            AddCommand(cmd, yes ? "Vote yes on a map change" : "Vote no on a map change", (p, _) => { if (p is { IsValid: true }) MapVoteCast(p, yes); });
        // /n is short for both: no while a vote runs, else the trainer's next one.
        AddCommand("css_n", "Trainer: next one; no while a map vote runs", (p, i) => { if (p is { IsValid: true } && _mapVote != null) MapVoteCast(p, false); else TrainNext(p, i); });
        AddCommand("css_next", "Trainer: next one", TrainNext);
        RegisterEventHandler<EventCsWinPanelMatch>((_, _) => { Post("/api/server/match-end", "{}"); return HookResult.Continue; });
        RegisterListener<Listeners.OnMapEnd>(() => { _mapVote?.Timer?.Kill(); _mapVote = null; });
    }

    private static IEnumerable<CCSPlayerController> Humans() =>
        Utilities.GetPlayers().Where(q => q is { IsValid: true, IsBot: false, IsHLTV: false } && q.Connected == PlayerConnectedState.Connected);

    private void MapCommand(CCSPlayerController p, string arg)
    {
        var words = arg.Split(' ', StringSplitOptions.RemoveEmptyEntries).ToList();
        var force = words.RemoveAll(w => w.Equals("-f", StringComparison.OrdinalIgnoreCase)) > 0;
        if (words.Count == 0) { Get("/api/server/playlist", body => { if (p.IsValid) ListMaps(p, body); }); return; }
        var what = string.Join(' ', words);
        if (force && !IsRoot(p)) { p.PrintToChat(Tag + "Only full admins force it: \u0004/map " + what + "\u0001 starts a vote."); return; }
        if ((_series != null || TourRunning) && !force) { p.PrintToChat(Tag + "A versus series is running: \u0004/ready\u0001 shows its maps, an admin's \u0004/c\u0001 stops it."); return; }
        if (_mapVote != null && !force) { p.PrintToChat(Tag + $"A vote for \u0004{_mapVote.Title}\u0001 is running: \u0004!yes\u0001 or \u0004!no"); return; }
        if (_voteMaps != null) { p.PrintToChat(Tag + "The vote for the next map is running: type its number, e.g. \u0004!1"); return; }
        var next = what.Equals("next", StringComparison.OrdinalIgnoreCase);
        if (!next && !int.TryParse(what, out _))
        {
            // A name: the manager finds the playlist entry (mirage = de_mirage, kitsune = surf_kitsune).
            Get("/api/server/map/find?q=" + Uri.EscapeDataString(what), body =>
            {
                if (!p.IsValid) return;
                JsonElement r = default;
                try { if (body != null) r = JsonDocument.Parse(body).RootElement; } catch { /* below */ }
                if (r.ValueKind != JsonValueKind.Object) { p.PrintToChat(Tag + "Could not reach CS2 Manager."); return; }
                if (r.TryGetProperty("index", out var ix) && ix.TryGetInt32(out var at)) { ChangeOrVote(p, $"{{\"index\":{at}}}", Title(r), force); return; }
                var found = r.TryGetProperty("matches", out var ms) ? ms.EnumerateArray().Select(m => $"\u0004{m.GetProperty("index").GetInt32() + 1}\u0001 {Title(m)}").ToList() : new();
                p.PrintToChat(Tag + (found.Count == 0
                    ? $"No \u0004{what}\u0001 in the map list: \u0004/map\u0001 lists them."
                    : $"Which one? {string.Join(", ", found)}: \u0004/map <number>"));
            });
            return;
        }
        if (!next && !(int.TryParse(what, out var n) && n >= 1)) { p.PrintToChat(Tag + "Which one? \u0004/map\u0001 lists them, then e.g. \u0004/map 2\u0001, \u0004/map mirage\u0001 or \u0004/map next"); return; }
        Get("/api/server/playlist", body =>
        {
            if (!p.IsValid) return;
            JsonElement pl = default;
            try { if (body != null) pl = JsonDocument.Parse(body).RootElement; } catch { /* below */ }
            if (pl.ValueKind != JsonValueKind.Object || !pl.TryGetProperty("maps", out var maps) || maps.GetArrayLength() == 0)
            {
                p.PrintToChat(Tag + (body == null ? "Could not reach CS2 Manager." : "This gamemode has no map playlist."));
                return;
            }
            var count = maps.GetArrayLength();
            var index = pl.TryGetProperty("index", out var ix) && ix.TryGetInt32(out var cur) ? cur : -1;
            var to = next ? (index + 1) % count : int.Parse(what) - 1;
            if (to >= count) { p.PrintToChat(Tag + $"There {(count == 1 ? "is 1 map" : $"are {count} maps")}: \u0004/map\u0001 lists them."); return; }
            ChangeOrVote(p, next ? "{}" : $"{{\"index\":{to}}}", Title(maps[to]), force);
        });
    }

    private static string Title(JsonElement e) =>
        e.TryGetProperty("title", out var t) && t.GetString() is { Length: > 0 } tt ? tt : e.GetProperty("map").GetString() ?? "?";

    /// Changes now (forced, or alone on the server) or starts the !yes / !no vote. <paramref name="req"/> is the body for
    /// POST /api/server/map.
    private void ChangeOrVote(CCSPlayerController p, string req, string title, bool force)
    {
        if (force || Humans().Count() <= 1)
        {
            if (_mapVote != null) { _mapVote.Timer?.Kill(); _mapVote = null; }
            Server.PrintToChatAll(Tag + $"{p.PlayerName} is changing the map to \u0004{title}\u0001...");
            Post("/api/server/map", req);
            return;
        }
        if (_mapVote != null) return;
        var v = _mapVote = new MapVote { By = p.SteamID, Body = req, Title = title, Ends = Server.CurrentTime + MapVoteSeconds };
        v.Yes.Add(p.SteamID);
        Server.PrintToChatAll(Tag + $"{p.PlayerName} wants to change the map to \u0004{title}\u0001: \u0004!yes\u0001 or \u0004!no\u0001 ({MapVoteSeconds:0} s).");
        var warned = false;
        v.Timer = AddTimer(1f, () =>
        {
            if (_mapVote != v) return;
            var left = v.Ends - Server.CurrentTime;
            if (left <= 0) { EndMapVote(); return; }
            if (left <= 5 && !warned) { warned = true; Server.PrintToChatAll(Tag + $"5 seconds left to vote on \u0004{title}\u0001: \u0004!yes\u0001 or \u0004!no"); }
        }, CounterStrikeSharp.API.Modules.Timers.TimerFlags.REPEAT | CounterStrikeSharp.API.Modules.Timers.TimerFlags.STOP_ON_MAPCHANGE);
    }

    private void MapVoteCast(CCSPlayerController p, bool yes)
    {
        var v = _mapVote;
        if (v == null) { p.PrintToChat(Tag + "No map vote is running."); return; }
        (yes ? v.Yes : v.No).Add(p.SteamID);
        (yes ? v.No : v.Yes).Remove(p.SteamID);
        p.PrintToChat(Tag + $"You voted {(yes ? "yes" : "no")} on \u0004{v.Title}\u0001.");
        var humans = Humans().Select(q => q.SteamID).ToList();
        var y = v.Yes.Count(humans.Contains);
        var no = v.No.Count(humans.Contains);
        // Decided before the time is up: more than half said yes, or yes can no longer pass, or everyone voted.
        if (y * 2 > humans.Count || (humans.Count - no) * 2 <= humans.Count || humans.All(h => v.Yes.Contains(h) || v.No.Contains(h))) EndMapVote();
    }

    private void EndMapVote()
    {
        var v = _mapVote;
        if (v == null) return;
        v.Timer?.Kill();
        _mapVote = null;
        var humans = Humans().Select(q => q.SteamID).ToList();
        var (y, no) = (v.Yes.Count(humans.Contains), v.No.Count(humans.Contains));
        if (y > no)
        {
            Server.PrintToChatAll(Tag + $"Vote passed ({y} yes, {no} no): changing to \u0004{v.Title}\u0001...");
            Post("/api/server/map", v.Body);
        }
        else Server.PrintToChatAll(Tag + $"Vote failed ({y} yes, {no} no): staying on this map.");
    }

    private void CancelMapVote(CCSPlayerController p)
    {
        if (_mapVote == null) return;
        _mapVote.Timer?.Kill();
        Server.PrintToChatAll(Tag + $"{p.PlayerName} cancelled the vote for \u0004{_mapVote.Title}\u0001.");
        _mapVote = null;
    }

    private void ListMaps(CCSPlayerController p, string? body)
    {
        JsonElement pl = default;
        try { if (body != null) pl = JsonDocument.Parse(body).RootElement; } catch { /* shown as empty */ }
        if (pl.ValueKind != JsonValueKind.Object || !pl.TryGetProperty("maps", out var maps) || maps.GetArrayLength() == 0)
        {
            p.PrintToChat(Tag + (body == null ? "Could not reach CS2 Manager." : "This gamemode has no map playlist."));
            return;
        }
        var index = pl.TryGetProperty("index", out var ix) && ix.TryGetInt32(out var n) ? n : -1;
        p.PrintToChat(Tag + "Maps: \u0004/map <number or name>\u0001" + (maps.GetArrayLength() > 1 ? " or \u0004/map next\u0001" : "") + " starts a vote"
            + (IsRoot(p) ? " (add -f to change now)." : "."));
        var i = 0;
        foreach (var e in maps.EnumerateArray())
        {
            var title = e.TryGetProperty("title", out var t) && t.GetString() is { Length: > 0 } s ? s : e.GetProperty("map").GetString() ?? "?";
            p.PrintToChat($" \u0004{i + 1}\u0001 {title}" + (i == index ? "  (now)" : ""));
            i++;
        }
    }

    /// <summary>GET from the manager; <paramref name="then"/> runs on the game thread with the body (null on failure).</summary>
    private void Get(string path, Action<string?> then)
    {
        var url = Config.ManagerUrl.TrimEnd('/') + path;
        var token = Config.Token;
        _ = Task.Run(async () =>
        {
            string? body = null;
            try
            {
                using var req = new HttpRequestMessage(HttpMethod.Get, url);
                if (!string.IsNullOrEmpty(token)) req.Headers.Authorization = new AuthenticationHeaderValue("Bearer", token);
                using var res = await Http.SendAsync(req);
                if (res.IsSuccessStatusCode) body = await res.Content.ReadAsStringAsync();
                else Console.WriteLine($"[CaptureThrows] {path}: manager answered {(int)res.StatusCode}");
            }
            catch (Exception e) { Console.WriteLine($"[CaptureThrows] could not reach {url}: {e.Message}"); }
            Server.NextFrame(() => then(body));
        });
    }
}
