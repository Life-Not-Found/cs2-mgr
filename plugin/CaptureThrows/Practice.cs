using System.Globalization;
using System.Reflection;
using System.Text.Json;
using CounterStrikeSharp.API;
using Microsoft.Extensions.Logging;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Admin;
using CounterStrikeSharp.API.Modules.Cvars;
using CounterStrikeSharp.API.Modules.Entities.Constants;
using CounterStrikeSharp.API.Modules.Memory;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>
/// Practice helpers, all bindable (`bind n css_noclip`): /noclip without sv_cheats, /bot puts a frozen enemy bot with
/// your weapon, which it cannot fire, where you stand (players can walk out of it), /crouch crouches or stands the placed bot you aim at (all: every one), /boost puts a bot
/// to stand on where you look (Boost.cs), /kickbot [all] kicks the one you aim at (or all you placed),
/// /clear removes smokes and fires, /rec records a lineup, a route or both and sends it to CS2 Manager's Captures.
/// </summary>
public partial class CaptureThrowsPlugin
{
    private sealed class Placed
    {
        public float[] Pos = new float[3];
        public float Yaw;
        public bool Crouch;
        public string Weapon = "weapon_ak47";     // what it holds (Bots.cs)
        public int Rearms;                         // times it got it again since it spawned
        public List<uint> Guns = new();            // those it holds now, as entity handles
        public bool Parked;                        // spawned before that: waits under the map
        public float BackAt;                       // killed: back on its spot from then on (cs2m_bot_respawn)
        public (byte Group, byte Attribute)? Solid;   // its own collision groups, from its first spawn
        public CsTeam Team;
        public bool Lift = true;   // boost bot: put its owner on its head when it spawns
        public ulong TrainFor;   // not 0: stands in for a teammate in this player's jump trainer (Jumps.cs), or is their wallbang target
        public bool Bang;        // the wallbang trainer's target: it can die, a kill through the wall counts (Wallbang.cs)
        public float ReadyAt;    // settled after a (re)spawn from then on
        public bool Auto;        // stands up under whoever jumps from its head (Boost.cs)
        public int Rider = -1;   // Auto: slot of the player last on its head
        public float EmptySince; // Auto: standing with nobody on it since then
        public ulong BoostFor;   // not 0: a boost bot for this player (/boost stands it up)
        public bool Follows;     // a boost bot (/boost, the boost trainer's): turns to the player like any bot; the others keep their placed yaw (HoldGaze)
    }

    private sealed class RouteRec
    {
        public float Start;
        public string? Name;
        public bool Armed;       // /rec round: waiting for the round to start
        public bool FromRound;   // times count from the round start (freeze time end)
        public bool Rec;         // /rec: a lineup, a route or both, decided when it stops
        public JumpRecording? Jump;           // /rec: the same moves, followed as a skill jump or boost
        public EndPose Pose = new();          // and whether it ends crouched
        public string? As;                    // /s jump, /s route: what the player says it is
        public List<Flight> Throws = new();   // /rec: throws that landed while recording
        public List<float[]> Path = new();   // x, y, z, seconds since the start
    }

    private const int RouteEveryTicks = 8;          // about 8 points a second at 64 tick
    private const float RouteMaxSeconds = 300f;

    private readonly Dictionary<int, Placed> _placed = new();   // bot userid -> its spot
    private readonly List<Placed> _pendingBots = new();         // bots asked for, not spawned yet
    private readonly HashSet<int> _ghosts = new();              // placed bots players can walk through for now
    private int _practiceTicks;

    public override void OnAllPluginsLoaded(bool hotReload) => TakeNoclip();

    /// SharpTimer (loaded with every gamemode) has its own css_noclip / css_nc (and css_help, its command list: ours is /menu): for admins it toggles too, undoing ours,
    /// and before that it says "Stop your timer using !timer first!". A Pre command listener does not stop it (tried in
    /// 0.14), so its definitions are taken out of CounterStrikeSharp's command manager. Internal fields: on failure
    /// it only logs, and both handlers run as before.
    private void TakeNoclip()
    {
        try
        {
            const BindingFlags F = BindingFlags.Instance | BindingFlags.NonPublic;
            object mgr = CommandManager;
            var inner = mgr.GetType().GetField("_inner", F)?.GetValue(mgr) ?? mgr;
            if (inner.GetType().GetField("_commandDefinitions", F)?.GetValue(inner) is not System.Collections.IDictionary defs
                || inner is not CounterStrikeSharp.API.Core.Commands.ICommandManager cm)
            {
                Logger.LogWarning("[CaptureThrows] could not reach the command manager; SharpTimer keeps its /noclip");
                return;
            }
            var foreign = new List<CounterStrikeSharp.API.Core.Commands.CommandDefinition>();
            foreach (System.Collections.DictionaryEntry e in defs)
            {
                if (e.Key is not ("css_noclip" or "css_nc" or "css_help") || e.Value is not System.Collections.IEnumerable list) continue;
                foreach (var d in list.OfType<CounterStrikeSharp.API.Core.Commands.CommandDefinition>())
                    if (d.Callback?.Method.DeclaringType?.Assembly != GetType().Assembly) foreign.Add(d);
            }
            foreach (var d in foreign) cm.RemoveCommand(d);
            Logger.LogInformation("[CaptureThrows] took {Count} noclip/help command(s) from other plugins", foreign.Count);
        }
        catch (Exception ex)
        {
            Logger.LogWarning("[CaptureThrows] could not take /noclip from SharpTimer: {Error}", ex.Message);
        }
    }

