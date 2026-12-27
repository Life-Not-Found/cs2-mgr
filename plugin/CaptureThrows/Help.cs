using CounterStrikeSharp.API.Modules.Commands;
using CounterStrikeSharp.API.Core;
using CounterStrikeSharp.API.Modules.Admin;
using CounterStrikeSharp.API.Modules.Cvars;
using CounterStrikeSharp.API.Modules.Utils;

namespace CaptureThrows;

/// <summary>
/// /menu: like a CLI's help. With no argument, every command this player may use here, one line each with what it
/// does. /menu &lt;group&gt; lists the group with usage; /menu &lt;command&gt; shows its usage, what it does and how to bind it.
/// Admins see which commands are theirs only in this gamemode, and the admin options (-f, /rcon).
/// </summary>
public partial class CaptureThrowsPlugin
{
  /// More: for everyone; SaverMore: only for admins who may record (/undo, /adjust, /flashbot, /s replacing a recording); AdminMore: only for
  /// full admins (-f).
  private record HelpCmd(string Group, string Name, string Args, string What, string More = "", string AdminMore = "", string Alias = "", string SaverMore = "");

  private static readonly HelpCmd[] HelpCmds =
  {
    new("General", "help", "[command]", "this list; /help <command>: how to use it and the commands that go with it", "While training it lists the trainer's commands; /help all lists every one.", Alias: "menu"),
    new("General", "s", "[name]", "stop and keep what you're doing", "Keeps your /rec recording or your last throw. Stops the lineup trainer.", Alias: "save", SaverMore: "Training jumps or boosts: the last try you made replaces the recording; /undo brings the old one back."),
    new("General", "undo", "", "back to the recording your /s replaced", "The jump, boost or wallbang you train, else the last one you replaced. Again: the newer one."),
    new("General", "c", "", "cancel what's running", "A round restart countdown, your map vote, your recording, the trainer.", Alias: "cancel"),
    new("Practice", "noclip", "", "fly through walls, on/off", "Keeps your speed when it turns off.", Alias: "nc"),
    new("Practice", "waypoint", "", "remember this spot", "One spot, until the map changes. /w takes you back to it."),
    new("Practice", "w", "", "back to your waypoint (sets one here if none)", "While a /rec runs it starts your try again: a skill jump or boost then starts at the waypoint."),
    new("Practice", "spawns", "[all]", "circles where a round can start you", "Press USE in a circle, or looking at one, to stand exactly on that spawn, facing its way: for lineups thrown right from spawn. all: every spawn point, also the ones used only when more players join. The same command again hides them."),
    new("Practice", "walls", "", "see players and bots through walls (on/off)", "They glow through walls, for you only."),
    new("Practice", "god", "", "take no damage, on/off"),
    new("Bots", "bot", "", "an enemy bot on your spot, with your weapon", "It stands there every round and does not shoot. If this gamemode lets you kill it, it comes back on the same spot. /kickbot all removes them."),
    new("Bots", "kickbot", "[all]", "kick the bot you aim at", "/kickbot all kicks every bot you placed.", Alias: "k"),
    new("Bots", "crouch", "[all]", "crouch or stand the bot you aim at", "/crouch all does every placed bot."),
    new("Bots", "boost", "[stand|crouch]", "a bot to stand on, where you look", "It crouches there. Get on its head and jump: it stands up under you. Look down: it is right under you. On its head, /boost again: it crouches or stands up. /boost stand: it stands and stays standing; /boost crouch: it stays crouched. /rec records what you do from there, /train boosts trains it."),
    new("Bots", "flashbot", "[off]", "a bot here that your flash must blind (flash trainer)", "While training a flash: /flashbot puts a bot where you stand, looking where you look (crouched if you are). From then on that flash counts when it blinds the bot long enough, wherever it pops; /flashbot off goes back to where it lands. Saved in the playbook."),
    new("Practice", "clear", "", "remove smokes and fires"),
    new("Practice", "rethrow", "", "throw your last grenade again", "Needs cheats on (the Practice gamemode)."),
    new("Practice", "shots", "", "show where your bullets hit (on/off)", "A box where each bullet hits, and lines where one goes through a wall. Only you see them."),
    new("Practice", "bomb", "a|b|off", "a planted bomb on site A or B that waits for /explode", "The middle of your screen shows the damage it would do where you stand (CS2's own numbers for this map, with the way you face and whether you crouch), the way the blast comes and what turning your back or crouching would take. Arrows on the floor show which way the blast goes there, coloured by its damage: red kills from full health, orange/yellow/green/blue need 76-100/51-75/26-50/25 or less health to live through, no arrow no damage. /bomb off removes the bomb."),
    new("Practice", "explode", "", "set the bomb off; your god mode is off for 5 s", "You take the blast's real damage and are told how much; everyone else keeps their god mode. Yours comes back after 5 seconds."),
    new("Practice", "last", "", "back to where you threw your last grenade"),
    new("Lineups", "rec", "[round [-f]] [name]", "record a lineup, route, boost, skill jump or wallbang; /s keeps it",
      "Throw, run-up included: a lineup (the last throw from a spot). Walk without throwing: a route. Walk far (1200 units) and throw: both. Stand still, jump on someone's head and go on from there: a boost, up to where you stand when you /s. Stand still, jump somewhere and stop there: a skill jump. Spray through a wall into a /bot behind it: a wallbang (the last spray from a spot; only the bullets that hit make it). Missed? Try again, the last try counts. Saved as the wrong one? /s jump or /s route changes it. /rec round starts it with the round (10 s restart, at once when you are alone; 3 s freeze). /c drops it.",
      "Admins: /rec round -f restarts at once."),
    new("Lineups", "name", "<name>", "rename the lineup you saved last"),
    new("Lineups", "lineups", "", "this map's lineups, numbered"),
    new("Lineups", "l", "<number>", "go to a lineup from /lineups (/l 3 or /l3)", "Puts you on the spot with the aim and the grenade in hand."),
    new("Lineups", "jumps", "", "this map's skill jumps, numbered"),
    new("Lineups", "boosts", "", "this map's boosts, numbered", "/train boosts trains them."),
    new("Trainer", "train", "[reset|easy|medium|hard|mode]", "the lineup trainer, every grenade (on/off)",
      "Land each grenade lineup a few times, then the next one, map after map. reset: back on the exact spot and aim. easy: on the spot, aimed. medium: on the spot. hard: near the spot, and it doesn't say how to throw. Lineups, wallbangs, jumps and boosts each keep their own difficulty: /train hard sets the one you are training, /train jumps hard that one, /train mode shows all four."),
    new("Trainer", "train smokes", "", "the lineup trainer, smokes only (on/off)", "Map after map, only maps with a smoke. Same difficulty as /train. /train lineups: every grenade again."),
    new("Trainer", "train flashes", "", "the lineup trainer, flashes only (on/off)", "Map after map, only maps with a flash. Same difficulty as /train. A flash with a bot (/flashbot) counts when it blinds the bot."),
    new("Trainer", "train mollies", "", "the lineup trainer, molotovs and incendiaries only (on/off)", "Map after map, only maps with one. Same difficulty as /train."),
    new("Trainer", "train he", "", "the lineup trainer, HE grenades only (on/off)", "Map after map, only maps with one. Same difficulty as /train.", Alias: "train grenades"),
    new("Trainer", "train wall", "", "the wallbang trainer (on/off)", "A bot stands where the hit one stood; kill it through the wall (the circle shows where the recorded hits went through). easy: on the spot, aimed, the circle, players through walls; medium: on the spot, the circle; hard: near the spot, nothing.", SaverMore: "/adjust changes the recording.", Alias: "train wallbangs"),
    new("Trainer", "train jumps", "[number]", "the skill jump trainer (on/off)", "This map's skill jumps (/train jumps 2 starts at the second), map after map. You go back to the start after every try. easy draws a trail to follow and a green circle where it ends, medium only the circle, hard nothing.", SaverMore: "/s: your last made try replaces the recording; /undo brings the old one back."),
    new("Trainer", "train boosts", "[number]", "the boost trainer (on/off)", "Like /train jumps, with a bot standing in for your teammate."),
    new("Trainer", "next", "", "trainer: the next one", "Skips this lineup, wallbang, jump or boost. /n votes no while a map vote runs.", Alias: "n"),
    new("Trainer", "adjust", "", "wallbang trainer: change the recording", "Walls on, nothing counts: stand where you like and spray the bot until you are happy, then /s keeps your last spray that hit it. /undo brings the old one back; /adjust again or /c stops."),
    new("Trainer", "hint", "", "trainer: help with this one", "Lineups: on hard how to throw it, then the spot, then the aim; on medium the aim. Jumps and boosts: on hard where it ends, then the trail; on medium the trail. Only for the one you are on."),
    new("Maps", "map", "[number|name|next] [-f]", "the maps; /map 2 or /map mirage starts a vote to change", "Everyone votes !yes or !no for 20 s. Alone on the server it changes at once.",
      "Admins: -f changes at once."),
    new("Maps", "round", "[-f]", "a round with normal times (3 s freeze, 1:55), to time things", "Everyone is told and it restarts in 10 s (anyone's /c stops the countdown); alone on the server, at once. When the time is up the next round is this gamemode's again (with Endless round on, back to it); /c ends it early if you started it.",
      "Admins: /c ends anyone's; -f starts it at once."),
    new("Versus", "ready", "[bot]", "versus: ready for a series", "1v1: the first two ready players play. 2v2 to 5v5 (a setting of the gamemode): join a side first, the players ready on it are your team. The teams pick the maps in turns (teammates vote: most votes win, a tie is drawn), by picture (A / D to look, USE to pick) or number (!3, !0 for a random one); best of 3: one, two, one. A draw decides the order and who starts as CT; the last one is spare. Best of 1, 3 or 5 is a setting of the gamemode. Everyone else watches. /ready again: not ready; while a series runs: its maps and the score. An admin's /c stops it. Someone who leaves is waited for, then the players vote: wait, play on or give up. In a tournament /ready is /join. /ready bot: bots take the empty places (alone, or an admin)."),
    new("Versus", "fill", "", "bots in your team's free places", "From 2v2 on, before the start: makes you ready and bots take the places nobody of your team has. They do not vote. A player who joins the team takes a bot's place. /fill again: without them. With \"Fill teams with bots\" on in the gamemode that happens by itself."),
    new("Versus", "skip", "[win|lose]", "skip a map or match against bots", "Admins. /skip win or /skip lose: this map counts as won or lost (for the players, when you only watch). While maps are still picked, the rest is drawn and the first map skipped. When two teams of bots play, /skip draws the winner of the match."),
    new("Versus", "join", "[team]", "tournament: sign up, or join a team", "1v1: that is all it takes. With teams: /join 2 or /join <part of its name> joins one, /team <name> makes one; without a team you get a free place at the start. It starts by itself once everyone on the server is in and the teams are full."),
    new("Versus", "team", "<name>", "tournament: make a team others can join", "You are its first player; the others type /join <name>. Not when the teams are drawn."),
    new("Versus", "leave", "", "tournament: take your sign-up back"),
    new("Versus", "bracket", "", "tournament: who plays now and next, who has a loss, who is out", "A team is out after its second loss. The whole bracket is on the manager's Server tab."),
    new("Versus", "start", "[bots]", "tournament: go on after a match was stopped", "Alone on the server: /start bots fills it with bots. While a match waits for players of the tournament who watch and still load the map (3 minutes at most): starts without them.",
      "Admins: starts it without waiting: everyone on a side plays, spectators who did not sign up stay out. bots: bots make it four teams."),
    new("Admin", "rcon", "<command>", "run a server command"),
  };

