using System.Globalization;
using System.Text.Json;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Admin;
using CounterStrikeSharp.API.Modules.Entities;

namespace CaptureThrows;

// Private server: only the SteamIDs the manager lists (its admins and the players the host let in) may stay; anyone
// else is kicked once Steam has checked who they are. The manager writes configs/plugins/CaptureThrows/access.json and
// it is read again on every connect, so changes need no reload; css_cs2m_access checks everyone already in.
public partial class CaptureThrowsPlugin
{
  private readonly List<Dictionary<string, object?>> _turnedAway = new();

  private string AccessPath => Path.GetFullPath(Path.Combine(ModuleDirectory, "..", "..", "configs", "plugins", "CaptureThrows", "access.json"));

  private void LoadAccess()
  {
    RegisterListener<Listeners.OnClientAuthorized>((slot, steamId) => Server.NextFrame(() => CheckAccess(Utilities.GetPlayerFromSlot(slot), steamId.SteamId64)));
    AddCommand("css_cs2m_access", "Checks everyone on the server against the manager's list (server console only)", (p, _) =>
    {
      if (p != null) return;
      foreach (var pl in Utilities.GetPlayers()) CheckAccess(pl, pl.AuthorizedSteamID?.SteamId64 ?? 0);
    });
  }

  // Off when the file is missing (the manager has not written it yet). A broken file keeps the server private.
  private (bool on, HashSet<ulong> ids) ReadAccess()
  {
    var ids = new HashSet<ulong>();
    try
    {
      using var doc = JsonDocument.Parse(File.ReadAllText(AccessPath));
      var r = doc.RootElement;
      if (r.TryGetProperty("allowed", out var a))
        foreach (var e in a.EnumerateArray())
          if (ulong.TryParse(e.GetString(), NumberStyles.None, CultureInfo.InvariantCulture, out var id)) ids.Add(id);
      return (r.TryGetProperty("private", out var p) && p.ValueKind == JsonValueKind.True, ids);
    }
    catch (FileNotFoundException) { return (false, ids); }
    catch (DirectoryNotFoundException) { return (false, ids); }
    catch (Exception e)
    {
      Console.WriteLine($"[CaptureThrows] access.json: {e.Message}; only admins may join");
      return (true, ids);
    }
  }

  private void CheckAccess(CCSPlayerController? p, ulong sid)
  {
    if (p == null || !p.IsValid || p.IsBot || p.IsHLTV || sid == 0) return;
    var (on, ids) = ReadAccess();
    if (!on || ids.Contains(sid) || AdminManager.PlayerHasPermissions(p, RootFlag) || AdminManager.PlayerHasPermissions(p, LineupFlag)) return;
    var name = p.PlayerName;
    Console.WriteLine($"[CaptureThrows] private server: turned away {name} ({sid})");
    Server.ExecuteCommand($"kickid {p.UserId} \"This server is private. Ask the host to let you in.\"");
    _turnedAway.RemoveAll(t => (string?)t["steamid"] == sid.ToString(CultureInfo.InvariantCulture));
    _turnedAway.Add(new() { ["steamid"] = sid.ToString(CultureInfo.InvariantCulture), ["name"] = name, ["at"] = DateTimeOffset.UtcNow.ToUnixTimeSeconds() });
    if (_turnedAway.Count > 20) _turnedAway.RemoveAt(0);
    AddTimer(1f, PostPlayers);
  }
}