    private void LoadPractice()
    {
        AddCommand("css_noclip", "Fly through walls (on/off)", (p, i) => Cmd(p, i, () => Noclip(p!)));
        AddCommand("css_nc", "Same as /noclip", (p, i) => Cmd(p, i, () => Noclip(p!)));
        AddCommand("css_bot", "Put an enemy bot with your weapon where you stand", (p, i) => Cmd(p, i, () => PlaceBot(p!)));
        AddCommand("css_crouch", "Crouch or stand the bot you aim at (/crouch all: every bot)", (p, i) => Cmd(p, i, () => CrouchBot(p!, Arg(i))));
        LoadBots();
        LoadBoost();
        LoadWaypoint();
        // Server console only, for testing: a placed bot at x y z yaw t|ct [crouch|stand] [boost|auto|-] [weapon], and every bot's position and ground state.
        AddCommand("css_cs2m_botat", "", (p, i) =>
        {
            if (p != null || i.ArgCount < 6) return;
            float F(int n) => float.Parse(i.GetArg(n), CultureInfo.InvariantCulture);
            _pendingBots.Add(new Placed { Pos = new[] { F(1), F(2), F(3) }, Yaw = F(4), Team = i.GetArg(5) == "ct" ? CsTeam.CounterTerrorist : CsTeam.Terrorist, Crouch = i.GetArg(6) == "crouch", BoostFor = i.GetArg(7) is "boost" or "auto" ? 1UL : 0, Follows = i.GetArg(7) is "boost" or "auto", Auto = i.GetArg(7) == "auto", Weapon = i.ArgCount > 8 ? i.GetArg(8) : "weapon_ak47" });
            var quota = ConVar.Find("bot_quota")?.GetPrimitiveValue<int>() ?? 0;
            Server.ExecuteCommand((i.GetArg(5) == "ct" ? "bot_add_ct" : "bot_add_t") + $"; bot_quota {quota + 1}");
        });
        AddCommand("css_cs2m_botcrouch", "", (p, i) =>
        {
            if (p != null) return;
            foreach (var (id, spot) in _placed.ToList())
                Restance(id, spot, i.GetArg(1) == "1");
        });
        AddCommand("css_cs2m_botinfo", "", (p, i) =>
        {
            if (p != null) return;
            foreach (var b in Utilities.GetPlayers())
                if (b.IsBot && b.PlayerPawn.Value is { IsValid: true } bp && bp.AbsOrigin is { } o)
                    Console.WriteLine($"[CaptureThrows] bot {b.PlayerName} slot={b.Slot} placed={_placed.ContainsKey(b.UserId ?? -1)} pos={o.X:0.##} {o.Y:0.##} {o.Z:0.##} flags={bp.Flags} duck={(bp.MovementServices is { } m ? new CCSPlayer_MovementServices(m.Handle).DuckAmount : -1)} view={bp.ViewOffset.Z} hull={bp.Collision?.Mins.Z}..{bp.Collision?.Maxs.Z} move={bp.MoveType} actual={bp.ActualMoveType} ground={bp.GroundEntity.IsValid} ghost={_ghosts.Contains(b.UserId ?? -1)} group={bp.Collision?.CollisionGroup} alive={AlivePawn(b) != null} hp={bp.Health} hurt={bp.TakesDamage} difficulty={b.PawnBotDifficulty} holds={bp.WeaponServices?.ActiveWeapon.Value?.DesignerName}/{bp.WeaponServices?.ActiveWeapon.Value?.AttributeManager.Item.ItemDefinitionIndex} has={string.Join(",", bp.WeaponServices?.MyWeapons.Select(h => h.Value?.AttributeManager.Item.ItemDefinitionIndex.ToString()) ?? [])} loose={LooseGuns()}"
                      + (BotOf(bp) is { } ai ? $" look={ai.LookPitch:0}/{ai.LookYaw:0} eyes={bp.EyeAngles.X:0} sees={ai.IsEnemyVisible} doing='{SafeDesc(ai)}' until={ai.LookAtSpotTimestamp + ai.LookAtSpotDuration - Server.CurrentTime:0.0} team={b.Team} goal={ai.GoalPosition.X:0},{ai.GoalPosition.Y:0} spot={ai.LookAtSpot.X:0},{ai.LookAtSpot.Y:0},{ai.LookAtSpot.Z:0} state={Server.CurrentTime - ai.StateTimestamp:0.0} stopping={ai.IsStopping} stuck={ai.IsStuck}" : ""));
        });
        foreach (var name in new[] { "css_kickbot", "css_k" })
            AddCommand(name, "Kick the bot you aim at (/kickbot all: every bot you placed)", (p, i) => Cmd(p, i, () =>
            {
                if (Arg(i).Equals("all", StringComparison.OrdinalIgnoreCase)) RemovePlacedBots(p!); else KickAimedBot(p!);
            }));
        AddCommand("css_clear", "Remove all smokes and fires", (p, i) => Cmd(p, i, () => ClearUtility(p!)));
        RegisterEventHandler<EventPlayerSpawn>((e, _) =>
        {
            if (e.Userid is not { IsValid: true, IsBot: true } b) return HookResult.Continue;
            // One with a spot goes there at once, not after being seen at the team's spawn.
            if (b.UserId is { } id && _placed.ContainsKey(id)) Server.NextFrame(() => { if (b.IsValid) BotSpawned(b); });
            else AddTimer(0.2f, () => { if (b.IsValid) BotSpawned(b); });
            return HookResult.Continue;
        });
        RegisterEventHandler<EventPlayerDeath>((e, _) =>
        {
            if (e.Userid is { IsValid: true, IsBot: false } p && _players.TryGetValue(p.SteamID, out var s) && s.Route != null) StopRoute(p, s, "You died");
            return HookResult.Continue;
        });
        // /rec round: recording starts when players can move (freeze time over), so times are round times.
        RegisterEventHandler<EventRoundStart>((_, _) =>
        {
            if (ConVar.Find("mp_freezetime")?.GetPrimitiveValue<int>() is null or <= 0) Server.NextFrame(StartArmedRoutes);
            return HookResult.Continue;
        });
        RegisterEventHandler<EventRoundFreezeEnd>((_, _) => { StartArmedRoutes(); RestoreFreeze(); return HookResult.Continue; });
        RegisterEventHandler<EventRoundEnd>((_, _) =>
        {
            foreach (var (id, s) in _players)
                if (s.Route is { FromRound: true, Armed: false } && Utilities.GetPlayerFromSteamId(id) is { IsValid: true } p) StopRoute(p, s, "Round over");
            return HookResult.Continue;
        });
        RegisterEventHandler<EventPlayerDisconnect>((e, _) =>
        {
            if (e.Userid?.UserId is int id) _placed.Remove(id);
            return HookResult.Continue;
        });
        RegisterListener<Listeners.OnMapEnd>(() => { _placed.Clear(); _pendingBots.Clear(); _ghosts.Clear(); foreach (var s in _players.Values) s.Route = null; });
    }

    // ------------------------------------------------------------------ noclip

    private static void SetMove(CCSPlayerPawn pawn, MoveType_t t)
    {
        pawn.MoveType = t;
        Schema.SetSchemaValue(pawn.Handle, "CBaseEntity", "m_nActualMoveType", (int)t);
        Utilities.SetStateChanged(pawn, "CBaseEntity", "m_MoveType");
    }

    private void Noclip(CCSPlayerController p)
    {
        var pawn = p.PlayerPawn.Value;
        if (pawn == null || !pawn.IsValid || pawn.LifeState != (byte)LifeState_t.LIFE_ALIVE) { p.PrintToChat(Tag + "Join a team first."); return; }
        var st = State(p);
        if (st.NoclipTick == Server.TickCount) return;   // one toggle per tick, however many handlers see the command
        st.NoclipTick = Server.TickCount;
        var on = pawn.MoveType != MoveType_t.MOVETYPE_NOCLIP;
        // Leaving noclip keeps your speed (it used to stop you dead).
        SetMove(pawn, on ? MoveType_t.MOVETYPE_NOCLIP : MoveType_t.MOVETYPE_WALK);
        p.PrintToChat(Tag + (on ? "Noclip on." : "Noclip off."));
    }

