using System.Globalization;
using System.Text.Json;
using System.Text.Json.Serialization;
using CounterStrikeSharp.API;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>A skill jump from CS2 Manager's playbook (GET /api/trainer, "jumps").</summary>
public sealed class SkillJump
{
  [JsonPropertyName("id")] public string Id { get; set; } = "";
  [JsonPropertyName("name")] public string Name { get; set; } = "";
  [JsonPropertyName("pos")] public float[] Pos { get; set; } = new float[3];
  [JsonPropertyName("ang")] public float[] Ang { get; set; } = new float[3];
  [JsonPropertyName("land")] public float[] Land { get; set; } = new float[3];
  /// <summary>Empty for a boost nobody jumps from: just being up there.</summary>
  [JsonPropertyName("hops")] public List<SkillHop> Hops { get; set; } = new();
  /// <summary>A boost: the teammates to stand on. Bots take their place in the trainer.</summary>
  [JsonPropertyName("bases")] public List<SkillBase> Bases { get; set; } = new();
  /// <summary>x, y of a start put on CS2 Manager's map: another one than recorded, or for a boost recorded from the head up.</summary>
  [JsonPropertyName("from")] public float[]? From { get; set; }
  /// <summary>It ends crouched: only then it counts.</summary>
  [JsonPropertyName("crouch")] public bool Crouch { get; set; }
  /// <summary>x, y, z along the recording: the trail on easy.</summary>
  [JsonPropertyName("path")] public List<float[]> Path { get; set; } = new();
}

public sealed class SkillBase
{
  [JsonPropertyName("pos")] public float[] Pos { get; set; } = new float[3];
  [JsonPropertyName("yaw")] public float Yaw { get; set; }
  [JsonPropertyName("crouch")] public bool Crouch { get; set; }
  /// <summary>Stands up with the player on its head.</summary>
  [JsonPropertyName("stands")] public bool Stands { get; set; }
}

public sealed class SkillHop
{
  [JsonPropertyName("from")] public float[] From { get; set; } = new float[3];
  [JsonPropertyName("speed")] public float Speed { get; set; }
  [JsonPropertyName("to")] public float[] To { get; set; } = new float[3];
}

public sealed class MapJumps
{
  [JsonPropertyName("map")] public string Map { get; set; } = "";
  [JsonPropertyName("jumps")] public List<SkillJump> Jumps { get; set; } = new();
}

/// <summary>
/// Skill jumps. /rec [name], do the jump, /s: it goes to CS2 Manager's Captures like a lineup. /train jumps trains the
/// map's imported jumps, /train boosts its boosts: on the start spot, back there after every try, until
/// each one worked cs2m_train_hits times (cs2m_train_miss_resets counts here too). Boosts are recorded and trained the
/// same way: standing on a teammate (or the /boost bot) while recording saves where they stood; the trainer puts a bot there.
/// </summary>
public partial class CaptureThrowsPlugin
{
  private const float JumpBackDelay = 0.4f, BotWait = 6f;

  private sealed class JumpTraining
  {
    public bool Boosts;        // /train boosts; else /train jumps
    public int Index, Hits, Tries;
    public int Hints;          // /hint, for this jump
    public bool SaveTold;      // told that /s replaces the recording
    public SkillJump? J;       // the jump as it is trained (WithStart), worked out again for every try
    public string Last = "";
    public JumpTry? Try;       // null = waiting to be put back
    public float BackAt;
    public bool Placed;        // put back; the try starts on the next tick
    public bool Look;          // a boost without a jump: the player is just put up there
    public float BotsSince;    // waiting for the boost's bots since then, 0 = not waiting
    public bool Knife;         // knife out once per jump: it is the fastest and what most jumps are done with
    public string Map = "";    // the map it trains; another one (after a map change) starts from its first
    public bool MapDone;       // every one here made: waiting for the trainer's map change
    public CsTeam Team;        // to rejoin after a map change
    public readonly HashSet<string> DoneMaps = new();
  }

