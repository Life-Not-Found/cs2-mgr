using System.Globalization;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Cvars;
using CounterStrikeSharp.API.Modules.Memory;
using CounterStrikeSharp.API.Modules.Memory.DynamicFunctions;
using CounterStrikeSharp.API.Modules.Timers;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>
/// Prophunt (Angel's cs_script Workshop maps). The game is the map's script; its settings can only be changed from
/// the server console with "say !config name value" and go back to its defaults on every map load. CS2 Manager's
/// Prophunt rules set the cs2m_ph_* cvars; this sends the ones that differ from the script's defaults a few seconds
/// after each map start, and any change at once. Round time and radar are cvars the map's cfg sets at load, so they
/// are sent after it. The script hands the seekers a knife with their M4A1-S when it releases them; without the knife
/// setting nobody can get one (it is refused, not taken away: that broke players' games).
/// </summary>
public partial class CaptureThrowsPlugin
{
  public FakeConVar<string> PhCvar = new("cs2m_ph", "1 = apply the Prophunt settings below to a Prophunt map", "0");
  public FakeConVar<string> PhTaGrenade = new("cs2m_ph_tagrenade", "Prophunt: seekers get wallhack grenades (1/0)", "1");
  public FakeConVar<string> PhRandomSeekers = new("cs2m_ph_randomseekers", "Prophunt: pick seekers at random every round (1/0)", "1");
  public FakeConVar<string> PhForceReroll = new("cs2m_ph_forcereroll", "Prophunt: every prop is rerolled mid-round (1/0)", "1");
  public FakeConVar<string> PhForceTaunt = new("cs2m_ph_forcetaunt", "Prophunt: props must taunt every minute (1/0)", "1");
  public FakeConVar<string> PhMissDamage = new("cs2m_ph_missdamage", "Prophunt: health a seeker loses per miss (0-25)", "2");
  public FakeConVar<string> PhHideTime = new("cs2m_ph_hidetime", "Prophunt: seconds props get to hide (5-120)", "60");
  public FakeConVar<string> PhRerolls = new("cs2m_ph_rerolls", "Prophunt: prop rerolls per life (0-10)", "3");
  public FakeConVar<string> PhClones = new("cs2m_ph_clones", "Prophunt: decoy clones per prop (0-10)", "4");
  public FakeConVar<string> PhKnife = new("cs2m_ph_knife", "Prophunt: seekers get a knife (1/0)", "1");
  public FakeConVar<string> PhRoundTime = new("cs2m_ph_roundtime", "Prophunt: round length in minutes (1-60)", "6");
  public FakeConVar<string> PhRadar = new("cs2m_ph_radar", "Prophunt: show the radar (1/0)", "0");

  // What the map's script and cfg start with on every map load (scripts/prophunt/prophunt.vjs and maps/prophunt.cfg,
  // Prophunt 2.0): only values that differ are sent, so a default gamemode adds nothing to the chat.
  private static readonly Dictionary<string, string> PhDefaults = new()
  {
    ["tagrenade"] = "true", ["randomseekers"] = "true", ["forcereroll"] = "true", ["forcetaunt"] = "true",
    ["missdamage"] = "2", ["seekerrespawntime"] = "60", ["propmaxrerolls"] = "3", ["propmaxclones"] = "4",
    ["mp_roundtime"] = "6", ["sv_disable_radar"] = "1",
  };
  private readonly Dictionary<string, string> _phSent = new(PhDefaults);
  private DateTime _phMapAt = DateTime.UtcNow;

  private void LoadProphunt()
  {
    RegisterListener<Listeners.OnMapStart>(_ =>
    {
      _phSent.Clear();
      foreach (var (k, v) in PhDefaults) _phSent[k] = v;
      _phMapAt = DateTime.UtcNow;
    });
    AddTimer(1f, PhSync, TimerFlags.REPEAT);
  }

  // cs2m_ph is only on in the Prophunt rules (a gamemode switch puts it back to 0).
  private bool PhOn => CvarInt(PhCvar, 0) != 0 && _entitiesReady;

  private static string PhBool(FakeConVar<string> c) => CvarInt(c, 1) != 0 ? "true" : "false";
  private static string PhNum(FakeConVar<string> c, int fallback, int lo, int hi) => Math.Clamp(CvarInt(c, fallback), lo, hi).ToString(CultureInfo.InvariantCulture);

  private void PhSync()
  {
    if (PhOn) PhKnifeHook();
    // The script is ready a moment after the map loads; the map's cfg has run by then too.
    if ((DateTime.UtcNow - _phMapAt).TotalSeconds < 5 || !PhOn) return;
    var want = new Dictionary<string, string>
    {
      ["tagrenade"] = PhBool(PhTaGrenade), ["randomseekers"] = PhBool(PhRandomSeekers), ["forcereroll"] = PhBool(PhForceReroll),
      ["forcetaunt"] = PhBool(PhForceTaunt), ["missdamage"] = PhNum(PhMissDamage, 2, 0, 25), ["seekerrespawntime"] = PhNum(PhHideTime, 60, 5, 120),
      ["propmaxrerolls"] = PhNum(PhRerolls, 3, 0, 10), ["propmaxclones"] = PhNum(PhClones, 4, 0, 10),
      ["mp_roundtime"] = PhNum(PhRoundTime, 6, 1, 60), ["sv_disable_radar"] = CvarInt(PhRadar, 0) != 0 ? "0" : "1",
    };
    foreach (var (k, v) in want)
    {
      if (_phSent.TryGetValue(k, out var sent) && sent == v) continue;
      _phSent[k] = v;
      if (k == "mp_roundtime") foreach (var c in new[] { "mp_roundtime", "mp_roundtime_defuse", "mp_roundtime_hostage" }) Server.ExecuteCommand($"{c} {v}");
      else if (k.StartsWith("sv_", StringComparison.Ordinal)) Server.ExecuteCommand($"{k} {v}");
      else Server.ExecuteCommand($"say !config {k} {v}");
      Console.WriteLine($"[CaptureThrows] Prophunt: {k} = {v}");
    }
  }

  private bool _knifeHook;

  /// <summary>Only hooked once a gamemode wants no knives: it runs for every item anyone gets.</summary>
  private void PhKnifeHook()
  {
    if (_knifeHook || CvarInt(PhKnife, 1) != 0) return;
    _knifeHook = true;
    VirtualFunctions.CCSPlayer_ItemServices_CanAcquireFunc.Hook(PhNoKnife, HookMode.Pre);
  }

  private HookResult PhNoKnife(DynamicHook h)
  {
    if (!PhOn || CvarInt(PhKnife, 1) != 0) return HookResult.Continue;
    // 42, 59: the default knives; 500 and up: the ones from the inventory.
    if (h.GetParam<CEconItemView>(1).ItemDefinitionIndex is not (42 or 59 or (>= 500 and < 600))) return HookResult.Continue;
    h.SetReturn(AcquireResult.NotAllowedByProhibition);
    return HookResult.Handled;
  }
}