    // ------------------------------------------------------------------ bots

    private static CsTeam Enemy(CCSPlayerController p) => p.Team == CsTeam.Terrorist ? CsTeam.CounterTerrorist : CsTeam.Terrorist;

    private bool AddBot(CCSPlayerController p, Placed spot)
    {
        if (_placed.Count + _pendingBots.Count >= 20) { p.PrintToChat(Tag + "That is 20 placed bots: /kickbot all removes them."); return false; }
        _pendingBots.Add(spot);
        // bot_add_ct/t raises bot_quota by 2 on CS2 (seen on a real server: quota 0 -> 2, a second bot joins the other team), so
        // the quota is set back to one more than before in the same command.
        var quota = ConVar.Find("bot_quota")?.GetPrimitiveValue<int>() ?? 0;
        Server.ExecuteCommand((spot.Team == CsTeam.CounterTerrorist ? "bot_add_ct" : "bot_add_t") + $"; bot_quota {quota + 1}");
        return true;
    }

    private static CCSPlayerPawn? AlivePawn(CCSPlayerController p)
    {
        var pawn = p.PlayerPawn.Value;
        return pawn != null && pawn.IsValid && pawn.AbsOrigin != null && pawn.LifeState == (byte)LifeState_t.LIFE_ALIVE ? pawn : null;
    }

    private static int LooseGuns() => Utilities.GetAllEntities().Count(e => e.IsValid && e.DesignerName.StartsWith("weapon_") && !new CBaseEntity(e.Handle).OwnerEntity.IsValid);

    private void PlaceBot(CCSPlayerController p)
    {
        if (AlivePawn(p) is not { } pawn) { p.PrintToChat(Tag + "Join a team first."); return; }
        var o = pawn.AbsOrigin!;
        if (!AddBot(p, new Placed { Pos = new[] { o.X, o.Y, o.Z }, Yaw = pawn.EyeAngles.Y, Team = Enemy(p), Weapon = WeaponInHand(pawn) })) return;
        p.PrintToChat(Tag + "Bot with your weapon where you stand: step away. " + (BotsKillable ? "Kill it and it comes back there. " : "") + "Aim at it and \u0004/crouch\u0001 to crouch it; \u0004/kickbot all\u0001 removes them.");
    }

    /// <summary>A placed bot goes back to its spot at every spawn; a new bot takes the oldest waiting spot of its team.</summary>
    private void BotSpawned(CCSPlayerController b)
    {
        if (b.UserId is not int id) return;
        if (!_placed.TryGetValue(id, out var spot))
        {
            var i = _pendingBots.FindIndex(x => x.Team == b.Team);
            if (i < 0) return;
            spot = _pendingBots[i];
            _pendingBots.RemoveAt(i);
            _placed[id] = spot;
        }
        var pawn = b.PlayerPawn.Value;
        if (pawn == null || !pawn.IsValid) return;
        b.RemoveWeapons();
        if (Park(pawn, spot)) return;
        spot.ReadyAt = Server.CurrentTime + 0.2f;
        ApplyRules(b, false);
        if (spot.TrainFor == 0)
        {
            ArmBot(b, spot);   // it cannot fire it (see HoldFire)
        }
        // The trainer's too: it gets the spawn pistol after RemoveWeapons and fired it.
        AddTimer(0.1f, () => { if (b.IsValid) HoldFire(b); });
        AddTimer(0.5f, () => { if (b.IsValid) HoldFire(b); });
        pawn.Teleport(new Vector(spot.Pos[0], spot.Pos[1], spot.Pos[2]), new QAngle(0, spot.Yaw, 0), new Vector(0, 0, 0));
        SetMove(pawn, MoveType_t.MOVETYPE_OBSOLETE);   // frozen in place
        Grounded(pawn);
        SetCrouch(pawn, spot.Crouch);
        // It appears inside the player who placed it, or under one who fell when it was killed: let players walk out first,
        // then it is solid again. Set every time: a respawn can change it whatever we thought it was.
        if (pawn.Collision is { } c) spot.Solid ??= (c.CollisionGroup, c.CollisionAttribute.CollisionGroup);
        KeepOnHead(spot);
        SetGhost(id, pawn, spot, SomeoneInside(pawn, spot.Crouch, 0));
        if (spot.BoostFor != 0 && spot.Lift && Utilities.GetPlayerFromSteamId(spot.BoostFor) is { IsValid: true } owner) AddTimer(0.1f, () => PutOnHead(owner, spot));
        spot.Lift = false;
    }

    /// <summary>
    /// A frozen bot is never simulated, so it never finds the ground: without FL_ONGROUND and a ground entity it keeps
    /// the in-air pose and looks like it floats (seen on a real server: flags 65680 and no ground entity, a walking bot has 65681).
    /// </summary>
    private static void Grounded(CCSPlayerPawn pawn)
    {
        if ((pawn.Flags & 1) == 0)
        {
            pawn.Flags |= 1;   // FL_ONGROUND
            Utilities.SetStateChanged(pawn, "CBaseEntity", "m_fFlags");
        }
        if (!pawn.GroundEntity.IsValid && Utilities.GetEntityFromIndex<CWorld>(0) is { IsValid: true } world)
        {
            pawn.GroundEntity.Raw = world.EntityHandle.Raw;
            Utilities.SetStateChanged(pawn, "CBaseEntity", "m_hGroundEntity");
        }
    }

    /// <summary>Weapons that cannot fire for a long while: the next attack is pushed far ahead (renewed in PracticeTick).</summary>
    private static void HoldFire(CCSPlayerController b)
    {
        var ws = b.PlayerPawn.Value?.WeaponServices;
        if (ws == null) return;
        var later = Server.TickCount + 64 * 600;
        foreach (var h in ws.MyWeapons)
        {
            var w = h.Value;
            if (w == null || !w.IsValid) continue;
            w.NextPrimaryAttackTick = later;
            w.NextSecondaryAttackTick = later;
        }
    }

    private static void SetCollision(CCSPlayerPawn pawn, byte group, byte attribute)
    {
        if (pawn.Collision == null) return;
        pawn.Collision.CollisionGroup = group;
        pawn.Collision.CollisionAttribute.CollisionGroup = attribute;
        Utilities.SetStateChanged(pawn, "CCollisionProperty", "m_CollisionGroup");
        Utilities.SetStateChanged(pawn, "CCollisionProperty", "m_collisionAttribute");
    }