  private void LoadJumps()
  {
    LoadTrail();
    AddCommand("css_jumps", "This map's skill jumps", (p, i) => Cmd(p, i, () => Fetch(() => { if (p!.IsValid) ListJumps(p, false); })));
    AddCommand("css_boosts", "This map's boosts", (p, i) => Cmd(p, i, () => Fetch(() => { if (p!.IsValid) ListJumps(p, true); })));
    AddCommand("css_undo", "Back to the recording your /s replaced (the jump or boost you train, else the last one you replaced); again: the newer one", (p, i) => Cmd(p, i, () => UndoTry(p!)));
    // The trainer carries on after a map change it made (ResumeAll), from that map's first one.
    RegisterListener<Listeners.OnMapStart>(_ => { foreach (var s in _players.Values) s.Made = null; });
    RegisterEventHandler<EventPlayerSpawn>((e, _) =>
    {
      if (e.Userid is { IsValid: true, IsBot: false } p && _players.TryGetValue(p.SteamID, out var s) && s.Jump is { } j) BackToStart(j, 0.3f);
      return HookResult.Continue;
    });
  }

  /// <summary>/train jumps, /train boosts [number|reset].</summary>
  private void TrainJumps(CCSPlayerController p, bool boosts, string a)
  {
    if (a == "") ToggleJumps(p, 0, boosts);
    else if (a == "reset") JumpReset(p);
    else if (int.TryParse(a, out var n)) ToggleJumps(p, n, boosts);
    else p.PrintToChat(Tag + $"\u0004{TrainCmd(boosts)}\u0001 on/off, \u0004{TrainCmd(boosts)} 2\u0001 from the second one, \u0004{TrainCmd(boosts)} easy|medium|hard\u0001, \u0004/train reset\u0001, \u0004/n\u0001 for the next one; \u0004/{(boosts ? "boosts" : "jumps")}\u0001 lists them.");
  }

  /// <summary>This map's boosts, or its skill jumps, in the playbook's order.</summary>
  private List<SkillJump> JumpsHere(bool boosts) =>
    _data.Jumps.FirstOrDefault(m => m.Map == Server.MapName)?.Jumps.Where(j => j.Bases.Count > 0 == boosts).ToList() ?? new();

  private static string TrainCmd(bool boosts) => boosts ? "/train boosts" : "/train jumps";
  private static string Things(bool boosts, int n = 2) => (boosts ? "boost" : "skill jump") + (n == 1 ? "" : "s");

  private static string JumpTitle(SkillJump j) => string.IsNullOrWhiteSpace(j.Name) ? (j.Bases.Count > 0 ? "Boost" : "Jump") : j.Name;

  private void ListJumps(CCSPlayerController p, bool boosts)
  {
    var here = JumpsHere(boosts);
    var others = JumpsHere(!boosts).Count;
    if (here.Count == 0)
    {
      p.PrintToChat(Tag + $"No {Things(boosts)} for this map yet: \u0004/rec [name]\u0001, do one, \u0004/s\u0001, then import it in CS2 Manager, Captures."
        + (others > 0 ? $" It has {others} {Things(!boosts, others)}: \u0004{TrainCmd(!boosts)}" : ""));
      return;
    }
    p.PrintToChat(Tag + $"{(boosts ? "Boosts" : "Skill jumps")} on {Server.MapName}: \u0004{TrainCmd(boosts)} <number>");
    for (var i = 0; i < here.Count; i++) p.PrintToChat($" \u0004{i + 1}\u0001 {JumpTitle(here[i])}");
  }

  // ------------------------------------------------------------------ recording

  /// <summary>Who the player stands on, if anyone.</summary>
  private static Base? Under(CCSPlayerController p, float[] pos)
  {
    foreach (var o in Utilities.GetPlayers())
    {
      if (!o.IsValid || o.Slot == p.Slot || AlivePawn(o) is not { } pawn) continue;
      var at = Xyz(pawn.AbsOrigin!);
      if (Base.CrouchedUnder(pos, at) is not { } crouch) continue;
      var v = pawn.AbsVelocity;
      return new Base(o.Slot, at, pawn.EyeAngles.Y, crouch, MathF.Sqrt(v.X * v.X + v.Y * v.Y));
    }
    return null;
  }

  /// <summary>The capture for a jump or a boost.</summary>
  private Dictionary<string, object?> JumpBody(CCSPlayerController p, JumpTrack t, string? title, bool crouched)
  {
    var what = t.Bases.Count > 0 || t.Under != null ? "Boost" : "Jump";
    var land = t.End();
    return new Dictionary<string, object?>
    {
      ["type"] = "jump", ["map"] = Server.MapName,
      ["name"] = title ?? $"{what} {DateTime.Now:HH:mm:ss}",
      ["game"] = JumpGame(p, t.Start, t.Ang, land, t.Hops, t.Bases.Select(b => (b.Pos, b.Yaw, b.Crouch, b.Stands)), t.PathTo(land), crouched),
    };
  }

