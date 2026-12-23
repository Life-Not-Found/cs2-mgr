using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Cvars;

namespace CaptureThrows;

/// <summary>
/// /bomb: CS2's own map_showbombradius (a cheat command): the bomb's blast radius from the centre of each bomb site and
/// from a planted bomb, so you can see where you are safe. It draws debug overlays, which a client only shows with its own
/// cl_debug_overlays_broadcast 1 (and r_showdebugoverlays 1, a cheat sv_cheats allows); CS2 refuses both from the server
/// ("[InputService] Cannot set convar ..., missing required FCVAR flag"), so the player types them.
/// The console prints "Bomb Damage is 600, Radius is 2100" (de_inferno). Switch: cs2m_cmd_rethrow, like /rethrow.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private void LoadBomb()
  {
    AddCommand("css_bomb", "Show the bomb's blast radius at each bomb site and a planted bomb (CS2's map_showbombradius; needs cheats)", (p, i) => Cmd(p, i, () => ShowBomb(p!)));
  }

  private void ShowBomb(CCSPlayerController p)
  {
    if (ConVar.Find("sv_cheats")?.GetPrimitiveValue<bool>() != true) { p.PrintToChat(Tag + "\u0004/bomb\u0001 needs cheats on (the Practice gamemode)."); return; }
    Server.ExecuteCommand("map_showbombradius");
    p.PrintToChat(Tag + "Bomb blast radius drawn at each bomb site (and a planted bomb): outside it you are safe. Nothing shows? In your console: \u0004cl_debug_overlays_broadcast 1; r_showdebugoverlays 1\u0001, then \u0004/bomb\u0001 again.");
  }
}