    /// <summary>Players can walk through it until nobody is inside it (PracticeTick).</summary>
    private void SetGhost(int id, CCSPlayerPawn pawn, Placed spot, bool on)
    {
        if (spot.Solid is not { } own) return;
        if (on) _ghosts.Add(id); else _ghosts.Remove(id);
        const byte debris = (byte)CollisionGroup.COLLISION_GROUP_DEBRIS;
        SetCollision(pawn, on ? debris : own.Group, on ? debris : own.Attribute);
    }

    /// <summary>Everyone alive but the placed bots.</summary>
    private IEnumerable<CCSPlayerPawn> Bodies() => Utilities.GetPlayers()
        .Where(p => p.IsValid && !(p.UserId is { } id && _placed.ContainsKey(id))).Select(AlivePawn).OfType<CCSPlayerPawn>();

    /// <summary>
    /// Someone's body overlaps the bot's (standing on its head or against it does not count). Bodies are boxes 32 wide;
    /// deep: by how much at least, less than 0 to want them clear of each other.
    /// </summary>
    private bool SomeoneInside(CCSPlayerPawn bot, bool crouched, float deep)
    {
        if (bot.AbsOrigin is not { } o) return false;
        var top = o.Z + (crouched ? CrouchedHull : StandingHull);
        return Bodies().Any(b => b.AbsOrigin is { } q && MathF.Abs(q.X - o.X) < 32 - deep && MathF.Abs(q.Y - o.Y) < 32 - deep
            && q.Z < top - MathF.Max(deep, 0) && q.Z + StandingHull > o.Z);
    }

    /// <summary>
    /// Whoever sinks into a see-through bot's head (feet up to 12 units under its top, over it, not jumping) goes back on top, so
    /// it can turn solid under them instead of letting them fall through.
    /// </summary>
    private void LiftRiders(CCSPlayerPawn bot, bool crouched)
    {
        if (bot.AbsOrigin is not { } o) return;
        var top = o.Z + (crouched ? CrouchedHull : StandingHull);
        foreach (var b in Bodies())
        {
            if (b.AbsOrigin is not { } q || MathF.Abs(q.X - o.X) >= 32 || MathF.Abs(q.Y - o.Y) >= 32 || q.Z >= top || q.Z < top - 12) continue;
            var v = b.AbsVelocity;
            if (v.Z > 0) continue;   // jumping up through it: not standing on it
            b.Teleport(new Vector(q.X, q.Y, top + 0.5f), null, new Vector(v.X, v.Y, MathF.Max(0, v.Z)));
        }
    }

    /// <summary>It was killed under someone and is back before they fell far: they stand on its head again.</summary>
    private void KeepOnHead(Placed spot)
    {
        var top = spot.Pos[2] + (spot.Crouch ? CrouchedHull : StandingHull);
        foreach (var b in Bodies())
        {
            if (b.AbsOrigin is not { } q || MathF.Abs(q.X - spot.Pos[0]) >= 32 || MathF.Abs(q.Y - spot.Pos[1]) >= 32 || q.Z >= top || q.Z < top - 24) continue;
            b.Teleport(new Vector(q.X, q.Y, top + 0.5f), null, new Vector(b.AbsVelocity.X, b.AbsVelocity.Y, 0));
        }
    }

    private static void SetCrouch(CCSPlayerPawn pawn, bool down)
    {
        try
        {
            var ms = new CCSPlayer_MovementServices(pawn.MovementServices!.Handle);
            ms.DuckAmount = down ? 1f : 0f;
            ms.Ducked = down;
            ms.Ducking = false;
        }
        catch { /* no movement services */ }
        // FL_DUCKING too, as a bot crouching by itself has (seen on a real server: 65683 crouched, 65681 standing); without it a
        // frozen crouched bot is posed like it floats.
        var flags = down ? pawn.Flags | 2u : pawn.Flags & ~2u;
        if (flags != pawn.Flags)
        {
            pawn.Flags = flags;
            Utilities.SetStateChanged(pawn, "CBaseEntity", "m_fFlags");
        }
    }

    // ------------------------------------------------------------------ crouch, boost

    private const float CrouchedHull = 54f, StandingHull = 72f;

    /// <summary>The placed bot closest to where the player aims (within about 12 degrees), or null.</summary>
    private (int Id, Placed Spot)? AimedBot(CCSPlayerController p, CCSPlayerPawn pawn)
    {
        var o = pawn.AbsOrigin!;
        var a = pawn.EyeAngles;
        var (pr, yr) = (a.X * MathF.PI / 180, a.Y * MathF.PI / 180);
        var f = (X: MathF.Cos(pr) * MathF.Cos(yr), Y: MathF.Cos(pr) * MathF.Sin(yr), Z: -MathF.Sin(pr));
        var eye = (X: o.X, Y: o.Y, Z: o.Z + pawn.ViewOffset.Z);
        (int, Placed)? best = null;
        var bestCos = MathF.Cos(12 * MathF.PI / 180);
        foreach (var (id, spot) in _placed)
        {
            var to = (X: spot.Pos[0] - eye.X, Y: spot.Pos[1] - eye.Y, Z: spot.Pos[2] + (spot.Crouch ? 32 : 48) - eye.Z);
            var len = MathF.Sqrt(to.X * to.X + to.Y * to.Y + to.Z * to.Z);
            if (len < 1) continue;
            var cos = (to.X * f.X + to.Y * f.Y + to.Z * f.Z) / len;
            if (cos > bestCos) { bestCos = cos; best = (id, spot); }
        }
        return best;
    }

    private void CrouchBot(CCSPlayerController p, string arg)
    {
        if (AlivePawn(p) is not { } pawn) { p.PrintToChat(Tag + "Join a team first."); return; }
        if (_placed.Count == 0) { p.PrintToChat(Tag + "No placed bots: \u0004/bot\u0001 puts one where you stand."); return; }
        if (arg.Equals("all", StringComparison.OrdinalIgnoreCase))
        {
            // All crouch, unless all already are: then all stand.
            var down = _placed.Values.Any(s => !s.Crouch);
            foreach (var (id, spot) in _placed) ApplyCrouch(id, spot, down);
            p.PrintToChat(Tag + (down ? "All placed bots crouch." : "All placed bots stand."));
            return;
        }
        if (AimedBot(p, pawn) is not { } hit) { p.PrintToChat(Tag + "Aim at a placed bot (or \u0004/crouch all\u0001)."); return; }
        ApplyCrouch(hit.Id, hit.Spot, !hit.Spot.Crouch);
        p.PrintToChat(Tag + (hit.Spot.Crouch ? "Crouching." : "Standing."));
    }