  private Dictionary<string, object?> JumpGame(CCSPlayerController p, float[] start, float[] ang, float[] land, IEnumerable<Hop> hops, IEnumerable<(float[] Pos, float Yaw, bool Crouch, bool Stands)> bases, IEnumerable<float[]> path, bool crouched) => new()
  {
    ["pos"] = R3(start), ["ang"] = R3(ang), ["land"] = R3(land), ["crouch"] = crouched,
    ["hops"] = hops.Select(h => new Dictionary<string, object?> { ["from"] = R3(h.From), ["speed"] = Math.Round(h.Speed, 1), ["to"] = R3(h.To) }).ToArray(),
    ["bases"] = bases.Select(b => new Dictionary<string, object?> { ["pos"] = R3(b.Pos), ["yaw"] = Math.Round(b.Yaw, 1), ["crouch"] = b.Crouch, ["stands"] = b.Stands }).ToArray(),
    ["path"] = path.Select(q => new[] { R(q[0]), R(q[1]), R(q[2]), Math.Round(q[3], 2) }).ToArray(),
    ["player"] = p.PlayerName, ["steamid"] = p.SteamID.ToString(CultureInfo.InvariantCulture), ["build"] = _build,
  };

  // ------------------------------------------------------------------ the trainer

  private void ToggleJumps(CCSPlayerController p, int number, bool boosts)
  {
    var s = State(p);
    if (s.Jump?.Boosts == boosts && number == 0) { StopJumps(p, s); return; }
    if (s.Route != null) { p.PrintToChat(Tag + "A /rec recording is running: \u0004/s\u0001 keeps it, \u0004/c\u0001 drops it."); return; }
    Fetch(() =>
    {
      if (!p.IsValid) return;
      var here = JumpsHere(boosts);
      if (here.Count == 0) { ListJumps(p, boosts); return; }
      if (number > here.Count || number < 0) { p.PrintToChat(Tag + $"There {(here.Count == 1 ? "is" : "are")} {here.Count} {Things(boosts, here.Count)} on this map: \u0004/{(boosts ? "boosts" : "jumps")}"); return; }
      if (s.Train != null) ToggleTraining(p, s.Train.Bangs, s.Train.Only);   // one trainer at a time
      // Their /boost bot becomes the trainer's: two would stand in the same place.
      if (boosts) foreach (var b in _placed.Values.Concat(_pendingBots).Where(b => b.BoostFor == p.SteamID)) (b.BoostFor, b.TrainFor, b.Lift) = (0, p.SteamID, false);
      s.Jump = new JumpTraining { Boosts = boosts, Index = Math.Max(0, number - 1), Map = Server.MapName, Team = p.Team };
      p.PrintToChat(Tag + $"{(boosts ? "Boost" : "Jump")} trainer on: make each one \u0004{Need}\u0001 times{(TrainMissResets ? " in a row" : "")}. You go back to the start after every try. \u0004/train reset\u0001 back to the start, \u0004/n\u0001 next one, \u0004/train\u0001 stops." + (boosts ? " A bot stands in for your teammate." : ""));
      p.PrintToChat(Tag + "Difficulty " + JumpShows(JumpMode(p, s.Jump)));
      SayJump(p, s.Jump);
      BackToStart(s.Jump, 0f);
    });
  }

  private void StopJumps(CCSPlayerController p, PlayerState s)
  {
    p.PrintToChat(Tag + (s.Jump?.Boosts == true ? "Boost trainer stopped." : "Jump trainer stopped."));
    s.Jump = null;
    EndStatus(p);
    CheckMapDone();
  }

  /// <summary>After a map change: a jump or boost trainee starts this map's first one, or waits for the next map when it has none.</summary>
  private void ResumeJumps(CCSPlayerController p, PlayerState s, JumpTraining t)
  {
    if (t.Map == Server.MapName) return;
    (t.Map, t.Index, t.Hits, t.Tries, t.Hints, t.Last, t.Knife) = (Server.MapName, 0, 0, 0, 0, "", false);
    var here = JumpsHere(t.Boosts);
    t.MapDone = here.Count == 0;
    if (t.MapDone) { t.DoneMaps.Add(Server.MapName); p.PrintToChat(Tag + $"No {Things(t.Boosts)} on {Server.MapName}."); return; }
    p.PrintToChat(Tag + $"{(t.Boosts ? "Boosts" : "Skill jumps")} on {Server.MapName}:");
    SayJump(p, t);
    BackToStart(t, 0.5f);
  }