  private static readonly string[] HelpGroups = { "General", "Practice", "Bots", "Lineups", "Trainer", "Maps", "Versus", "Admin" };

  /// <summary>
  /// Whether a command is of use right now, for the lists (/menu, /menu all, a group); /menu &lt;command&gt; explains any.
  /// /next, /hint and /adjust are in the trainer's own /menu.
  /// </summary>
  private bool Applies(CCSPlayerController p, HelpCmd c)
  {
    var s = State(p);
    var training = s.Train != null || s.Jump != null;
    var lineups = LineupsHere();
    return c.Name switch
    {
      "next" or "hint" or "adjust" => false,
      "ready" => DraftOn && !TournamentOn,
      "fill" => DraftOn && TeamSize > 1 && _series == null && !TourRunning && !(TournamentOn && _tour?.RandomTeams == true),
      "skip" => _series != null && AgainstBots && _phase != Phase.Over,
      "join" or "leave" => TournamentOn && !TourRunning,
      "team" => TournamentOn && !TourRunning && TeamSize > 1 && _tour?.RandomTeams != true,
      "bracket" => TournamentOn,
      "start" => TournamentOn && (TourRunning ? _tourPaused : IsAdmin(p) || Humans().Count() == 1),
      "round" => _series == null,
      "explode" => OurBomb() is { HasExploded: false },
      "noclip" or "god" or "spawns" => !training,
      "walls" => !training || s.Train?.Bangs == true,
      "undo" => MaySave(p) && (s.Jump != null || s.Train?.Bangs == true || s.Replaced != null),
      "lineups" or "l" => lineups.Count > 0,
      "train smokes" or "train flashes" or "train mollies" or "train he" => lineups.Any(l => !IsBang(l) && l.Type == NadeOf(c.Name[6..])),
      "train wall" => lineups.Any(IsBang),
      "train jumps" or "jumps" => JumpsHere(false).Count > 0,
      "train boosts" or "boosts" => JumpsHere(true).Count > 0,
      _ => true,
    };
  }