    private void ApplyCrouch(int id, Placed spot, bool down)
    {
        spot.Crouch = down;
        if (Utilities.GetPlayerFromUserid(id)?.PlayerPawn.Value is { IsValid: true } bp) SetCrouch(bp, down);
    }

    /// <summary>
    /// Respawn on the next frame, not inside the player's command: the first Respawn of a server run took 225 ms (the
    /// function is looked up then) and the server dropped the player for using too much time on one command
    /// (NETWORK_DISCONNECT_OVERFLOW, seen on a real server).
    /// </summary>
    private static void RespawnLater(CCSPlayerController bot) => Server.NextFrame(() => { if (bot.IsValid) bot.Respawn(); });

    private static bool OnHead(Vector o, Placed spot)
    {
        var dx = o.X - spot.Pos[0]; var dy = o.Y - spot.Pos[1];
        var top = spot.Pos[2] + (spot.Crouch ? CrouchedHull : StandingHull);
        return dx * dx + dy * dy < 34 * 34 && o.Z > top - 8 && o.Z < top + 24;
    }

    private static void PutOnHead(CCSPlayerController p, Placed spot)
    {
        if (!p.IsValid || AlivePawn(p) is not { } pawn) return;
        pawn.Teleport(new Vector(spot.Pos[0], spot.Pos[1], spot.Pos[2] + (spot.Crouch ? CrouchedHull : StandingHull) + 1), null, new Vector(0, 0, 0));
    }

    /// <summary>/kickbot: kicks the bot (placed or not) closest to where the player aims, within about 12 degrees.</summary>
    private void KickAimedBot(CCSPlayerController p)
    {
        if (AlivePawn(p) is not { } pawn) { p.PrintToChat(Tag + "Join a team first."); return; }
        var o = pawn.AbsOrigin!;
        var a = pawn.EyeAngles;
        var (pr, yr) = (a.X * MathF.PI / 180, a.Y * MathF.PI / 180);
        var f = (X: MathF.Cos(pr) * MathF.Cos(yr), Y: MathF.Cos(pr) * MathF.Sin(yr), Z: -MathF.Sin(pr));
        var eye = (X: o.X, Y: o.Y, Z: o.Z + pawn.ViewOffset.Z);
        CCSPlayerController? best = null;
        var bestCos = MathF.Cos(12 * MathF.PI / 180);
        foreach (var b in Utilities.GetPlayers().Where(b => b is { IsValid: true, IsBot: true, IsHLTV: false }))
        {
            if (b.PlayerPawn.Value is not { IsValid: true, AbsOrigin: { } bo } bp || bp.LifeState != (byte)LifeState_t.LIFE_ALIVE) continue;
            var to = (X: bo.X - eye.X, Y: bo.Y - eye.Y, Z: bo.Z + 40 - eye.Z);
            var len = MathF.Sqrt(to.X * to.X + to.Y * to.Y + to.Z * to.Z);
            if (len < 1) continue;
            var cos = (to.X * f.X + to.Y * f.Y + to.Z * f.Z) / len;
            if (cos > bestCos) { bestCos = cos; best = b; }
        }
        if (best == null) { p.PrintToChat(Tag + "Aim at a bot (\u0004/kickbot all\u0001 removes all the bots you placed)."); return; }
        var name = best.PlayerName;
        _placed.Remove((int)best.UserId!);
        Server.ExecuteCommand($"bot_kick \"{name}\"");   // also lowers bot_quota
        p.PrintToChat(Tag + $"Kicked {name}.");
    }

    private void RemovePlacedBots(CCSPlayerController p)
    {
        var n = 0;
        foreach (var id in _placed.Keys.ToList())
        {
            var b = Utilities.GetPlayerFromUserid(id);
            if (b is { IsValid: true, IsBot: true }) { Server.ExecuteCommand($"bot_kick \"{b.PlayerName}\""); n++; }   // bot_kick also lowers bot_quota
        }
        _placed.Clear();
        _pendingBots.Clear();
        p.PrintToChat(Tag + (n == 0 ? "No placed bots." : $"Removed {n} bot{(n == 1 ? "" : "s")}."));
    }

    // ------------------------------------------------------------------ clear

    /// Removing smokes and fires took 223 ms inside the command, and CS2 drops a client whose command takes over ~200 ms
    /// ("Overflow error"): the work runs after the command, one entity a frame, and logs what each removal cost.
    private void ClearUtility(CCSPlayerController p)
    {
        var name = p.PlayerName;
        RemoveUtility(null, n =>
        {
            if (n > 0) Server.PrintToChatAll(Tag + $"{name} cleared the smokes and fires.");
            else if (p.IsValid) p.PrintToChat(Tag + "No smokes or fires to clear.");
        });
    }

    /// <summary>
    /// The trainer going to another lineup: what is left of the last one would only be in the way. Alone on the server
    /// everything goes, otherwise only this player's own.
    /// </summary>
    private void ClearForTrainee(CCSPlayerController p)
    {
        // A little later: a fire is only there just after its molotov broke.
        AddTimer(0.15f, () =>
        {
            if (!p.IsValid || p.PlayerPawn.Value is not { IsValid: true } pawn) return;
            var mine = pawn.Index;
            RemoveUtility(Humans().Any(h => h.SteamID != p.SteamID) ? e => ThrownBy(e) == mine : null, null);
        }, CounterStrikeSharp.API.Modules.Timers.TimerFlags.STOP_ON_MAPCHANGE);
    }

    /// <summary>Entity index of the pawn that threw it, if CS2 says.</summary>
    private static uint? ThrownBy(CBaseEntity e)
    {
        if (e.DesignerName != "inferno" && new CBaseCSGrenadeProjectile(e.Handle).Thrower.Value is { IsValid: true } t) return t.Index;
        return e.OwnerEntity.Value is { IsValid: true } o ? o.Index : null;
    }

    /// <summary>Removes smokes and fires (those <paramref name="only"/> picks); <paramref name="done"/> gets how many.</summary>
    private void RemoveUtility(Func<CBaseEntity, bool>? only, Action<int>? done)
    {
        var count = 0;
        var todo = new List<CBaseEntity>();
        Server.NextFrame(() =>
        {
            var sw = System.Diagnostics.Stopwatch.StartNew();
            foreach (var d in new[] { "smokegrenade_projectile", "inferno", "molotov_projectile" })
                todo.AddRange(Utilities.FindAllEntitiesByDesignerName<CBaseEntity>(d).Where(e => e.IsValid && (only == null || only(e))));
            count = todo.Count;
            if (sw.ElapsedMilliseconds >= 10) Console.WriteLine($"[CaptureThrows] finding smokes and fires took {sw.ElapsedMilliseconds} ms");
            if (count == 0) { done?.Invoke(0); return; }
            Next();
        });
        void Next()
        {
            while (todo.Count > 0)
            {
                var e = todo[^1]; todo.RemoveAt(todo.Count - 1);
                if (!e.IsValid) continue;
                var sw = System.Diagnostics.Stopwatch.StartNew();
                var what = e.DesignerName;
                _flights.Remove(e.Index);
                e.Remove();
                if (sw.ElapsedMilliseconds >= 10) Console.WriteLine($"[CaptureThrows] removing {what} took {sw.ElapsedMilliseconds} ms");
                break;
            }
            if (todo.Count > 0) { Server.NextFrame(Next); return; }
            if (done != null) Server.NextFrame(() => done(count));
        }
    }