  private void SayJump(CCSPlayerController p, JumpTraining t)
  {
    var here = JumpsHere(t.Boosts);
    if (t.Index >= here.Count) return;
    var j = here[t.Index];
    p.PrintToChat(Tag + $"{t.Index + 1}/{here.Count}: \u0004{JumpTitle(j)}\u0001" + (j.Hops.Count == 0 ? ": nothing to jump, this is the spot. \u0004/n\u0001 for the next one." : j.Crouch ? ", crouched at the end." : ""));
  }

  private void JumpReset(CCSPlayerController p)
  {
    if (State(p).Jump is { } t) BackToStart(t, 0f);
    else p.PrintToChat(Tag + "No jump or boost trainer is running: \u0004/train jumps\u0001 or \u0004/train boosts\u0001 starts one.");
  }

  private static string JumpShows(string mode) => $"\u0004{mode}\u0001: " + mode switch
  {
    "easy" => "follow the trail to the green circle.",
    "medium" => "the green circle is where you have to end up.",
    _ => "nothing is drawn. \u0004/hint\u0001 shows where it ends.",
  };

  /// <summary>It changes the playbook, so it is for admins who may record.</summary>
  private bool MaySave(CCSPlayerController p) => IsAdmin(p) && CanUse(p, "rec");

  /// <summary>/s: the last try that made it replaces the recording, also right after the trainer moved on. The manager keeps the old one.</summary>
  private void SaveTry(CCSPlayerController p)
  {
    var s = State(p);
    if (s.Made is not { } last || !MaySave(p)) return;
    var (j, m) = last;
    s.Made = null;   // a second /s must not replace the kept old one too
    var game = JumpGame(p, m.Start, m.Ang, m.Land, m.Hops, j.Bases.Select(b => (b.Pos, b.Yaw, b.Crouch, b.Stands)), m.Path, j.Crouch);
    var (steamId, title) = (p.SteamID, JumpTitle(j));
    Post("/api/trainer/jump", JsonSerializer.Serialize(new Dictionary<string, object?> { ["id"] = j.Id, ["game"] = game }), status => Server.NextFrame(() =>
    {
      if (Utilities.GetPlayerFromSteamId(steamId) is not { IsValid: true } who) return;
      if (status is < 200 or >= 300) { if (status != 404) State(who).Made ??= last; who.PrintToChat(Tag + (status == 404 ? $"{title} is not in the playbook any more." : "Could not reach CS2 Manager: the recording was not replaced.")); return; }
      State(who).Replaced = (j.Id, title);
      State(who).ReplacedBang = false;
      who.PrintToChat(Tag + $"\u0004{title}\u0001 now uses your last try. \u0004/undo\u0001 brings the old recording back.");
      Fetch(() => { if (who.IsValid && State(who).Jump is { } t && JumpsHere(t.Boosts).ElementAtOrDefault(t.Index)?.Id == j.Id) BackToStart(t, 0.1f); });
    }));
  }

  /// <summary>/undo: the recording and the one it replaced change places in the playbook (the manager's "Earlier recording").</summary>
  private void UndoTry(CCSPlayerController p)
  {
    if (!MaySave(p)) { p.PrintToChat(Tag + "Only admins who may record can change a recording."); return; }
    var s = State(p);
    var training = s.Jump is { } t ? JumpsHere(t.Boosts).ElementAtOrDefault(t.Index) : null;
    var bang = training == null ? TrainingBang(p) : null;
    var (id, title) = training != null ? (training.Id, JumpTitle(training)) : bang != null ? (bang.Id, Title(bang)) : s.Replaced ?? default;
    var lineup = bang != null || (training == null && s.ReplacedBang);
    if (id == null) { p.PrintToChat(Tag + "Nothing to undo: train a jump, boost or wallbang, or replace one with \u0004/s\u0001 first."); return; }
    var steamId = p.SteamID;
    Post(lineup ? "/api/trainer/lineup/swap" : "/api/trainer/jump/swap", JsonSerializer.Serialize(new Dictionary<string, object?> { ["id"] = id }), (status, body) => Server.NextFrame(() =>
    {
      if (Utilities.GetPlayerFromSteamId(steamId) is not { IsValid: true } who) return;
      if (status is < 200 or >= 300)
      {
        who.PrintToChat(Tag + status switch
        {
          409 => $"\u0004{title}\u0001 has no earlier recording to go back to.",
          404 => $"{title} is not in the playbook any more.",
          _ => "Could not reach CS2 Manager: nothing changed.",
        });
        return;
      }
      var earlier = body.Contains("\"earlier\":true");
      who.PrintToChat(Tag + $"\u0004{title}\u0001 uses the {(earlier ? "earlier" : "newer")} recording again. \u0004/undo\u0001 swaps back.");
      State(who).Replaced = (id, title);
      State(who).ReplacedBang = lineup;
      if (lineup) { Fetch(null); return; }
      Fetch(() => { if (who.IsValid && State(who).Jump is { } t2 && JumpsHere(t2.Boosts).ElementAtOrDefault(t2.Index)?.Id == id) BackToStart(t2, 0.1f); });
    }));
  }

