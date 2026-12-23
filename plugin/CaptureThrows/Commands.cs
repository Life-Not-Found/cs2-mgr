using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Admin;
using CounterStrikeSharp.API.Modules.Cvars;

namespace CaptureThrows;

/// <summary>
/// Who may use each group of player commands, per gamemode (catalog.toml "Player commands"):
/// cs2m_cmd_&lt;group&gt; 0 = nobody (admins too), 1 = everyone on the server, 2 = admins only (anyone on CS2 Manager's
/// admin list with lineups or full rights). /menu lists only what the player may use. /menu, /s and /c have no switch.
/// Recording also follows the manager's "only admins record" setting (Config.RequireAdmin).
/// </summary>
public partial class CaptureThrowsPlugin
{
  public FakeConVar<string> CmdNoclip = new("cs2m_cmd_noclip", "/noclip, /waypoint, /w, /spawns, /walls: 0 nobody, 1 everyone, 2 admins", "1");
  public FakeConVar<string> CmdClear = new("cs2m_cmd_clear", "/clear: 0 nobody, 1 everyone, 2 admins", "1");
  public FakeConVar<string> CmdRethrow = new("cs2m_cmd_rethrow", "/rethrow, /last, /shots, /bomb: 0 nobody, 1 everyone, 2 admins", "1");
  public FakeConVar<string> CmdBots = new("cs2m_cmd_bots", "/bot, /crouch, /boost, /kickbot, /k, /flashbot: 0 nobody, 1 everyone, 2 admins", "1");
  public FakeConVar<string> CmdGod = new("cs2m_cmd_god", "/god: 0 nobody, 1 everyone, 2 admins", "1");
  public FakeConVar<string> CmdLineups = new("cs2m_cmd_lineups", "/lineups, /l: 0 nobody, 1 everyone, 2 admins", "1");
  public FakeConVar<string> CmdTrainer = new("cs2m_cmd_trainer", "/train (lineups, jumps, boosts): 0 nobody, 1 everyone, 2 admins", "1");
  public FakeConVar<string> CmdRecord = new("cs2m_cmd_record", "/rec, /save, /name, /undo, /adjust: 0 nobody, 1 everyone, 2 admins", "1");
  public FakeConVar<string> CmdMaps = new("cs2m_cmd_maps", "/map, /round: 0 nobody, 1 everyone (a vote; /round a countdown), 2 admins", "1");

  /// <summary>The switch for a command (without css_ or /), or null when it has none.</summary>
  private FakeConVar<string>? CmdSwitch(string cmd) => cmd switch
  {
    "noclip" or "nc" or "waypoint" or "w" or "spawns" or "walls" => CmdNoclip,
    "clear" => CmdClear,
    "rethrow" or "last" or "shots" or "bomb" or "explode" => CmdRethrow,
    "bot" or "crouch" or "boost" or "kickbot" or "k" or "flashbot" => CmdBots,
    "god" => CmdGod,
    "lineups" or "l" => CmdLineups,
    _ when cmd.Length > 1 && cmd[0] == 'l' && cmd[1..].All(char.IsAsciiDigit) => CmdLineups,   // /l3
    "train" or "next" or "n" or "hint" or "jumps" or "boosts" => CmdTrainer,
    "save" or "rec" or "name" or "undo" or "adjust" => CmdRecord,
    "map" or "round" => CmdMaps,
    _ => null,
  };

  private static string CmdName(string cmd)
  {
    var c = cmd.Trim().TrimStart('/').ToLowerInvariant();
    c = c.Split(' ', 2)[0];   // "train smokes": the switch of /train
    return c.StartsWith("css_") ? c[4..] : c;
  }

  /// <summary>0 nobody, 1 everyone, 2 admins only.</summary>
  private int CmdLevel(string cmd)
  {
    var c = CmdName(cmd);
    var level = CmdSwitch(c) is { } sw ? Math.Clamp(CvarInt(sw, 1), 0, 2) : 1;
    if (level == 1 && Config.RequireAdmin && CmdSwitch(c) == CmdRecord) level = 2;
    return level;
  }

  private bool IsAdmin(CCSPlayerController p) =>
    AdminManager.PlayerHasPermissions(p, LineupFlag) || AdminManager.PlayerHasPermissions(p, RootFlag);

  private bool IsRoot(CCSPlayerController p) => AdminManager.PlayerHasPermissions(p, RootFlag);

  /// <summary>May this player use the command here?</summary>
  private bool CanUse(CCSPlayerController p, string cmd) => CmdLevel(cmd) switch
  {
    0 => false,
    2 => IsAdmin(p),
    _ => true,
  };
}
