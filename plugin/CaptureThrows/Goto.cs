using System.Net.Http.Headers;
using System.Text.Json;
using System.Text.Json.Serialization;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Admin;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>
/// "Go to in CS2" in CS2 Manager: the manager starts the server or changes map, and keeps the lineup or jump waiting at
/// GET /api/server/goto. The plugin puts the player there when an admin spawns on that map, or at once when the manager
/// says `css_cs2m_goto` on the console (the admin is already in), then tells the manager it is done (DELETE).
/// Without any admins in CS2 Manager, any player counts.
/// </summary>
public partial class CaptureThrowsPlugin
{
    private sealed class PendingGoto
    {
        [JsonPropertyName("map")] public string Map { get; set; } = "";
        [JsonPropertyName("lineup")] public Lineup? Lineup { get; set; }
        [JsonPropertyName("jump")] public SkillJump? Jump { get; set; }
    }

    private void LoadGoto()
    {
        AddCommand("css_cs2m_goto", "CS2 Manager: put the admin on the lineup picked in the manager (server console only)", (p, _) => { if (p == null) ClaimGoto(null); });
        RegisterEventHandler<EventPlayerSpawn>((e, _) =>
        {
            if (e.Userid is { IsValid: true } p && GotoTarget(p)) AddTimer(0.5f, () => { if (p.IsValid) ClaimGoto(p); });
            return HookResult.Continue;
        });
        // Brought here by "Go to in CS2": no team to pick, T (the spawn then puts them on the lineup or jump).
        RegisterEventHandler<EventPlayerConnectFull>((e, _) =>
        {
            if (e.Userid is not { IsValid: true } p || !GotoTarget(p)) return HookResult.Continue;
            AddTimer(1.5f, () => Get("/api/server/goto", body =>
            {
                PendingGoto? g = null;
                try { if (body != null) g = JsonSerializer.Deserialize<PendingGoto>(body); } catch { /* nothing waiting */ }
                if (g == null || (g.Lineup == null && g.Jump == null) || g.Map != Server.MapName || !p.IsValid) return;
                JoinSide(p, CsTeam.Terrorist, _ => true);
            }));
            return HookResult.Continue;
        });
    }

    private bool GotoTarget(CCSPlayerController p) =>
        !p.IsBot && !p.IsHLTV && (_managedAdmins.Count == 0 || AdminManager.PlayerHasPermissions(p, LineupFlag) || AdminManager.PlayerHasPermissions(p, RootFlag));

    private static bool Alive(CCSPlayerController p) => p.PlayerPawn.Value is { IsValid: true } pawn && pawn.LifeState == (byte)LifeState_t.LIFE_ALIVE;

    /// <summary>Fetch the waiting lineup or jump and put <paramref name="who"/> (or every admin in the game) on it.</summary>
    private void ClaimGoto(CCSPlayerController? who)
    {
        Get("/api/server/goto", body =>
        {
            PendingGoto? g = null;
            try { if (body != null) g = JsonSerializer.Deserialize<PendingGoto>(body); } catch { /* nothing waiting */ }
            if (g == null || (g.Lineup == null && g.Jump == null) || g.Map != Server.MapName) return;
            var targets = who != null
                ? new List<CCSPlayerController> { who }
                : Utilities.GetPlayers().Where(x => x.IsValid && GotoTarget(x)).ToList();
            targets = targets.Where(x => x.IsValid && Alive(x)).ToList();
            if (targets.Count == 0) return;   // keep it waiting for the next spawn
            foreach (var t in targets)
            {
                if (g.Jump != null) GoToJump(t, g.Jump);
                else { GoTo(t, g.Lineup!, true); GotoBot(t, g.Lineup!); }
            }
            Delete("/api/server/goto");
        });
    }

    private void Delete(string path)
    {
        var url = Config.ManagerUrl.TrimEnd('/') + path;
        var token = Config.Token;
        _ = Task.Run(async () =>
        {
            try
            {
                using var req = new HttpRequestMessage(HttpMethod.Delete, url);
                if (!string.IsNullOrEmpty(token)) req.Headers.Authorization = new AuthenticationHeaderValue("Bearer", token);
                using var res = await Http.SendAsync(req);
            }
            catch (Exception e) { Console.WriteLine($"[CaptureThrows] could not reach {url}: {e.Message}"); }
        });
    }
}
