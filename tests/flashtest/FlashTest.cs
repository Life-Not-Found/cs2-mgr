using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Commands;
using CounterStrikeSharp.API.Modules.Utils;
using CounterStrikeSharp.API.Modules.Memory;

namespace FlashTest;

// Throwaway measurement: bots in a line at set distances from a point, facing it (or not), then a flash there.
// Logs every flashbang_detonate and player_blind (blind duration per bot) to the server console.
public class FlashTest : BasePlugin
{
  public override string ModuleName => "FlashTest";
  public override string ModuleVersion => "0.1.0";
  private Vector _o = new(0, 0, 0);
  private readonly List<(CCSPlayerPawn Pawn, Vector Pos, QAngle Ang)> _hold = new();

  public override void Load(bool hot)
  {
    RegisterListener<Listeners.OnTick>(() =>
    {
      foreach (var (pawn, pos, ang) in _hold)
      {
        if (!pawn.IsValid) continue;
        pawn.Teleport(pos, ang, new Vector(0, 0, 0));
        pawn.EyeAngles.X = ang.X; pawn.EyeAngles.Y = ang.Y;
      }
    });
    RegisterEventHandler<EventFlashbangDetonate>((e, _) => { Console.WriteLine($"[FT] detonate {e.X:0} {e.Y:0} {e.Z:0}"); _o = new Vector(e.X, e.Y, e.Z); return HookResult.Continue; });
    RegisterEventHandler<EventPlayerBlind>((e, _) =>
    {
      var p = e.Userid; var pawn = p?.PlayerPawn.Value;
      var ab = pawn?.AbsOrigin;
      var o = ab; var d = o == null ? -1 : MathF.Sqrt(Sq(o.X - _o.X) + Sq(o.Y - _o.Y) + Sq(o.Z + 64 - _o.Z));
      Console.WriteLine($"[FT] blind {p?.PlayerName} dist={d:0} dur={e.BlindDuration:0.00} maxalpha={pawn?.FlashMaxAlpha:0} flashdur={pawn?.FlashDuration:0.00} eye={pawn?.EyeAngles.X:0},{pawn?.EyeAngles.Y:0}");
      return HookResult.Continue;
    });
    // css_ft x y z  dirYaw  face(0=toward the point, 180=away, 90=side)  d1 d2 ...
    AddCommand("css_ft", "flash test", (c, info) =>
    {
      float A(int i) => float.Parse(info.GetArg(i), System.Globalization.CultureInfo.InvariantCulture);
      var o = new Vector(A(1), A(2), A(3)); var dir = A(4) * MathF.PI / 180; var face = A(5);
      _hold.Clear();
    var dists = Enumerable.Range(6, info.ArgCount - 6).Select(A).ToList();
      var bots = Utilities.GetPlayers().Where(p => p.IsBot && p.PawnIsAlive).ToList();
      for (var i = 0; i < bots.Count && i < dists.Count; i++)
      {
        var pawn = bots[i].PlayerPawn.Value!; var d = dists[i];
        var pos = new Vector(o.X + MathF.Cos(dir) * d, o.Y + MathF.Sin(dir) * d, o.Z - 64);   // eyes at the point's height
        var yaw = A(4) + 180 + face;   // toward the point, plus the offset
        pawn.MoveType = MoveType_t.MOVETYPE_NOCLIP;
        Schema.SetSchemaValue(pawn.Handle, "CBaseEntity", "m_nActualMoveType", (int)MoveType_t.MOVETYPE_NOCLIP);
        pawn.Teleport(pos, new QAngle(0, yaw, 0), new Vector(0, 0, 0));
        pawn.EyeAngles.X = 0; pawn.EyeAngles.Y = yaw; _hold.Add((pawn, pos, new QAngle(0, yaw, 0)));
        Console.WriteLine($"[FT] {bots[i].PlayerName} at {d} yaw {yaw}");
      }
    });
  }
  // css_ftas <bot name> <command...>: runs a command as that bot (sv_throw_* need a player)
  [CounterStrikeSharp.API.Core.Attributes.Registration.ConsoleCommand("css_ftas")]
  public void As(CCSPlayerController? c, CommandInfo info)
  {
    var b = Utilities.GetPlayers().FirstOrDefault(p => p.PlayerName == info.GetArg(1));
    var cmd = string.Join(" ", Enumerable.Range(2, info.ArgCount - 2).Select(info.GetArg));
    Console.WriteLine($"[FT] as {b?.PlayerName}: {cmd}"); b?.ExecuteClientCommandFromServer(cmd);
  }
  // css_ftent x y z: a flashbang_projectile made directly
  [CounterStrikeSharp.API.Core.Attributes.Registration.ConsoleCommand("css_ftent")]
  public void Ent(CCSPlayerController? c, CommandInfo info)
  {
    float A(int i) => float.Parse(info.GetArg(i), System.Globalization.CultureInfo.InvariantCulture);
    var e = Utilities.CreateEntityByName<CFlashbangProjectile>("flashbang_projectile");
    if (e == null) { Console.WriteLine("[FT] no entity"); return; }
    e.Teleport(new Vector(A(1), A(2), A(3)), new QAngle(0, 0, 0), new Vector(0, 0, 0));
    e.DispatchSpawn();
    e.MoveType = MoveType_t.MOVETYPE_NONE;
    Schema.SetSchemaValue(e.Handle, "CBaseEntity", "m_nActualMoveType", (int)MoveType_t.MOVETYPE_NONE);
    _o = new Vector(A(1), A(2), A(3));
    e.DetonateTime = Server.CurrentTime + 1;
    Console.WriteLine($"[FT] made flash {e.Index}, detonate at {e.DetonateTime}");
  }
  private static float Sq(float v) => v * v;
}