  /// <summary>Commands that go together: /help &lt;command&gt; lists the others of every set it is in.</summary>
  private static readonly string[][] Related =
  {
    new[] { "bot", "kickbot", "crouch", "boost", "flashbot" },
    new[] { "rec", "s", "c", "name", "undo", "waypoint", "w" },
    new[] { "lineups", "l", "last", "rethrow", "clear" },
    new[] { "noclip", "waypoint", "w", "spawns", "walls", "god" },
    new[] { "train", "train smokes", "train flashes", "train mollies", "train he", "train wall", "train jumps", "train boosts", "next", "hint", "flashbot", "adjust", "undo" },
    new[] { "train wall", "adjust", "walls", "shots" },
    new[] { "train jumps", "train boosts", "jumps", "boosts", "boost", "waypoint", "w" },
    new[] { "map", "round" },
    new[] { "ready", "fill", "skip", "map", "c" },
    new[] { "join", "team", "fill", "leave", "bracket", "start", "skip", "c" },
    new[] { "bomb", "explode", "god" },
    new[] { "rec", "round" },
  };

  /// <summary>Commands this player can use right now: allowed for them in the gamemode, /rcon for full admins.</summary>
  private IEnumerable<HelpCmd> HelpFor(CCSPlayerController p) => HelpCmds.Where(c =>
    (c.Group == "Admin" ? IsRoot(p) : CanUse(p, c.Name))
    && (c.Name is not ("flashbot" or "undo" or "adjust") || MaySave(p))
    && (c.Name != "skip" || IsAdmin(p))
    && (c.Name != "rethrow" || ConVar.Find("sv_cheats")?.GetPrimitiveValue<bool>() == true));

