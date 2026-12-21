using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Cvars;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>
/// The lineup trainer leaves only the grenade of the current lineup on the player: after a throw CS2 goes back to the
/// gun, and pressing the grenade key again too fast would go on to another grenade.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private static readonly string[] Grenades = { "weapon_smokegrenade", "weapon_flashbang", "weapon_hegrenade", "weapon_molotov", "weapon_incgrenade", "weapon_decoy" };

  private void LoadOneGrenade()
  {
    // Server console only: what the server thinks of every player, for when one is stuck.
    AddCommand("css_cs2m_state", "", (p, _) =>
    {
      if (p != null) return;
      foreach (var x in Utilities.GetPlayers().Where(x => x.IsValid)) Console.WriteLine($"[CaptureThrows] state {x.PlayerName}: {StateOf(x)}");
      if (Rules()) Console.WriteLine($"[CaptureThrows] state round: warmup={_rules!.WarmupPeriod} freeze={_rules.FreezePeriod} restart={_rules.GameRestart} restartAt={_rules.RestartRoundTime} now={Server.CurrentTime} changing={_changingMap}");
    });
    // Server console only, for testing with a bot: clears its other grenades like the trainer does. css_cs2m_clear <slot> <type>
    AddCommand("css_cs2m_clear", "", (p, i) =>
    {
      if (p != null || !int.TryParse(i.GetArg(1), out var slot) || Utilities.GetPlayerFromSlot(slot) is not { IsValid: true, IsBot: true } b) return;
      var type = i.GetArg(2);
      void Say(string when) => Console.WriteLine($"[CaptureThrows] {when}: loose=[{LooseGrenades()}] {StateOf(b)}");
      // "held": a smoke in its hand, else a gun.
      if (i.GetArg(3) == "held") b.RemoveWeapons(); else b.GiveNamedItem("weapon_ak47");
      foreach (var g in new[] { "weapon_smokegrenade", "weapon_flashbang", "weapon_hegrenade", "weapon_molotov" }) b.GiveNamedItem(g);
      AddTimer(0.6f, () =>
      {
        Say("before");
        if (AlivePawn(b) is { } pawn) ClearOthers(b, pawn, type);
        Say("same tick");
        foreach (var t in new[] { 0.1f, 0.6f }) AddTimer(t, () => { if (b.IsValid) Say($"{t} s"); });
      });
    });
  }

  /// <summary>
  /// CS2's own command (needs sv_cheats, as Practice has) drops them at the player's feet; from there they are deleted.
  /// Deleting one that is still the player's (RemovePlayerItem + Remove) got it out of step with the client: stuck in
  /// place, then a crash.
  /// </summary>
  private void ClearOthers(CCSPlayerController p, CCSPlayerPawn pawn, string type)
  {
    var others = pawn.WeaponServices!.MyWeapons.Select(h => h.Value).OfType<CBasePlayerWeapon>()
      .Where(w => w.IsValid && Grenades.Contains(w.DesignerName) && !IsType(w.DesignerName, type)).Select(w => (w.DesignerName, w.EntityHandle.Raw)).ToList();
    if (others.Count == 0) return;
    // Not in the middle of a throw.
    var held = HeldGrenade(pawn);
    if (held != null && (held.PinPulled || held.ThrowTime > Server.CurrentTime - 0.5f)) return;
    foreach (var (name, _) in others) p.ExecuteClientCommandFromServer("remove_weapon " + name);
    if (held != null && !IsType(held.DesignerName, type)
        && pawn.WeaponServices.MyWeapons.Select(h => h.Value).FirstOrDefault(w => w is { IsValid: true } && IsType(w.DesignerName, type) && Grenades.Contains(w.DesignerName)) is { } keep)
      p.ExecuteClientCommandFromServer("use " + keep.DesignerName);
    AddTimer(0.1f, () =>
    {
      foreach (var (_, raw) in others)
        if (new CHandle<CBasePlayerWeapon>(raw).Value is { IsValid: true } w && !w.OwnerEntity.IsValid) w.Remove();
    }, CounterStrikeSharp.API.Modules.Timers.TimerFlags.STOP_ON_MAPCHANGE);
  }

  /// <summary>Grenades on the server that are in nobody's inventory (a dropped one, or one that was not taken cleanly).</summary>
  private static string LooseGrenades()
  {
    var owned = Utilities.GetPlayers().Where(p => p.IsValid && p.PlayerPawn.Value is { IsValid: true, WeaponServices: not null }).SelectMany(p => p.PlayerPawn.Value!.WeaponServices!.MyWeapons.Select(h => h.Raw)).ToHashSet();
    return string.Join(", ", Grenades.SelectMany(n => Utilities.FindAllEntitiesByDesignerName<CBasePlayerWeapon>(n)).Where(w => w.IsValid && !owned.Contains(w.EntityHandle.Raw)).Select(w => $"{w.DesignerName}#{w.Index}"));
  }

  private string StateOf(CCSPlayerController p)
  {
    if (p.PlayerPawn.Value is not { IsValid: true, WeaponServices: { } ws } pawn) return "no pawn";
    var train = _players.TryGetValue(p.SteamID, out var s) && s.Train is { } t ? $"{t.Index + 1} done={t.MapDone} back={s.Back != null}" : "off";
    return $"slot={p.Slot} alive={AlivePawn(p) != null} pos={pawn.AbsOrigin} vel={pawn.AbsVelocity} move={pawn.MoveType}/{pawn.ActualMoveType} flags={pawn.Flags} buttons={p.Buttons}"
      + $" holds={Weapon(ws.ActiveWeapon.Raw, ws.ActiveWeapon.Value)} last={Weapon(ws.LastWeapon.Raw, ws.LastWeapon.Value)} has=[{string.Join(", ", ws.MyWeapons.Select(h => Weapon(h.Raw, h.Value)))}] train={train}";
  }

  private static string Weapon(uint raw, CBasePlayerWeapon? w)
  {
    if (w is not { IsValid: true }) return $"nothing({raw:x})";
    var pin = Grenades.Contains(w.DesignerName) && new CBaseCSGrenade(w.Handle) is var g ? $" pin={g.PinPulled} thrown={g.ThrowTime}" : "";
    return $"{w.DesignerName}#{w.Index} clip={w.Clip1} next={w.NextPrimaryAttackTick}{pin}";
  }

  /// <summary>Four times a second (TrainerHud), so it also catches ones that are bought or come with a spawn.</summary>
  private void OneGrenadeTick()
  {
    if (ConVar.Find("sv_cheats")?.GetPrimitiveValue<bool>() != true) return;
    foreach (var (id, s) in _players)
    {
      if (s.Train is not { MapDone: false } t || t.Map != Server.MapName) continue;
      if (Utilities.GetPlayerFromSteamId(id) is not { IsValid: true } p || AlivePawn(p) is not { WeaponServices: not null } pawn) continue;
      var here = LineupsHere();
      if (t.Index < here.Count) ClearOthers(p, pawn, here[t.Index].Type);
    }
  }

  private static bool IsType(string weapon, string type) => type switch
  {
    "smoke" => weapon == "weapon_smokegrenade",
    "flash" => weapon == "weapon_flashbang",
    "he" => weapon == "weapon_hegrenade",
    "molly" => weapon is "weapon_molotov" or "weapon_incgrenade",
    _ => true,
  };
}
