using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Cvars;

namespace CaptureThrows;

/// <summary>
/// What the center-screen HUD (trainer status, center menu) needs from the game: the flicker fix and no warmup.
/// Surf's timer and overlay are SharpTimer's job (the manager installs it and loads it for the Surf preset).
/// </summary>
public partial class CaptureThrowsPlugin
{
    // CS2 keeps its Warmup text in the middle of the screen, where the trainer status and the center menu are drawn, and
    // starts a warmup again when a player joins an empty (hibernated) server. 1 (or mp_warmup_end, the Practice setting's
    // value) ends every warmup.
    public FakeConVar<string> NoWarmupCvar = new("cs2m_no_warmup", "End every warmup, so the HUD keeps the middle of the screen (1/0)", "0");
    private float _warmupEndedAt = -10;   // game time, which starts over on every map
    private int _hudTicks;
    private CCSGameRules? _rules;

    private void LoadHud()
    {
        // The game rules entity is new on every map; it is looked up again from round start on (an entity call while
        // the map is still loading breaks CounterStrikeSharp's entity access until the server restarts).
        RegisterListener<Listeners.OnMapStart>(_ => { _rules = null; _warmupEndedAt = -10; });
        RegisterEventHandler<EventRoundStart>((_, _) => { _rules = null; return HookResult.Continue; });
        RegisterEventHandler<EventRoundEnd>((_, _) => { NoRestartNotice(); return HookResult.Continue; });
    }

    /// <summary>Every tick.</summary>
    private void HudTick()
    {
        if (++_hudTicks % 8 == 0) EndWarmup();   // soon after the join: ending it starts the round over
        HoldCenterHtml();
    }

    /// <summary>
    /// The center HTML flashes about once a second unless the game thinks a restart is pending (the fix SharpTimer and
    /// CS2FlashingHtmlHudFix use). Only while something of ours is on screen, and not in warmup, where it fights the
    /// warmup text.
    /// </summary>
    private void HoldCenterHtml()
    {
        var shown = _players.Values.Any(s => s.Train != null) || _areaFor != null || VersusShown;
        if (!shown || !Rules()) return;
        if (!_rules!.WarmupPeriod) _rules.GameRestart = _rules.RestartRoundTime < Server.CurrentTime;
    }

    /// <summary>
    /// That fix leaves "restart pending" on until the tick after a round has ended (SharpTimer has it on in every gamemode),
    /// and with the time of the next round set the players read "Match restarting in 3...". Off before they are sent it; a
    /// real restart (mp_restartgame) keeps its notice.
    /// </summary>
    private void NoRestartNotice()
    {
        if (!Rules() || !_rules!.GameRestart || _rules.CompleteReset) return;
        _rules.GameRestart = false;
        RulesChanged();
    }

    /// <summary>Has the game send its rules to the players.</summary>
    private static void RulesChanged()
    {
        if (Utilities.FindAllEntitiesByDesignerName<CCSGameRulesProxy>("cs_gamerules").FirstOrDefault() is { } proxy)
            Utilities.SetStateChanged(proxy, "CCSGameRulesProxy", "m_pGameRules");
    }

    private void EndWarmup()
    {
        var v = NoWarmupCvar.Value.Trim();
        if (v != "1" && v != "mp_warmup_end") return;
        if (!InWarmup() || Server.CurrentTime - _warmupEndedAt < 1) return;
        _warmupEndedAt = Server.CurrentTime;
        Server.ExecuteCommand("mp_warmup_end");
    }

    private bool Rules()
    {
        if (!_entitiesReady) return false;
        _rules ??= Utilities.FindAllEntitiesByDesignerName<CCSGameRulesProxy>("cs_gamerules").FirstOrDefault()?.GameRules;
        return _rules != null;
    }

    private bool InWarmup() => Rules() && _rules!.WarmupPeriod;
}