  private void JumpHint(CCSPlayerController p, JumpTraining t)
  {
    if (JumpMode(p, t) == "easy") { p.PrintToChat(Tag + "That is everything there is: the trail and the green circle."); return; }
    t.Hints++;
    p.PrintToChat(Tag + (JumpMode(p, t) == "medium" ? "Hint: it ends in the green circle. \u0004/hint\u0001 again for the trail." : "Hint: follow the trail."));
  }

  private static void BackToStart(JumpTraining t, float delay) { t.Try = null; t.J = null; t.Placed = false; t.Look = false; t.BotsSince = 0; t.BackAt = Server.CurrentTime + delay; }

  private void NextJump(CCSPlayerController p, PlayerState s, JumpTraining t, string why)
  {
    var here = JumpsHere(t.Boosts);
    var done = t.Hits >= Need && t.Index < here.Count ? $"<br>{Html(JumpTitle(here[t.Index]))}<br>Made <font color='#9f9'>{t.Hits}</font>/{Need}" : "";
    t.Index++; t.Hits = 0; t.Tries = 0; t.Hints = 0; t.Last = ""; t.Knife = false;
    if (t.Index < here.Count) { p.PrintToChat(Tag + why); SayJump(p, t); BackToStart(t, JumpBackDelay); return; }
    // The map is done: the trainer moves on to the next map with some, like the lineup trainer (CheckMapDone).
    t.MapDone = true;
    t.DoneMaps.Add(Server.MapName);
    t.Last = done;
    p.PrintToChat(Tag + $"{why} That was the last {Things(t.Boosts, 1)} on {Server.MapName}.");
    p.PrintToCenterHtml($"<font color='#9f9'>Map done</font>" + done, 6);
    CheckMapDone();
  }

  /// <summary>"Go to in CS2" on a jump or boost: on its start, for a boost with the /boost bot in the teammate's place.</summary>
  private void GoToJump(CCSPlayerController p, SkillJump saved)
  {
    if (AlivePawn(p) is not { } pawn) return;
    var s = State(p);
    if (s.Jump != null) StopJumps(p, s);   // it would take them back to its own start
    var j = WithStart(saved);
    TeleportLooking(pawn, new Vector(j.Pos[0], j.Pos[1], j.Pos[2]), j.Ang[0], j.Ang[1]);
    p.ExecuteClientCommandFromServer("slot3");
    if (j.Bases.Count > 0)
    {
      var b = j.Bases[0];
      var onIt = Base.CrouchedUnder(j.Pos, b.Pos) != null;
      if (!PutBoostBot(p, b.Pos, b.Yaw, b.Crouch, b.Crouch || onIt, onIt)) return;   // got on a standing one: it stays standing
    }
    p.PrintToChat(Tag + $"\u0004{JumpTitle(j)}\u0001: you are on its start. \u0004{TrainCmd(j.Bases.Count > 0)}\u0001 trains this map's {Things(j.Bases.Count > 0)}.");
  }

  private static bool IsDucked(CCSPlayerPawn pawn)
  {
    try { return new CCSPlayer_MovementServices(pawn.MovementServices!.Handle).Ducked; } catch { return false; }
  }

  private static float[] Xyz(Vector v) => new[] { v.X, v.Y, v.Z };
  private static float[] Xyz(QAngle v) => new[] { v.X, v.Y, v.Z };