  /// <summary>Admin parts of a command (the -f force) are left out for everyone else.</summary>
  private static string Use(HelpCmd c, bool admin)
  {
    var args = admin ? c.Args : System.Text.RegularExpressions.Regex.Replace(c.Args, @"\s*\[-f\]", "").Trim();
    return Names(c) + (args == "" ? "" : $" {ChatColors.Grey}{args}{ChatColors.Default}");
  }

  /// <summary>"/s, /save": the command and its other name.</summary>
  private static string Names(HelpCmd c) =>
    $"{ChatColors.Green}/{c.Name}{ChatColors.Default}" + (c.Alias == "" ? "" : $", {ChatColors.Green}/{c.Alias}{ChatColors.Default}");

  /// <summary>Shown to admins after commands that only admins may use in this gamemode.</summary>
  private string AdminTag(HelpCmd c) => c.Group != "Admin" && CmdLevel(c.Name) == 2 ? $" {ChatColors.Grey}(admins){ChatColors.Default}" : "";

  private string MoreFor(HelpCmd c, CCSPlayerController p) =>
    string.Join(" ", new[] { c.More, MaySave(p) ? c.SaverMore : "", IsRoot(p) ? c.AdminMore : "" }.Where(t => t != ""));

  /// <summary>Where /menu and /help answer: the console when typed there (css_help), else chat.</summary>
  private static Action<string> MenuOut(CCSPlayerController p, CommandInfo i) =>
    i.CallingContext == CommandCallingContext.Console ? t => p.PrintToConsole(Plain(t)) : p.PrintToChat;