    // ------------------------------------------------------------------ routes

    /// <summary>
    /// /rec round [-f] [name]: the recording waits for the round start (round times). The round restarts in 10 s
    /// (anyone's /c stops the countdown; /rec round again proposes it again) with a 3 s freeze; -f (full admins), or
    /// alone on the server, restarts at once.
    /// </summary>
    private void RecRound(CCSPlayerController p, List<string> words)
    {
        var s = State(p);
        var force = words.RemoveAll(w => w.Equals("-f", StringComparison.OrdinalIgnoreCase)) > 0;
        var rest = Short(string.Join(' ', words.Skip(1)));
        var alone = Humans().Count() <= 1;
        if (force && !IsRoot(p) && !alone) { p.PrintToChat(Tag + "Only full admins force it: \u0004/rec round\u0001 restarts in 10 seconds."); return; }
        if (s.Route is { Armed: false }) { p.PrintToChat(Tag + "You are recording: \u0004/s\u0001 keeps it first, \u0004/c\u0001 drops it."); return; }
        // Already waiting (a restart was cancelled): keep it and propose the restart again.
        s.Arm = Arm.Off; s.Landed = null;
        s.Route ??= new RouteRec { Armed = true, FromRound = true, Rec = true };
        if (rest.Length > 0) s.Route.Name = rest;
        p.PrintToChat(Tag + "You record from the moment players can move, with round times. \u0004/s\u0001 keeps it, the round end or your death too.");
        if (force || alone)   // alone on the server: nobody to warn
        {
            StopRouteRestart();
            RestartForRoute();
            Server.PrintToChatAll(Tag + $"{p.PlayerName} restarts the round to record it.");
            return;
        }
        if (_routeRestart != null) { p.PrintToChat(Tag + "A round restart is already counting down."); return; }
        var at = Server.CurrentTime + RouteRestartSeconds;
        Server.PrintToChatAll(Tag + $"{p.PlayerName} records a round: it restarts in {RouteRestartSeconds:0} seconds. \u0004/c\u0001 cancels.");
        _routeRestart = AddTimer(1f, () =>
        {
            var left = (int)MathF.Round(at - Server.CurrentTime);
            if (left <= 0) { StopRouteRestart(); RestartForRoute(); return; }
            if (left <= 3) Server.PrintToChatAll(Tag + $"Round restart in {left}...");
        }, CounterStrikeSharp.API.Modules.Timers.TimerFlags.REPEAT | CounterStrikeSharp.API.Modules.Timers.TimerFlags.STOP_ON_MAPCHANGE);
    }

    private const float RouteRestartSeconds = 10f;
    private CounterStrikeSharp.API.Modules.Timers.Timer? _routeRestart;

    private void StopRouteRestart() { _routeRestart?.Kill(); _routeRestart = null; }

    private const int RouteFreezeSeconds = 3;
    private string? _freezeBefore;

    /// <summary>
    /// Restarts the round with a 3 s freeze time, so everyone stands ready on their spawn and starts running when the
    /// round starts (when the route's clock starts). The gamemode's own freeze time comes back at that round start.
    /// </summary>
    private void RestartForRoute()
    {
        _freezeBefore ??= ConVar.Find("mp_freezetime")?.GetPrimitiveValue<int>().ToString(CultureInfo.InvariantCulture);
        Server.ExecuteCommand($"mp_freezetime {RouteFreezeSeconds}");
        Server.ExecuteCommand("mp_restartgame 1");
        Server.PrintToChatAll(Tag + $"The round starts {RouteFreezeSeconds} seconds after the restart: run when it does.");
    }

    private void RestoreFreeze()
    {
        if (_freezeBefore == null) return;
        Server.ExecuteCommand($"mp_freezetime {_freezeBefore}");
        _freezeBefore = null;
    }

    /// <summary>/c: anyone stops a /rec round countdown; the waiting recordings wait for the next round instead.</summary>
    private void CancelRouteRestart(CCSPlayerController p)
    {
        if (_routeRestart == null) { p.PrintToChat(Tag + "No round restart to cancel."); return; }
        StopRouteRestart();
        Server.PrintToChatAll(Tag + $"{p.PlayerName} cancelled the round restart. Waiting recordings start with the next round.");
    }

    private static void AddRoutePoint(RouteRec r, CCSPlayerPawn pawn)
    {
        var o = pawn.AbsOrigin!;
        r.Path.Add(new[] { o.X, o.Y, o.Z, Server.CurrentTime - r.Start });
    }

    /// <summary>Every tick: a point every few ticks for each player recording a route.</summary>
    private void PracticeTick()
    {
        // Placed bots: solid again once nobody is inside them. Every tick: someone put on a see-through bot's head
        // (/boost under you spawns it inside you) sinks into it within a few ticks, and then counted as inside and fell through.
        foreach (var id in _ghosts.ToList())
        {
            var bp = Utilities.GetPlayerFromUserid(id)?.PlayerPawn.Value;
            if (bp is not { IsValid: true } || !_placed.TryGetValue(id, out var gs)) { _ghosts.Remove(id); continue; }
            LiftRiders(bp, gs.Crouch);
            if (!SomeoneInside(bp, gs.Crouch, -1)) SetGhost(id, bp, gs, false);
        }
        HoldGaze();
        HelpBots();
        LiftGaze();
        if (++_practiceTicks % RouteEveryTicks != 0) return;
        foreach (var (steamId, s) in _players)
        {
            if (s.Route == null || s.Route.Armed) continue;
            var p = Utilities.GetPlayerFromSteamId(steamId);
            var pawn = p?.PlayerPawn.Value;
            if (p == null || pawn == null || !pawn.IsValid || pawn.AbsOrigin == null) continue;
            AddRoutePoint(s.Route, pawn);
            if (Server.CurrentTime - s.Route.Start > RouteMaxSeconds) StopRoute(p, s, $"That is {RouteMaxSeconds / 60:0} minutes: route saved.");
        }
        // Solid with someone in it, however that came about: they could not get out.
        foreach (var (id, spot) in _placed)
            if (!spot.Parked && !_ghosts.Contains(id) && Utilities.GetPlayerFromUserid(id) is { IsValid: true } b && AlivePawn(b) is { } bp && SomeoneInside(bp, spot.Crouch, 1)) SetGhost(id, bp, spot, true);
        // Crouching bots stand up when their AI thinks; put them down again. Rifles stay unable to fire.
        if (_practiceTicks % (RouteEveryTicks * 4) == 0)
            foreach (var (id, spot) in _placed)
            {
                var b = Utilities.GetPlayerFromUserid(id);
                if (b is not { IsValid: true } || AlivePawn(b) is not { } bp) continue;
                if (bp.MoveType == MoveType_t.MOVETYPE_OBSOLETE) Grounded(bp);
                if (spot.Crouch) SetCrouch(bp, true);
                if (spot.TrainFor == 0 && !spot.Parked) KeepWeapon(b, bp, spot);
                HoldFire(b);
            }
    }

