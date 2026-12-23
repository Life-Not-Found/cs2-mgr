using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Cvars;

namespace CaptureThrows;

/// <summary>
/// Gamemode settings CS2 has no cvar for, set by CS2 Manager's gamemode maker (catalog ids cs2m_*): god mode for
/// everyone and health at spawn. /god turns god mode on for one player. String cvars like the trainer's (an int FakeConVar refused the cfg's quoted "1").
/// </summary>
public partial class CaptureThrowsPlugin
{
    public FakeConVar<string> GodModeCvar = new("cs2m_godmode", "1 = no player takes damage", "0");
    public FakeConVar<string> SpawnHealthCvar = new("cs2m_spawn_health", "Health at spawn (100 = CS2's own)", "100");
    private bool _godOn;
    private int _rulesTicks;

    private bool GodMode => CvarInt(GodModeCvar, 0) != 0;
    private int SpawnHealth => Math.Clamp(CvarInt(SpawnHealthCvar, 100), 1, 10000);

    private void LoadRules()
    {
        AddCommand("css_god", "God mode for you (toggle)", (p, i) => Cmd(p, i, () =>
        {
            // Flips what this player has now, whatever the gamemode says for everyone.
            var st = State(p!);
            st.God = !GodFor(p!);
            ApplyRules(p!, false);
            if (st.God == true && p!.PlayerPawn.Value is { IsValid: true } pawn && pawn.LifeState == (byte)LifeState_t.LIFE_ALIVE)
            {
                pawn.Health = Math.Max(pawn.Health, pawn.MaxHealth);   // back to full
                Utilities.SetStateChanged(pawn, "CBaseEntity", "m_iHealth");
            }
            p!.PrintToChat(Tag + (st.God == true ? "God mode on: you take no damage." : "God mode off: you take damage" + (GodMode ? " (everyone else keeps the gamemode's god mode)." : ".")));
        }));
        RegisterEventHandler<EventPlayerSpawn>((e, _) =>
        {
            if (e.Userid is { IsValid: true } p) AddTimer(0.1f, () => { if (p.IsValid) ApplyRules(p, true); });
            return HookResult.Continue;
        });
    }

    /// <summary>Every tick; twice a second it puts god mode on (or back off) for everyone alive.</summary>
    private void RulesTick()
    {
        if (++_rulesTicks % 32 != 0 || !_entitiesReady) return;
        var god = GodMode;
        if (!god && !_godOn && !Blasting && _placed.Count == 0 && !_players.Values.Any(s => s.God == true)) return;   // nothing of ours to keep or undo
        foreach (var p in Utilities.GetPlayers()) if (p.IsValid) ApplyRules(p, false);
        _godOn = god;
    }

    /// <summary>The player's own /god choice when they made one, else the gamemode's god mode for everyone. A placed bot: see Killable. Off for whoever typed /explode while its blast lasts (Bomb.cs).</summary>
    private bool GodFor(CCSPlayerController p) => !BlastingFor(p) && GodOutsideBlast(p);

    private bool GodOutsideBlast(CCSPlayerController p) => p.IsBot && p.UserId is { } id && _placed.TryGetValue(id, out var spot) ? !Killable(spot) : (!p.IsBot && _players.TryGetValue(p.SteamID, out var st) ? st.God : null) ?? GodMode;

    private void ApplyRules(CCSPlayerController p, bool spawned)
    {
        var pawn = p.PlayerPawn.Value;
        if (pawn == null || !pawn.IsValid || pawn.LifeState != (byte)LifeState_t.LIFE_ALIVE) return;
        var god = GodFor(p);
        if (pawn.TakesDamage == god) pawn.TakesDamage = !god;
        if (!spawned) return;
        var hp = SpawnHealth;
        if (hp == 100 && pawn.MaxHealth == 100) return;
        pawn.MaxHealth = hp;
        pawn.Health = hp;
        Utilities.SetStateChanged(pawn, "CBaseEntity", "m_iMaxHealth");
        Utilities.SetStateChanged(pawn, "CBaseEntity", "m_iHealth");
    }
}