  /// <summary>Every tick, for players recording or training.</summary>
  private void JumpTick()
  {
    if (_hudTick % 32 == 0) SweepTrainBots();
    TrailTick();
    foreach (var (id, s) in _players)
    {
      if (s.Jump == null && s.Route?.Jump == null) continue;
      var p = Utilities.GetPlayerFromSteamId(id);
      var pawn = p?.PlayerPawn.Value;
      if (p == null || pawn is not { IsValid: true } || pawn.AbsOrigin == null || pawn.LifeState != (byte)LifeState_t.LIFE_ALIVE) continue;
      var (pos, vel, ang) = (Xyz(pawn.AbsOrigin), Xyz(pawn.AbsVelocity), Xyz(pawn.EyeAngles));
      var ground = ((PlayerFlags)pawn.Flags).HasFlag(PlayerFlags.FL_ONGROUND);
      var under = Resting(pawn) ? Under(p, pos) : null;
      ground |= under != null;
      var flying = pawn.MoveType == MoveType_t.MOVETYPE_NOCLIP;
      if (s.Route?.Jump is { } rec)
      {
        if (flying) s.Route.Jump = new JumpRecording(pos, ang, Server.CurrentTime); else rec.Feed(pos, vel, ang, ground, Server.CurrentTime, under);
        const PlayerButtons keys = PlayerButtons.Forward | PlayerButtons.Back | PlayerButtons.Moveleft | PlayerButtons.Moveright | PlayerButtons.Jump | PlayerButtons.Attack | PlayerButtons.Attack2 | PlayerButtons.Use;
        s.Route.Pose.Feed(IsDucked(pawn), (p.Buttons & PlayerButtons.Duck) != 0, (p.Buttons & keys) != 0, ground, Server.CurrentTime);
        continue;
      }
      var t = s.Jump!;
      if (t.MapDone || t.Map != Server.MapName || _changingMap) continue;   // waiting for the next map
      var here = JumpsHere(t.Boosts);
      if (t.Index >= here.Count) { (t.Index, t.Hits) = (Math.Max(0, here.Count - 1), 0); NextJump(p, s, t, ""); continue; }   // the playbook lost some
      var j = t.J ??= WithStart(here[t.Index]);
      if (t.Look) { if (_hudTick % 16 == 0) JumpStatus(p, t, j, here.Count); continue; }
      if (t.Try == null) { PlaceOnStart(p, pawn, s, t, j, pos); continue; }
      if (flying) { t.Try = new JumpTry(j.Pos, j.Land, Want(j), pos, ang, Server.CurrentTime, j.Crouch); continue; }
      var res = t.Try.Feed(pos, vel, ang, ground, Server.CurrentTime, j.Crouch && IsDucked(pawn));
      if (res != JumpTry.Result.Going) JumpResult(p, s, t, res);
      if (_hudTick % 16 == 0 && s.Jump == t) JumpStatus(p, t, j, here.Count);
    }
  }

  private static List<Hop> Want(SkillJump j) => j.Hops.Select(h => new Hop(h.From, h.Speed, h.To)).ToList();