    private void StartArmedRoutes()
    {
        foreach (var (id, s) in _players)
        {
            if (s.Route is not { Armed: true } r) continue;
            var pawn = Utilities.GetPlayerFromSteamId(id)?.PlayerPawn.Value;
            if (pawn is not { IsValid: true } || pawn.AbsOrigin == null || pawn.LifeState != (byte)LifeState_t.LIFE_ALIVE) continue;
            r.Armed = false;
            r.Start = Server.CurrentTime;
            AddRoutePoint(r, pawn);
            Utilities.GetPlayerFromSteamId(id)?.PrintToChat(Tag + "Route recording: go.");
        }
    }

    /// <summary>
    /// Drops the standing still at the end (typing /s, waiting for the round end): the route ends where the
    /// player arrived, the first point within IdleRadius of where they finally stood.
    /// </summary>
    private const float IdleRadius = 24f;
    private static void TrimIdleEnd(List<float[]> path)
    {
        if (path.Count < 3) return;
        var last = path[^1];
        var k = path.Count - 1;
        while (k > 0)
        {
            var q = path[k - 1];
            var (dx, dy, dz) = (q[0] - last[0], q[1] - last[1], q[2] - last[2]);
            if (dx * dx + dy * dy + dz * dz > IdleRadius * IdleRadius) break;
            k--;
        }
        if (k < path.Count - 1) path.RemoveRange(k + 1, path.Count - k - 1);
    }

    /// <summary>
    /// /rec [name]: one recording for everything. While it runs the player's path is kept like a route and every
    /// throw that lands is kept; /s (or death, or the round end after /rec round) decides what it was: threw and
    /// stayed within a run-up of the start (RunUp.MaxUnits) = lineups (per spot the last throw), moved and threw nothing =
    /// a route, went further and threw = both (the route and every throw). Stood on someone = a boost (with the throws).
    /// Jumped without throwing = a skill jump or a route (JumpTrack.LooksLikeJump); the capture then holds both, and /s jump
    /// or /s route, or a button in Captures, swaps them. A round recording is a route from 150 units on. /rec round [-f] [name] starts it with the round.
    /// </summary>
    private const float RecMovedUnits = 150f;
    private void RecCommand(CCSPlayerController p, string arg)
    {
        var s = State(p);
        var words = arg.Split(' ', StringSplitOptions.RemoveEmptyEntries);
        if (words.Length > 0 && words[0].Equals("round", StringComparison.OrdinalIgnoreCase)) { RecRound(p, words.ToList()); return; }
        if (s.Route != null) { p.PrintToChat(Tag + "Already recording: \u0004/s\u0001 keeps it, \u0004/c\u0001 drops it."); return; }
        var pawn = AlivePawn(p);
        if (pawn?.AbsOrigin == null) { p.PrintToChat(Tag + "Join a team first."); return; }
        s.Arm = Arm.Off; s.Landed = null; s.Made = null; s.CanSwap = false; s.Fired.Clear();
        if (s.Jump != null) StopJumps(p, s);   // it would put them back on its start
        s.Route = new RouteRec
        {
            Rec = true, Start = Server.CurrentTime, Name = Short(arg) is { Length: > 0 } n ? n : null,
            Jump = s.Way is { } w && IsAt(Xyz(pawn.AbsOrigin), w.Pos)
                ? new JumpRecording(w.Pos, Xyz(pawn.EyeAngles), Server.CurrentTime, true)
                : new JumpRecording(Xyz(pawn.AbsOrigin), Xyz(pawn.EyeAngles), Server.CurrentTime),
        };
        AddRoutePoint(s.Route, pawn);
        p.PrintToChat(Tag + (s.Route.Name is { } named ? $"Recording \u0004{named}\u0001" : "Recording") + ": a lineup, a route, a boost or a skill jump. \u0004/s\u0001 keeps it, \u0004/c\u0001 drops it." + (s.Way != null ? " \u0004/w\u0001: try again from your waypoint." : ""));
        PostPlayers();
    }

