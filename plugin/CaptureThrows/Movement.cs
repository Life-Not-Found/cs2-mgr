using System.Globalization;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Cvars;

namespace CaptureThrows;

/// <summary>
/// CS2's own movement and grenades while anyone records (/rec) or trains (/train): a jump learned with auto bunny hop, or
/// a molotov that burns wider, is worth nothing in a match. The gamemode's own values come back when the last one is done. The server
/// has one set of these for everyone, so it counts for all players on it.
/// </summary>
public partial class CaptureThrowsPlugin
{
  public FakeConVar<string> NormalMovementCvar = new("cs2m_normal_movement", "Normal CS2 movement and grenades while anyone records or trains (1/0)", "0");

  // CS2's defaults, read from a real server (1.42.0.2); Competitive changes none of them.
  private static readonly (string Name, float Value)[] NormalMovement =
  {
    ("sv_autobunnyhopping", 0), ("sv_enablebunnyhopping", 0), ("sv_airaccelerate", 12), ("sv_air_max_wishspeed", 30),
    ("sv_accelerate", 5.5f), ("sv_accelerate_use_weapon_speed", 1), ("sv_friction", 5.2f), ("sv_stopspeed", 80),
    ("sv_gravity", 800), ("sv_maxspeed", 320), ("sv_maxvelocity", 3500), ("sv_jump_impulse", 301.99338f),
    ("sv_jump_spam_penalty_time", 0.015625f), ("sv_staminamax", 80), ("sv_staminajumpcost", 0.08f),
    ("sv_staminalandcost", 0.05f), ("sv_staminarecoveryrate", 60), ("sv_ladder_scale_speed", 0.78f),
    ("sv_wateraccelerate", 10), ("sv_waterfriction", 1), ("mp_solid_teammates", 1),
    ("sv_legacy_jump", 0), ("sv_jump_precision_enable", 1), ("sv_bhop_time_window", 0.0078125f), ("sv_timebetweenducks", 0.4f),
    ("sv_stepsize", 18), ("sv_walkable_normal", 0.7f), ("sv_standable_normal", 0.7f), ("sv_backspeed", 0.6f),
    // How a grenade flies and where it goes off (gravity is above).
    ("molotov_throw_detonate_time", 2), ("molotov_usethrow_direction", 0), ("weapon_molotov_maxdetonateslope", 30),
    ("sv_grenade_collision_sphere", 0), ("sv_grenade_collision_sphere_radius", 2), ("sv_bounce", 0),
    // What it covers.
    ("inferno_max_range", 150), ("inferno_max_range_ct", 110), ("inferno_max_flames", 16), ("inferno_flame_lifetime", 7),
    ("inferno_flame_lifetime_incendiary", 5.5f), ("sv_hegrenade_radius_multiplier", 1),
  };

  private readonly Dictionary<string, float> _gamemodeMovement = new();   // what to put back
  private bool _movementSaid, _movementTest;
  private int _movementTicks;

  private void LoadMovement()
  {
    // Server console only, for testing: 1 = as if someone records and trains, 0 = no longer.
    AddCommand("css_cs2m_movement", "", (p, i) => { if (p == null) _movementTest = i.GetArg(1) == "1"; });
    // The map load ran the gamemode's cfg, so its values are in place again (and may be another gamemode's now).
    RegisterListener<Listeners.OnMapStart>(_ => { _gamemodeMovement.Clear(); _gamemodeTrail = null; _movementSaid = false; });
  }

  // The flight path of the last throw is in the way of lining up the next one: shorter while anyone trains lineups.
  private const string TrailCvar = "sv_grenade_trajectory_prac_trailtime";
  public FakeConVar<string> TrainTrailCvar = new("cs2m_train_trail", "Lineup trainer: seconds a grenade's flight path stays while anyone trains (never longer than the gamemode's)", "1");
  private float? _gamemodeTrail;   // what to put back

  private void TrainTrailTick()
  {
    var training = _movementTest || _players.Any(x => x.Value.Train != null && Utilities.GetPlayerFromSteamId(x.Key) is { IsValid: true });
    if (training && float.TryParse(TrainTrailCvar.Value.Trim().Trim('"'), NumberStyles.Float, CultureInfo.InvariantCulture, out var want) && CvarNumber(TrailCvar) is { } now)
    {
      // Another value than ours: the gamemode's own, at the start or changed meanwhile.
      if (_gamemodeTrail == null || MathF.Abs(now - _trailSet) > 0.0005f) _gamemodeTrail = now;
      _trailSet = Math.Clamp(want, 0, _gamemodeTrail.Value);
      if (MathF.Abs(now - _trailSet) > 0.0005f) SetNumber(TrailCvar, _trailSet);
    }
    else if (_gamemodeTrail is { } own)
    {
      SetNumber(TrailCvar, own);
      _gamemodeTrail = null;
    }
  }
  private float _trailSet;

  /// <summary>Every tick.</summary>
  private void MovementTick()
  {
    if (++_movementTicks % 8 != 0) return;
    TrainTrailTick();
    if (WantNormal && (_movementTest || SomeoneRecordsOrTrains()))
    {
      var changed = new List<string>();
      foreach (var (name, normal) in NormalMovement)
      {
        // Also catches a value the manager sends meanwhile: that is then the one to put back.
        if (Changed(name, normal) is not { } now) continue;
        _gamemodeMovement[name] = now;
        SetNumber(name, normal);
        changed.Add(name == "sv_autobunnyhopping" ? "no auto bunny hop" : $"{name} {Num(normal)}");
      }
      if (changed.Count == 0 || _movementSaid) return;
      _movementSaid = true;
      Server.PrintToChatAll(Tag + $"Normal CS2 movement and grenades while someone records or trains: {string.Join(", ", changed)}.");
    }
    else if (_gamemodeMovement.Count > 0)
    {
      foreach (var (name, value) in _gamemodeMovement) SetNumber(name, value);
      _gamemodeMovement.Clear();
    }
  }

  private bool SomeoneRecordsOrTrains() => _players.Any(x =>
    (x.Value.Route != null || x.Value.Arm != Arm.Off || x.Value.Train != null || x.Value.Jump != null)
    && Utilities.GetPlayerFromSteamId(x.Key) is { IsValid: true });   // a trainee who left keeps their progress

  /// <summary>
  /// A throw kept with /s alone was not made with CS2's own values: the ones that were different, "" for none. Bunny
  /// hopping does not change a single jump throw.
  /// </summary>
  private string ChangedForThrows() => !WantNormal ? "" : string.Join(", ", NormalMovement
    .Where(x => !x.Name.EndsWith("bunnyhopping") && Changed(x.Name, x.Value) != null).Select(x => $"{x.Name} {Num(CvarNumber(x.Name)!.Value)}"));

  private bool WantNormal => NormalMovementCvar.Value.Trim().Trim('"') == "1";

  /// <summary>The value now when it is not the normal one, else null.</summary>
  private static float? Changed(string name, float normal) => CvarNumber(name) is { } now && MathF.Abs(now - normal) >= 0.0005f ? now : null;

  private static float? CvarNumber(string name) => ConVar.Find(name) is not { } c ? null : c.Type switch
  {
    ConVarType.Bool => c.GetPrimitiveValue<bool>() ? 1 : 0,
    ConVarType.Int32 => c.GetPrimitiveValue<int>(),
    ConVarType.Float32 => c.GetPrimitiveValue<float>(),
    _ => null,
  };

  private static string Num(float v) => v.ToString(CultureInfo.InvariantCulture);
  private static void SetNumber(string name, float v) => Server.ExecuteCommand($"{name} {Num(v)}");
}