  /// <summary>
  /// With a start put on the manager's map: from there, looking at the first take-off (or the bot), and on as recorded. A
  /// boost recorded from the head up gets the way onto the crouched bot, and a jump so it stands up, before that. The map
  /// gives no height, so the ground is looked up near the recorded start's.
  /// </summary>
  private static SkillJump WithStart(SkillJump j)
  {
    if (j.From is not { Length: >= 2 } f) return j;
    var up0 = j.Bases.Count > 0 && Base.CrouchedUnder(j.Pos, j.Bases[0].Pos) != null;
    var floor = up0 ? j.Bases[0].Pos[2] : j.Pos[2];
    float[]? at = null;
    foreach (var up in new[] { 20f, 72f, 140f, 260f }) if ((at = GroundAt(f[0], f[1], floor + up, up + 400)) != null) break;
    if (at == null) return j;
    if (!up0)
    {
      var to = j.Bases.Count > 0 ? j.Bases[0].Pos : j.Hops[0].From;
      if (JumpTrack.Flat(to, at) < 16 && j.Hops.Count > 0) to = j.Hops[0].To;   // starts at the take-off
      return new SkillJump
      {
        Id = j.Id, Name = j.Name, Land = j.Land, Crouch = j.Crouch, Pos = at, Hops = j.Hops, Bases = j.Bases,
        Path = Trail.From(at, j.Path, j.Hops.Count > 0 ? j.Hops[0].From : null),
        Ang = new[] { 0f, MathF.Atan2(to[1] - at[1], to[0] - at[0]) * 180 / MathF.PI, 0f },
      };
    }
    var b = j.Bases[0];
    float[] Head(float up) => new[] { b.Pos[0], b.Pos[1], b.Pos[2] + up };
    // Onto its head, and unless it stayed crouched in the recording, a jump there to have it stand up.
    var stands = b.Stands || !b.Crouch;
    var hops = new List<SkillHop> { new() { From = at, Speed = -1, To = Head(CrouchedHull) } };
    if (stands) hops.Add(new() { From = Head(CrouchedHull), Speed = -1, To = Head(StandingHull) });
    return new SkillJump
    {
      Id = j.Id, Name = j.Name, Land = j.Land, Crouch = j.Crouch, Pos = at,
      Ang = new[] { 0f, MathF.Atan2(b.Pos[1] - at[1], b.Pos[0] - at[0]) * 180 / MathF.PI, 0f },
      Hops = hops.Concat(j.Hops).ToList(),
      Path = hops.Select(h => h.To).Prepend(at).Concat(j.Path).ToList(),
      Bases = j.Bases.Skip(1).Prepend(new SkillBase { Pos = b.Pos, Yaw = b.Yaw, Crouch = true, Stands = stands }).ToList(),
    };
  }

  /// <summary>Back on the start, free to run at once: a W still held from the try before starts the next one.</summary>
  private void PlaceOnStart(CCSPlayerController p, CCSPlayerPawn pawn, PlayerState s, JumpTraining t, SkillJump j, float[] pos)
  {
    if (Server.CurrentTime < t.BackAt || !BotsReady(p, pawn, s, t, j)) return;
    var spot = new Vector(j.Pos[0], j.Pos[1], j.Pos[2]);
    if (!t.Placed)
    {
      t.Placed = true;
      TeleportLooking(pawn, spot, j.Ang[0], j.Ang[1]);
      if (!t.Knife) { t.Knife = true; Server.NextFrame(() => { if (p.IsValid) p.ExecuteClientCommandFromServer("slot3"); }); }
      return;
    }
    if (j.Hops.Count == 0) { t.Look = true; return; }
    t.Try = new JumpTry(j.Pos, j.Land, Want(j), pos, j.Ang, Server.CurrentTime, j.Crouch);
  }

  /// <summary>
  /// A boost's bots, one for each teammate in the recording: asked for, or moved over from the boost before. True once
  /// they all stand there and are solid.
  /// </summary>
  private bool BotsReady(CCSPlayerController p, CCSPlayerPawn pawn, PlayerState s, JumpTraining t, SkillJump j)
  {
    if (j.Bases.Count == 0 || t.Placed) return true;
    var now = Server.CurrentTime;
    if (t.BotsSince <= 0) t.BotsSince = now;
    var mine = _placed.Where(kv => kv.Value.TrainFor == p.SteamID).OrderBy(kv => kv.Key).ToList();
    var ready = true;
    for (var i = 0; i < j.Bases.Count; i++)
    {
      var want = j.Bases[i];
      if (i >= mine.Count)
      {
        ready = false;
        if (_pendingBots.Any(b => b.TrainFor == p.SteamID)) break;   // one at a time
        if (!AddBot(p, new Placed { Pos = want.Pos, Yaw = want.Yaw, Crouch = want.Crouch, Auto = want.Stands, Team = Enemy(p), TrainFor = p.SteamID, Follows = true })) { StopJumps(p, s); return false; }
        break;
      }
      var (id, spot) = mine[i];
      spot.Follows = true;
      var bot = Utilities.GetPlayerFromUserid(id);
      var there = bot is { IsValid: true } && AlivePawn(bot) != null;
      spot.Auto = want.Stands;
      // Back down for the next try: in place.
      if (there && want.Crouch && !spot.Crouch && spot.Pos.SequenceEqual(want.Pos)) Restance(id, spot, true);
      if (!spot.Pos.SequenceEqual(want.Pos) || spot.Crouch != want.Crouch || (!there && now >= spot.ReadyAt))
      {
        // Respawned rather than moved: not solid until nobody is inside it.
        spot.Pos = want.Pos; spot.Yaw = want.Yaw; spot.Crouch = want.Crouch; spot.Auto = want.Stands; spot.ReadyAt = now + 1f;
        if (bot is { IsValid: true }) RespawnLater(bot);
        ready = false;
      }
      else if (!there || now < spot.ReadyAt) ready = false;
      else if (_ghosts.Contains(id))
      {
        // Not solid while someone is inside it: lift the player out.
        ready = false;
        var o = pawn.AbsOrigin!;
        if (JumpTrack.Flat(Xyz(o), spot.Pos) < 40 && MathF.Abs(o.Z - spot.Pos[2]) < StandingHull) pawn.Teleport(new Vector(spot.Pos[0], spot.Pos[1], spot.Pos[2] + StandingHull + 30), null, new Vector(0, 0, 0));
      }
    }
    if (ready) { t.BotsSince = 0; return true; }
    if (now - t.BotsSince > BotWait)
    {
      _pendingBots.RemoveAll(b => b.TrainFor == p.SteamID);
      p.PrintToChat(Tag + "No bot could take your teammate's place (is the server full?).");
      StopJumps(p, s);
    }
    return false;
  }

