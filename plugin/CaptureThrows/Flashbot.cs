using System.Globalization;
using System.Text.Json;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Cvars;

namespace CaptureThrows;

/// <summary>
/// Flash lineups with a bot to blind (the playbook's "Add bot to blind", or /flashbot): the trainer puts a bot of the
/// other team there, and a flash counts when it blinds that bot for cs2m_train_flash_blind seconds, wherever it pops.
/// Flashes without one keep the hit radius, so pop flashes stay tight.
/// </summary>
public partial class CaptureThrowsPlugin
{
  public FakeConVar<string> TrainFlashBlindCvar = new("cs2m_train_flash_blind", "Lineup trainer: seconds a flash lineup's bot must be blinded for a hit", "1.5");

  private float FlashBlindNeed => float.TryParse(TrainFlashBlindCvar.Value.Trim().Trim('"'), NumberStyles.Float, CultureInfo.InvariantCulture, out var s) ? Math.Clamp(s, 0.1f, 6f) : 1.5f;

  private void LoadFlashbot()
  {
    AddCommand("css_flashbot", "Flash trainer: a bot this flash must blind (where you aim; here = where you stand; off = none)", (p, i) => Cmd(p, i, () => Flashbot(p!, i.ArgCount > 1 ? i.GetArg(1).ToLowerInvariant() : "")));
    // The trainee's flash blinded their bot: how long, for the judging a moment after the burst.
    RegisterEventHandler<EventPlayerBlind>((e, _) =>
    {
      if (e.Userid is { IsValid: true, IsBot: true, UserId: { } id } && _placed.TryGetValue(id, out var spot) && spot.TrainFor != 0
          && e.Attacker is { IsValid: true } a && a.SteamID == spot.TrainFor)
        State(a).Blinded = (Server.CurrentTime, e.BlindDuration);
      if (e.Userid is { IsValid: true, IsBot: true } b && e.Attacker is { IsValid: true, IsBot: false } by) SayBlind(b, by, e.BlindDuration);
      return HookResult.Continue;
    });
  }

  /// <summary>The flash being trained, when it has a bot to blind (its floor looked up when the manager gave only x, y).</summary>
  private Lineup? TrainingFlashBot(CCSPlayerController p)
  {
    var t = Trainee(p);
    var here = TrainList(t);
    if (t == null || t.MapDone || t.Index >= here.Count || t.Map != Server.MapName) return null;
    var l = here[t.Index];
    if (l.Type != "flash") return null;
    return BotSpot(l) != null ? l : null;
  }

  /// <summary>
  /// Where a lineup's bot stands (a wallbang's target, a flash's bot to blind). One placed on the radar has no height:
  /// the floor near the heights the lineup knows (where it is thrown, where it pops), worked out once.
  /// </summary>
  private static float[]? BotSpot(Lineup l)
  {
    if (l.Target is { Length: 2 } xy)
    {
      float[]? at = null;
      foreach (var z in new[] { l.Pos[2], l.Land[2] })
        foreach (var up in new[] { 20f, 72f, 140f, 260f })
          if (at == null) at = GroundAt(xy[0], xy[1], z + up, up + 600);
      if (at == null) Console.WriteLine($"[CaptureThrows] no floor for the bot of {l.Id} at {xy[0]} {xy[1]}");
      l.Target = at;
    }
    return l.Target is { Length: 3 } t ? t : null;
  }

  /// <summary>
  /// Go to in CS2 on a lineup with a bot: a /bot-style bot of the other team there (looking the saved way), unless one
  /// already stands on that spot. /kickbot removes it like any other.
  /// </summary>
  private void GotoBot(CCSPlayerController p, Lineup l)
  {
    if (BotSpot(l) is not { } at) return;
    if (_placed.Values.Concat(_pendingBots).Any(b => JumpTrack.Flat(b.Pos, at) < 24 && MathF.Abs(b.Pos[2] - at[2]) < 64)) return;
    if (!AddBot(p, new Placed { Pos = at, Yaw = l.TargetYaw, Crouch = l.TargetCrouch, Team = Enemy(p) })) return;
    p.PrintToChat(Tag + (l.Type == "wallbang" ? "A bot stands where the hit one stood." : "A bot stands where this flash should blind: chat says how long it is blinded.")
      + " \u0004/kickbot\u0001 removes it.");
  }

  // Bots one flash blinded, per thrower: said in one line on the next frame (every player_blind of a flash comes in one tick).
  private readonly Dictionary<ulong, List<string>> _blindLines = new();