    /// <summary>Ends a /rec recording and sends what it turned out to be, with one line about all of it.</summary>
    private void FinishRec(CCSPlayerController p, PlayerState s, RouteRec r, string? why)
    {
        var o = r.Path[0];
        var throws = r.Throws.Where(f => f.Land != null).ToList();
        var (bangs, noHit) = Wallbangs(s.Fired.Where(x => x.At >= r.Start));   // sprays through a wall into someone, the last from each spot
        s.Fired.Clear();
        if (bangs.Count == 0 && noHit > 0) p.PrintToChat(Tag + "Your spray went through the wall but hit nobody: only hits make a wallbang. Put a \u0004/bot\u0001 behind the wall and \u0004/rec\u0001 again.");
        var limit = throws.Count > 0 && !r.FromRound ? RunUp.MaxUnits : RecMovedUnits;
        var moved = r.As == "route" || r.Path.Any(q => RunUp.Dist(q, o) > limit);
        // A boost or a skill jump? What it could be instead goes along, for /s jump and /s route.
        var could = r.Jump is { } j ? j.Boost ?? (j.Air || (throws.Count > 0 && r.As != "jump") ? null : j.Best) : null;
        var boost = could != null && (could.Under != null || could.Bases.Count > 0);
        var jump = could != null && (r.As != null ? r.As == "jump" : boost || could == r.Jump!.Kept || could.LooksLikeJump(r.Path)) ? could : null;
        if (jump == null && could is { Jumped: false } && !boost) could = null;   // only walked off something
        s.Landed = null;
        PostPlayers();
        var head = why == null ? "" : why + ": ";
        if (!moved && throws.Count == 0 && jump == null && bangs.Count == 0) { p.PrintToChat(Tag + head + "nothing recorded (no throw landed, no shot went through a wall, and you did not move)."); return; }
        if (!moved)
        {
            // Tries from one spot: the last one counts. Throws from other spots are lineups of their own.
            throws = throws.Where((f, i) => !throws.Skip(i + 1).Any(g => RunUp.Dist(g.Pos, f.Pos) <= RecMovedUnits)).ToList();
            r.Path.Clear();
        }
        if (!moved && throws.Count == 1 && jump == null && bangs.Count == 0) { SendThrow(p, throws[^1], r.Name, ok => Said(p, head + (ok ? LineupSaved(throws[^1]) : "could not reach CS2 Manager: the lineup was not saved."))); return; }
        TrimIdleEnd(r.Path);   // empty when only the throws count
        var route = r.Path.Count >= 3 ? RouteBody(p, r) : null;
        var asJump = could == null ? null : JumpBody(p, could, r.Name, boost && r.Pose.Crouched(Server.CurrentTime));
        var ended = Server.CurrentTime;
        var swap = route != null && asJump != null;
        var main = jump != null ? asJump : route;
        if (swap) main!["alt"] = jump != null ? route : asJump;
        if (main == null && throws.Count == 0 && bangs.Count == 0) { p.PrintToChat(Tag + head + "that route is too short to keep."); return; }
        // The route, every throw and every wallbang go out; one line once all have answered.
        var parts = (main != null ? 1 : 0) + throws.Count + bangs.Count;
        var (mainOk, lineupsOk, bangsOk, answered) = (false, 0, 0, 0);
        var secs = r.Path.Count > 0 ? r.Path[^1][3] : 0;
        void Done()
        {
            if (++answered < parts) return;
            var what = new List<string>();
            var named = r.Name == null ? "" : $" \u0004{r.Name}\u0001";
            if (mainOk) what.Add(jump == null ? $"route{named} ({secs:0} s)" : (boost ? "boost" : "skill jump") + named + (jump.Hops.Count == 0 ? "" : $" ({jump.Hops.Count} {(jump.Hops.Count == 1 ? "jump" : "jumps")})"));
            if (lineupsOk > 0) what.Add(lineupsOk == 1 ? "lineup" : $"{lineupsOk} lineups");
            if (bangsOk > 0) what.Add((bangsOk == 1 ? "wallbang" : $"{bangsOk} wallbangs") + (main == null && throws.Count == 0 && r.Name != null ? $" \u0004{r.Name}\u0001" : ""));
            var failed = parts - (mainOk ? 1 : 0) - lineupsOk - bangsOk;
            Said(p, head + (what.Count == 0 ? "could not reach CS2 Manager: nothing was saved."
                : char.ToUpperInvariant(string.Join(" and ", what)[0]) + string.Join(" and ", what)[1..] + " recorded to CS2 Manager's Captures"
                  + (failed > 0 ? $" ({failed} could not be sent)." : ".")
                  + ((mainOk || bangsOk > 0) && r.Name == null ? " Name it: \u0004/name Window jump" : "")));
            if (mainOk && jump != null && jump.Bases.Any(b => b.Speed > 20)) p.PrintToChat(Tag + "Your teammate was moving. The trainer's bot stands where they were when you jumped, so this one may not work there.");
            if (mainOk && jump != null && boost && r.Pose.Crouched(ended)) p.PrintToChat(Tag + "It ends crouched. If not: untick \u0004Ends crouched\u0001 in CS2 Manager after the import.");
            if (!mainOk || !swap) return;
            s.CanSwap = true;
            p.PrintToChat(Tag + (jump != null ? "Was it a route? \u0004/s route\u0001 changes it." : $"Was it a {(boost ? "boost" : "skill jump")}? \u0004/s jump\u0001 changes it."));
        }
        if (main != null) PostCapture(p, main, ok => { mainOk = ok; Done(); });
        foreach (var f in throws) SendThrow(p, f, r.Name, ok => { if (ok) lineupsOk++; Done(); });
        foreach (var b in bangs) PostCapture(p, WallbangBody(p, b, r.Name), ok => { if (ok) bangsOk++; Done(); });
    }

    private void Said(CCSPlayerController p, string text)
    {
        if (text.Length > 0 && char.IsLower(text[0])) text = char.ToUpperInvariant(text[0]) + text[1..];
        p.PrintToChat(Tag + text);
    }

    /// <summary>A throw in a chat line: the grenade, then its name if it has one ("Smoke Moto").</summary>
    private static string Named(Flight f) => f.Name == null ? $"\u0004{Labels[f.Type]}\u0001" : $"{Labels[f.Type]} \u0004{f.Name}\u0001";

    private static string LineupSaved(Flight f) =>
        $"lineup {Named(f)} recorded to CS2 Manager ({f.How})." + (f.Name == null ? " Name it: \u0004/name A site smoke" : "");

    /// <summary>Sends a throw; <paramref name="done"/> runs on the game thread with whether it arrived, if the player is still here.</summary>
    private void SendThrow(CCSPlayerController p, Flight f, string? name, Action<bool> done)
    {
        if (name != null && f.Name == null) f.Name = name;
        var steamId = p.SteamID;
        Send(f, f.Land!, f.Seconds, status => Server.NextFrame(() =>
        {
            if (Utilities.GetPlayerFromSteamId(steamId) is { IsValid: true }) done(status is >= 200 and < 300);
        }));
    }

    private void StopRoute(CCSPlayerController p, PlayerState s, string? why)
    {
        var r = s.Route;
        s.Route = null;
        if (r == null || r.Armed) return;
        FinishRec(p, s, r, why);
    }

    private Dictionary<string, object?> RouteBody(CCSPlayerController p, RouteRec r) =>
        new()
        {
            ["type"] = "route", ["map"] = Server.MapName,
            ["name"] = r.Name ?? $"Route {DateTime.Now:HH:mm:ss}",
            ["game"] = new Dictionary<string, object?>
            {
                ["path"] = r.Path.Select(q => new[] { R(q[0]), R(q[1]), R(q[2]), Math.Round(q[3], 2) }).ToArray(),
                ["player"] = p.PlayerName, ["steamid"] = p.SteamID.ToString(CultureInfo.InvariantCulture),
                ["team"] = p.Team == CsTeam.CounterTerrorist ? "CT" : "T", ["build"] = _build,
                ["roundStart"] = r.FromRound,
            },
            ["t"] = new Dictionary<string, object?> { ["length"] = Math.Round(r.Path[^1][3], 1) },
        };

    private void PostCapture(CCSPlayerController p, Dictionary<string, object?> body, Action<bool> done)
    {
        var steamId = p.SteamID;
        Post("/api/throw", JsonSerializer.Serialize(body), status => Server.NextFrame(() =>
        {
            if (Utilities.GetPlayerFromSteamId(steamId) is { IsValid: true }) done(status is >= 200 and < 300);
        }));
    }
}