  /// <summary>Chat colours (control characters) out, for the console.</summary>
  private static string Plain(string t) => System.Text.RegularExpressions.Regex.Replace(t, "[\x01-\x10]", "");

  private void Menu(CCSPlayerController p, string arg, Action<string> say)
  {
    var cmds = HelpFor(p).ToList();
    var admin = IsRoot(p);
    var a = arg.Trim().TrimStart('/').ToLowerInvariant();
    if (a.StartsWith("css_")) a = a[4..];

    if (a == "" && TrainingMenu(p, say)) return;
    if (a is "" or "all")
    {
      // Every command of use here, one line each with what it does, under its group's name.
      say(Tag + $"Commands  {ChatColors.Grey}/help <command>: how to use it and what goes with it{ChatColors.Default}");
      foreach (var g in HelpGroups)
      {
        var rows = cmds.Where(c => c.Group == g && Applies(p, c)).ToList();
        if (rows.Count == 0) continue;
        say($" {ChatColors.Gold}{g.ToUpperInvariant()}{ChatColors.Default}");
        foreach (var c in rows) say($"  {Names(c)}  {Extra(p, c)}{AdminTag(c)}");
      }
      if (cmds.Count == 0) say(" No commands in this gamemode.");
      return;
    }

    var group = HelpGroups.FirstOrDefault(g => g.ToLowerInvariant() == a || (a == "lineup" && g == "Lineups"));
    if (group != null)
    {
      var rows = cmds.Where(c => c.Group == group && Applies(p, c)).ToList();
      say(Tag + $"{ChatColors.Gold}{group.ToUpperInvariant()}{ChatColors.Default}");
      if (rows.Count == 0) say(" Switched off in this gamemode.");
      foreach (var c in rows) say($" {Use(c, admin)}  {Extra(p, c)}{AdminTag(c)}");
      return;
    }

    // Admin commands do not exist for everyone else, not even as "admins only".
    var cmd = HelpCmds.FirstOrDefault(c => (c.Name == a || c.Alias == a) && (c.Group != "Admin" || IsRoot(p)));
    if (cmd == null) { say(Tag + $"No command {ChatColors.Green}/{a}{ChatColors.Default}. {ChatColors.Green}/help{ChatColors.Default} lists them."); return; }
    if (!cmds.Contains(cmd))
    {
      say(Tag + $"{ChatColors.Green}/{cmd.Name}{ChatColors.Default} is not available here"
        + (cmd.Name == "rethrow" && CanUse(p, cmd.Name) ? " (needs cheats on)."
          : cmd.Name is "flashbot" or "undo" or "adjust" && CanUse(p, cmd.Name) ? ": for admins who record."
          : cmd.Name == "skip" ? ": for admins."
          : CmdLevel(cmd.Name) == 2 ? ": for admins in this gamemode." : ": switched off in this gamemode."));
      return;
    }
    say(Tag + $"{Use(cmd, admin)}  {Extra(p, cmd)}{AdminTag(cmd)}");
    var more = MoreFor(cmd, p);
    if (more != "") say($" {ChatColors.Grey}{more}{ChatColors.Default}");
    say($" {ChatColors.Grey}Key: bind <key> \"css_{cmd.Name}\"{ChatColors.Default}");
    var related = Related.Where(set => set.Contains(cmd.Name)).SelectMany(set => set).Where(n => n != cmd.Name).Distinct()
      .Select(n => cmds.FirstOrDefault(c => c.Name == n)).OfType<HelpCmd>().ToList();
    if (related.Count == 0) return;
    say($" {ChatColors.Gold}Goes with{ChatColors.Default}");
    foreach (var c in related) say($"  {Use(c, admin)}  {Extra(p, c)}{AdminTag(c)}");
  }