  /// <summary>A bot blinded by a player's flash: chat tells the thrower which one and how long, unless the trainer judges it.</summary>
  private void SayBlind(CCSPlayerController bot, CCSPlayerController by, float seconds)
  {
    if (seconds <= 0) return;
    if (bot.UserId is { } id && _placed.TryGetValue(id, out var spot) && spot.TrainFor == by.SteamID && TrainingFlashBot(by) != null) return;   // "Hit: blinded 2.3 s"
    if (!_blindLines.TryGetValue(by.SteamID, out var lines))
    {
      _blindLines[by.SteamID] = lines = new();
      var steamId = by.SteamID;
      Server.NextFrame(() =>
      {
        if (!_blindLines.Remove(steamId, out var said) || Utilities.GetPlayerFromSteamId(steamId) is not { IsValid: true } who) return;
        who.PrintToChat(Tag + "Blinded: " + string.Join(", ", said));
      });
    }
    lines.Add($"\u0004{bot.PlayerName}\u0001 {seconds:0.0} s");
  }

  /// <summary>
  /// /flashbot (admins who may record, while training a flash): the bot goes where you aim and faces the lineup's spot;
  /// /flashbot here: where you stand, facing where you look, crouched if you are; /flashbot off: none, the hit radius
  /// counts again. Saved in the playbook.
  /// </summary>
  private void Flashbot(CCSPlayerController p, string how)
  {
    var t = Trainee(p);
    var here = TrainList(t);
    if (t == null || t.MapDone || t.Index >= here.Count || here[t.Index].Type != "flash") { p.PrintToChat(Tag + "\u0004/flashbot\u0001 is for a flash in the trainer: \u0004/train\u0001 until a flash comes up."); return; }
    if (!MaySave(p)) { p.PrintToChat(Tag + "Only admins who may record can change a lineup."); return; }
    if (AlivePawn(p) is not { } pawn) { p.PrintToChat(Tag + "Join a team first."); return; }
    var l = here[t.Index];
    Dictionary<string, object?>? bot = null;
    if (how is "off" or "remove" or "none") { }
    else if (how == "here")
    {
      bot = new() { ["pos"] = Xyz(pawn.AbsOrigin!), ["yaw"] = pawn.EyeAngles.Y, ["crouch"] = (pawn.Flags & 2u) != 0 };
    }
    else if (how == "")
    {
      if (AimSpot(pawn) is not { } at) { p.PrintToChat(Tag + "Aim at the floor where the enemy stands (within 2000 units), or \u0004/flashbot here\u0001 standing there."); return; }
      bot = new() { ["pos"] = at, ["yaw"] = MathF.Atan2(l.Pos[1] - at[1], l.Pos[0] - at[0]) * 180 / MathF.PI, ["crouch"] = false };
    }
    else { p.PrintToChat(Tag + "\u0004/flashbot\u0001 = where you aim, \u0004/flashbot here\u0001 = where you stand, \u0004/flashbot off\u0001 = no bot."); return; }
    var (steamId, id, title) = (p.SteamID, l.Id, Title(l));
    Post("/api/trainer/lineup/bot", JsonSerializer.Serialize(new Dictionary<string, object?> { ["id"] = id, ["bot"] = bot }), status => Server.NextFrame(() =>
    {
      if (Utilities.GetPlayerFromSteamId(steamId) is not { IsValid: true } who) return;
      if (status is < 200 or >= 300) { who.PrintToChat(Tag + (status == 404 ? $"{title} is not in the playbook any more." : "Could not reach CS2 Manager: nothing changed.")); return; }
      who.PrintToChat(Tag + (bot == null ? $"\u0004{title}\u0001 has no bot now: it counts by where it lands again."
        : $"\u0004{title}\u0001 counts when it blinds the bot for {FlashBlindNeed:0.#} s, wherever it pops. \u0004/flashbot off\u0001 takes it away."));
      Fetch(null);   // the bot moves there (BangTick)
    }));
  }

  /// <summary>A trainee's flash with a bot went off: a hit when it blinded the bot long enough (player_blind, a moment before or after the burst).</summary>
  private void JudgeFlash(CCSPlayerController p, Lineup l, float at)
  {
    if (!p.IsValid) return;
    var t = Trainee(p);
    var here = TrainList(t);
    if (t == null || t.MapDone || t.Index >= here.Count || here[t.Index].Id != l.Id) return;
    var s = State(p);
    var blind = s.Blinded is { } b && b.At >= at - 0.2f ? b.Seconds : 0f;
    s.Blinded = null;
    var need = FlashBlindNeed;
    t.Throws++;
    if (blind >= need)
    {
      t.Hits++;
      if (t.Hits >= Need) { Next(p, t, $"\u0004Hit {t.Hits}/{Need}\u0001, lineup done."); return; }
      p.PrintToChat(Tag + $"\u0004Hit\u0001 {t.Hits}/{Need}: the bot is blinded {blind:0.0} s");
    }
    else
    {
      t.Misses++;
      if (TrainMissResets) t.Hits = 0;
      p.PrintToChat(Tag + (blind > 0 ? $"\u0002Miss\u0001: the bot is blinded only {blind:0.0} s (needs {need:0.#}). " : "\u0002Miss\u0001: the bot did not see it. ") + $"{t.Hits}/{Need}");
    }
    TrainerStatus(p);
    AddTimer(0.4f, () => { if (p.IsValid && Trainee(p) != null) GiveFor(p, l); });
  }
}
