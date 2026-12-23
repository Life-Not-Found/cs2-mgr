using CounterStrikeSharp.API.Core;

namespace CaptureThrows;

/// <summary>
/// /shots: CS2's bullet impact boxes (sv_showimpacts: red where your client saw the hit, blue where the server did) and the
/// extra penetration lines (sv_showimpacts_penetration), for the player who asks only: the values are sent to their
/// client alone (ReplicateConVar), the server's stay as the gamemode set them. Sent again on every spawn, since a map
/// change or the gamemode setting them sends everyone the server's values.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private void LoadShots()
  {
    AddCommand("css_shots", "Show where your bullets hit (on/off)", (p, i) => Cmd(p, i, () =>
    {
      var s = State(p!);
      s.Shots = !s.Shots;
      SendShots(p!, s.Shots);
      p!.PrintToChat(Tag + (s.Shots ? "Bullet impacts on: a box where each bullet hits. \u0004/shots\u0001 again turns them off." : "Bullet impacts off."));
    }));
    RegisterEventHandler<EventPlayerSpawn>((e, _) =>
    {
      if (e.Userid is { IsValid: true, IsBot: false } p && _players.TryGetValue(p.SteamID, out var s) && s.Shots)
        AddTimer(0.2f, () => { if (p.IsValid) SendShots(p, true); });
      return HookResult.Continue;
    });
  }

  private static void SendShots(CCSPlayerController p, bool on)
  {
    p.ReplicateConVar("sv_showimpacts", on ? "1" : ConVarText("sv_showimpacts", "0"));
    p.ReplicateConVar("sv_showimpacts_penetration", on ? "1" : ConVarText("sv_showimpacts_penetration", "0"));
  }

  /// <summary>The server's own value of a cvar, as text.</summary>
  private static string ConVarText(string name, string fallback)
  {
    var c = CounterStrikeSharp.API.Modules.Cvars.ConVar.Find(name);
    if (c == null) return fallback;
    try { return c.GetPrimitiveValue<int>().ToString(System.Globalization.CultureInfo.InvariantCulture); } catch { return fallback; }
  }
}