  /// <summary>
  /// Kicks the trainer's bots nobody needs: training over, player gone, or fewer needed for this jump. One still
  /// joining is kicked once it is in.
  /// </summary>
  private void SweepTrainBots()
  {
    int Needed(ulong id)
    {
      if (!_players.TryGetValue(id, out var s) || Utilities.GetPlayerFromSteamId(id) is not { IsValid: true } p) return 0;
      if (s.Jump is { } t) return JumpsHere(t.Boosts).ElementAtOrDefault(t.Index) is { } j ? j.Bases.Count : 0;
      return TrainingBang(p) is { Target.Length: 3 } || TrainingFlashBot(p) != null ? 1 : 0;   // the wallbang trainer's target, a flash's bot
    }
    foreach (var g in _placed.Where(kv => kv.Value.TrainFor != 0).GroupBy(kv => kv.Value.TrainFor).ToList())
      foreach (var (id, _) in g.OrderBy(kv => kv.Key).Skip(Needed(g.Key)))
      {
        _placed.Remove(id);
        if (Utilities.GetPlayerFromUserid(id) is { IsValid: true, IsBot: true } b) Server.ExecuteCommand($"bot_kick \"{b.PlayerName}\"");   // also lowers bot_quota
      }
  }

  private void JumpResult(CCSPlayerController p, PlayerState s, JumpTraining t, JumpTry.Result res)
  {
    var tr = t.Try!;
    t.Tries++;
    if (res == JumpTry.Result.Hit)
    {
      t.Hits++;
      if (tr.Made is { } made && t.J is { } j && MaySave(p))
      {
        s.Made = (j, made); s.Landed = null;   // /s keeps the newest
        if (t.Hits == 1 && !t.SaveTold) { t.SaveTold = true; p.PrintToChat(Tag + "Better than the recording? \u0004/s\u0001 replaces it with the last try you made."); }
      }
      t.Last = $"<font color='#9f9'>Made it</font> (speed {tr.Speed:0})";
      if (t.Hits >= Need) { NextJump(p, s, t, $"\u0004Made it {t.Hits}/{Need}\u0001, {Things(t.Boosts, 1)} done."); return; }
      p.PrintToChat(Tag + $"\u0004Made it\u0001 {t.Hits}/{Need}");
    }
    else
    {
      if (TrainMissResets) t.Hits = 0;
      t.Last = "";   // being put back says enough
    }
    BackToStart(t, res == JumpTry.Result.Hit ? JumpBackDelay : 0.1f);
  }

  private void JumpStatus(CCSPlayerController p, JumpTraining t, SkillJump j, int count)
  {
    if (InWarmup()) return;
    p.PrintToCenterHtml($"<font color='#ffd840'>{(j.Bases.Count > 0 ? "Boost" : "Jump")}</font> {Html(j.Name)} <font color='#aaa'>{t.Index + 1}/{count}</font><br>"
      + (t.Look ? "<font color='#aaa'>This is the spot. /n: next</font>" : (t.Try?.NeedCrouch == true ? "There: now crouch<br>" : t.Try?.Walking == true ? "Up there: now to the spot<br>" : t.Last.Length > 0 ? t.Last + "<br>" : "") + $"Made <font color='#9f9'>{t.Hits}</font>/{Need} <font color='#aaa'>tries {t.Tries}</font>"), 4);
  }
}