  /// <summary>While training, /menu only shows what is of use there; /menu all shows the rest. False when not training.</summary>
  private bool TrainingMenu(CCSPlayerController p, Action<string> say)
  {
    var s = State(p);
    if (s.Jump == null && s.Train == null || !CanUse(p, "train")) return false;
    var one = s.Jump != null ? Things(s.Jump.Boosts, 1) : s.Train?.Bangs == true ? "wallbang" : NadeName(s.Train?.Only);
    var mode = s.Jump == null ? ModeFor(p) : JumpMode(p, s.Jump);
    void Row(string cmd, string what) => say($" {ChatColors.Green}{cmd}{ChatColors.Default}  {what}");
    say(Tag + $"Training {(s.Jump != null ? Things(s.Jump.Boosts) : s.Train?.Bangs == true ? "wallbangs" : NadeName(s.Train?.Only, true))}  {ChatColors.Grey}/help all for every command{ChatColors.Default}");
    Row("/n, /next", $"next {one}");
    Row("/train reset", s.Jump == null ? "back on the spot and aim" : "back to the start");
    if (mode != "easy") Row("/hint", s.Jump == null ? "help with this lineup" : mode == "hard" ? "show where it ends" : "show the trail");
    Row("/train easy|medium|hard", $"difficulty (now {(s.Jump == null ? OwnMode(p) : OwnMode(p, s.Jump.Boosts ? Kind.Boosts : Kind.Jumps))})");
    if (s.Jump != null && MaySave(p)) Row("/s, /save", "your last made try replaces the recording");
    if (s.Train is { Bangs: false } t)
    {
      if (t.Only != null) Row("/train lineups", "every grenade again");
      var nades = new[] { "smokes", "flashes", "mollies", "he" }
        .Where(w => NadeOf(w) != t.Only && LineupsHere().Any(l => !IsBang(l) && l.Type == NadeOf(w))).ToList();
      if (nades.Count > 0) Row("/train " + string.Join("|", nades), t.Only == null ? "only one grenade" : "another grenade");
      var here = TrainList(t);
      if (MaySave(p) && !t.MapDone && t.Index < here.Count && here[t.Index].Type == "flash")
      {
        Row("/flashbot", here[t.Index].Target == null ? "a bot here that this flash must blind" : "move this flash's bot here");
        if (here[t.Index].Target != null) Row("/flashbot off", "no bot: it counts by where it lands");
      }
    }
    if (s.Train?.Bangs == true && MaySave(p)) Row("/adjust", "change this wallbang's recording");
    if ((s.Jump != null || s.Train?.Bangs == true) && MaySave(p)) Row("/undo", "back to the recording /s or /adjust replaced");
    if (s.Jump != null) Row(s.Jump.Boosts ? "/boosts" : "/jumps", $"this map's {Things(s.Jump.Boosts)}");
    else if (CanUse(p, "lineups")) Row("/lineups", "this map's lineups");
    Row("/c, /train", "stop the trainer");
    return true;
  }

  /// <summary>Is the trainer that /train ... starts the one running for this player?</summary>
  private bool TrainerOn(CCSPlayerController p, string cmd)
  {
    var s = State(p);
    var w = cmd.Split(' ', 2) is { Length: 2 } parts ? parts[1] : "";
    return w switch
    {
      "" => s.Train is { Bangs: false, Only: null },
      "wall" => s.Train?.Bangs == true,
      "jumps" => s.Jump is { Boosts: false },
      "boosts" => s.Jump?.Boosts == true,
      _ => s.Train is { Bangs: false } t && t.Only == NadeOf(w),
    };
  }

  /// <summary>A command's line, with its current state where it has one.</summary>
  private string Extra(CCSPlayerController p, HelpCmd c) => c.Name switch
  {
    "god" => $"{c.What} (now {(GodFor(p) ? "on" : "off")})",
    _ when c.Name.StartsWith("train") => c.What + (TrainerOn(p, c.Name) ? $" {ChatColors.Green}on{ChatColors.Default}" : ""),
    _ => c.What,
  };
}
