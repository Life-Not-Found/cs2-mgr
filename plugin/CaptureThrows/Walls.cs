using System.Drawing;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>
/// /walls: everyone else (players and bots) glows through walls, for whoever turned it on, and for a wallbang trainee on
/// easy or while adjusting (/adjust). Each body gets a copy of its model that follows it and glows (a relay prop that
/// follows the pawn, the glowing prop that follows the relay: the usual way, a glow straight on the pawn shows for
/// everyone); the copies are only sent to those who see through walls (CheckTransmit), never to the body's own player.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private sealed record WallGlow(CHandle<CBaseModelEntity> Relay, CHandle<CBaseModelEntity> Model, int RelayIndex, int ModelIndex, CsTeam Team);

  private readonly Dictionary<uint, WallGlow> _glows = new();   // pawn index -> its glowing copy

  private static readonly Color GlowT = Color.FromArgb(255, 255, 150, 40), GlowCT = Color.FromArgb(255, 90, 170, 255);

  private void LoadWalls()
  {
    AddCommand("css_walls", "See players and bots through walls (on/off)", (p, i) => Cmd(p, i, () =>
    {
      var s = State(p!);
      s.Walls = !s.Walls;
      p!.PrintToChat(Tag + (s.Walls ? "Walls on: players and bots glow through walls, for you only. \u0004/walls\u0001 again turns it off." : "Walls off."));
      WallsTick(true);
    }));
    RegisterListener<Listeners.OnMapStart>(_ => _glows.Clear());
    RegisterListener<Listeners.CheckTransmit>(infos =>
    {
      if (_glows.Count == 0) return;
      foreach (var (info, player) in infos)
      {
        var sees = player is { IsValid: true, IsBot: false } && SeesWalls(player);
        var own = player?.PlayerPawn.Value is { IsValid: true } pawn ? pawn.Index : uint.MaxValue;
        foreach (var (pawnIndex, g) in _glows)
          if (!sees || pawnIndex == own) { info.TransmitEntities.Remove(g.RelayIndex); info.TransmitEntities.Remove(g.ModelIndex); }
      }
    });
  }

  /// <summary>/walls, or training a wallbang on easy, or adjusting one.</summary>
  private bool SeesWalls(CCSPlayerController p) =>
    _players.TryGetValue(p.SteamID, out var s) && (s.Walls || (TrainingBang(p) != null && (s.Adjust != null || ModeFor(p) == "easy")));

  /// <summary>Every 8 ticks (or at once): a glow for each living body while anyone sees through walls, none otherwise.</summary>
  private void WallsTick(bool now = false)
  {
    if (!now && Server.TickCount % 8 != 0) return;
    var anyone = Utilities.GetPlayers().Any(p => p.IsValid && !p.IsBot && SeesWalls(p));
    var alive = new Dictionary<uint, (CCSPlayerPawn Pawn, CsTeam Team)>();
    if (anyone)
      foreach (var p in Utilities.GetPlayers())
        if (p.IsValid && p.Team is CsTeam.Terrorist or CsTeam.CounterTerrorist && AlivePawn(p) is { } pawn) alive[pawn.Index] = (pawn, p.Team);
    foreach (var (index, g) in _glows.ToList())
    {
      if (alive.TryGetValue(index, out var a) && a.Team == g.Team && g.Relay.Value is { IsValid: true } && g.Model.Value is { IsValid: true }) continue;
      if (g.Model.Value is { IsValid: true } m) m.Remove();
      if (g.Relay.Value is { IsValid: true } r) r.Remove();
      _glows.Remove(index);
    }
    foreach (var (index, (pawn, team)) in alive)
      if (!_glows.ContainsKey(index) && MakeGlow(pawn, team) is { } g) _glows[index] = g;
  }

  private static WallGlow? MakeGlow(CCSPlayerPawn pawn, CsTeam team)
  {
    var model = pawn.CBodyComponent?.SceneNode?.GetSkeletonInstance().ModelState.ModelName;
    if (string.IsNullOrEmpty(model)) return null;
    var relay = Utilities.CreateEntityByName<CBaseModelEntity>("prop_dynamic");
    var glow = Utilities.CreateEntityByName<CBaseModelEntity>("prop_dynamic");
    if (relay is not { IsValid: true } || glow is not { IsValid: true }) { relay?.Remove(); glow?.Remove(); return null; }
    relay.SetModel(model);
    relay.Spawnflags = 256u;   // no collision
    relay.RenderMode = RenderMode_t.kRenderNone;
    relay.DispatchSpawn();
    glow.SetModel(model);
    glow.Spawnflags = 256u;
    glow.DispatchSpawn();
    glow.Glow.GlowColorOverride = team == CsTeam.CounterTerrorist ? GlowCT : GlowT;
    glow.Glow.GlowRange = 5000;
    glow.Glow.GlowTeam = -1;
    glow.Glow.GlowType = 3;
    glow.Glow.GlowRangeMin = 0;
    relay.AcceptInput("FollowEntity", pawn, relay, "!activator");
    glow.AcceptInput("FollowEntity", relay, glow, "!activator");
    return new WallGlow(new CHandle<CBaseModelEntity>(relay.EntityHandle.Raw), new CHandle<CBaseModelEntity>(glow.EntityHandle.Raw), (int)relay.Index, (int)glow.Index, team);
  }
}
