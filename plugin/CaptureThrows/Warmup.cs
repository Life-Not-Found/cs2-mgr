using System.Diagnostics;
using System.Reflection;
using System.Runtime.CompilerServices;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Cvars;
using CounterStrikeSharp.API.Modules.Memory;
using Microsoft.Extensions.Logging;

namespace CaptureThrows;

/// <summary>
/// The first /clear or /rethrow after a server start dropped the player with "Overflow error": the log said
/// "ProcessMessages has exhausted its CPU time budget. 223ms ... CNETMsg_StringCmd". A command runs inside the client's
/// message processing, and the first run of any .NET code pays for the JIT (ours and CounterStrikeSharp's) plus
/// CounterStrikeSharp's first native lookups. So: compile both assemblies ahead on a background thread at load, and
/// touch the native paths the commands use once per map, before a player can type anything.
/// </summary>
public partial class CaptureThrowsPlugin
{
    private readonly Stopwatch _saySw = new();

    private void LoadWarmup()
    {
        var log = Logger;
        WarmSignatures();
        Task.Run(() =>
        {
            var sw = Stopwatch.StartNew();
            var n = Precompile(typeof(CaptureThrowsPlugin).Assembly) + Precompile(typeof(BasePlugin).Assembly);
            log.LogInformation("[CaptureThrows] precompiled {Count} methods in {Ms} ms", n, sw.ElapsedMilliseconds);
        });
        RegisterListener<Listeners.OnMapStart>(_ => AddTimer(1f, WarmNative));
        // Where a slow chat line spends its time: say before every plugin's handler, and after them all.
        foreach (var c in new[] { "say", "say_team" })
        {
            AddCommandListener(c, (_, i) => { _saySw.Restart(); return HookResult.Continue; }, HookMode.Pre);
            AddCommandListener(c, (_, i) =>
            {
                if (_saySw.ElapsedMilliseconds >= 10) Console.WriteLine($"[CaptureThrows] chat \"{i.ArgString}\" took {_saySw.ElapsedMilliseconds} ms in all plugins");
                return HookResult.Continue;
            }, HookMode.Post);
        }
    }

    private static int Precompile(Assembly asm)
    {
        Type[] types;
        try { types = asm.GetTypes(); }
        catch (ReflectionTypeLoadException e) { types = e.Types.Where(t => t != null).ToArray()!; }
        var n = 0;
        const BindingFlags all = BindingFlags.Instance | BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.DeclaredOnly;
        foreach (var t in types)
        {
            if (t.ContainsGenericParameters) continue;
            foreach (var m in t.GetMethods(all).Cast<MethodBase>().Concat(t.GetConstructors(all)))
            {
                if (m.IsAbstract || m.ContainsGenericParameters || m.GetMethodBody() == null) continue;
                try { RuntimeHelpers.PrepareMethod(m.MethodHandle); n++; } catch { /* some methods cannot be prepared */ }
            }
        }
        return n;
    }

    /// Likely cause of the 223 ms (the log line below tells): CounterStrikeSharp's VirtualFunctions class resolves all its gamedata signatures
    /// (ClientPrint, UTIL_Remove, ...) by scanning the server binary in its static constructor, on first use. PrintToChat and
    /// Entity.Remove() both touch it, and PrepareMethod does not run static constructors. Run it here, on the main thread.
    private void WarmSignatures()
    {
        try
        {
            var sw = Stopwatch.StartNew();
            RuntimeHelpers.RunClassConstructor(typeof(VirtualFunctions).TypeHandle);
            Logger.LogInformation("[CaptureThrows] resolved CounterStrikeSharp's signatures in {Ms} ms", sw.ElapsedMilliseconds);
        }
        catch (Exception ex)
        {
            Logger.LogWarning("[CaptureThrows] resolving signatures failed: {Error}", ex.Message);
        }
    }

    /// Native calls the practice commands make, once per map with nobody waiting on them.
    private void WarmNative()
    {
        try
        {
            var sw = Stopwatch.StartNew();
            _ = ConVar.Find("sv_cheats")?.GetPrimitiveValue<bool>();
            foreach (var d in new[] { "smokegrenade_projectile", "inferno", "molotov_projectile", "cs_player_controller" })
                foreach (var e in Utilities.FindAllEntitiesByDesignerName<CBaseEntity>(d)) _ = e.IsValid;
            foreach (var p in Utilities.GetPlayers()) { _ = p.PlayerPawn.Value?.MoveType; _ = p.PlayerName; }
            Logger.LogInformation("[CaptureThrows] warmed up in {Ms} ms", sw.ElapsedMilliseconds);
        }
        catch (Exception ex)
        {
            Logger.LogWarning("[CaptureThrows] warm-up failed: {Error}", ex.Message);
        }
    }
}
