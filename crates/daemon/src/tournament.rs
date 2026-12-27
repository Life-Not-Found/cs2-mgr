//! The tournament option of Versus: sign-ups, teams, and a bracket where a team is out after its second loss (winners'
//! bracket, losers' bracket, grand final). There is one server, so the matches are played one after another; the plugin
//! plays each as a versus series and reports the result. The state lives here (tournament.json), so it outlasts map
//! changes, a server restart and the manager itself. No game and no HTTP in this file: api.rs passes actions to `act`.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Fewer teams make no bracket, more take all day on one server.
pub const MIN_TEAMS: usize = 3;
pub const MAX_TEAMS: usize = 32;

/// From the running gamemode's map list, kept as they were when the tournament started.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub team_size: u32,
    pub best_of: u32,
    /// The grand final's best of.
    pub final_best_of: u32,
    /// The winners' bracket's team lost the grand final, its first loss: a second one decides.
    pub second_final: bool,
    /// The teams are drawn from everyone who entered.
    pub random_teams: bool,
    /// Bots take the free places of teams with players in them.
    #[serde(default)]
    pub fill_teams: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Player {
    pub steamid: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Team {
    pub name: String,
    pub players: Vec<Player>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    #[default]
    Signup,
    Running,
    Done,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    /// Team numbers (places in `teams`, which is also the seeding).
    pub winner: usize,
    pub loser: usize,
    /// Maps won: winner's, loser's.
    pub score: [u32; 2],
    #[serde(default)]
    pub why: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Tournament {
    pub state: State,
    pub settings: Option<Settings>,
    /// Entered, but in no team yet.
    pub solo: Vec<Player>,
    /// In seeding order: the first ones get the byes and meet as late as possible.
    pub teams: Vec<Team>,
    /// The seeding was set by hand (or drawn already): the start keeps it.
    pub seeded: bool,
    pub results: BTreeMap<String, Outcome>,
    /// The running match's maps so far, in the order of its teams.
    pub live: Option<(String, [u32; 2], String)>,
}

// ------------------------------------------------------------------ the bracket

#[derive(Clone, Copy, Debug, PartialEq)]
enum Slot {
    Seed(usize),
    Bye,
    Winner(usize),
    Loser(usize),
}

#[derive(Clone, Debug)]
struct Match {
    id: String,
    /// 'W', 'L' or 'F'
    side: char,
    round: usize,
    title: String,
    slots: [Slot; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Who {
    Open,
    Bye,
    Team(usize),
}

/// What a match looks like with the results so far.
#[derive(Clone, Debug)]
struct Shown {
    who: [Who; 2],
    winner: Option<usize>,
    /// Nobody plays it: a bye went through, or the second final was not needed.
    skipped: bool,
}

/// Which seed stands where in the first round of a bracket for `size` (a power of two): 1 meets the last, 1 and 2 only in the final.
fn places(size: usize) -> Vec<usize> {
    let mut v = vec![0];
    while v.len() < size {
        let n = v.len() * 2;
        v = v.into_iter().flat_map(|s| [s, n - 1 - s]).collect();
    }
    v
}

/// Every match in the order they are played; each one only needs matches before it.
fn bracket(n: usize, second_final: bool) -> Vec<Match> {
    let size = n.next_power_of_two().max(2);
    let rounds = size.trailing_zeros() as usize;
    let mut all: Vec<Match> = Vec::new();
    let add = |all: &mut Vec<Match>, side: char, round: usize, no: usize, title: String, slots: [Slot; 2]| {
        all.push(Match { id: if side == 'F' { format!("F{round}") } else { format!("{side}{round}-{}", no + 1) }, side, round, title, slots });
        all.len() - 1
    };
    let title = |side: &str, round: usize, last: usize| if round == last { format!("{side} final") } else { format!("{side} round {round}") };
    let seat = |s: usize| if s < n { Slot::Seed(s) } else { Slot::Bye };
    let first = places(size);
    let mut won: Vec<usize> = Vec::new(); // the winners' bracket's last round
    let mut low: Vec<usize> = Vec::new(); // the losers' bracket's last round
    let low_rounds = 2 * (rounds - 1);
    // One round of the winners', then what of the losers' can be played with its losers. The second winners' round comes
    // right after the first, so nobody who just lost has to play again at once. The winners' final waits for the losers'
    // round before it: winners' final, losers' final, grand final, one after another.
    for r in 1..=rounds {
        let before = won.clone();
        let among = |all: &mut Vec<Match>, low: &[usize]| -> Vec<usize> {
            // Round 2r-3: the losers' bracket among itself (in its first round the losers of the first winners' round).
            (0..low.len() / 2)
                .map(|k| {
                    let of = |i: usize| if r == 2 { Slot::Loser(low[i]) } else { Slot::Winner(low[i]) };
                    add(all, 'L', 2 * r - 3, k, title("Losers", 2 * r - 3, low_rounds), [of(2 * k), of(2 * k + 1)])
                })
                .collect()
        };
        let last = r > 1 && r == rounds;
        if last {
            low = among(&mut all, &low);
        }
        won = (0..size >> r)
            .map(|k| {
                let slots = if r == 1 { [seat(first[2 * k]), seat(first[2 * k + 1])] } else { [Slot::Winner(before[2 * k]), Slot::Winner(before[2 * k + 1])] };
                add(&mut all, 'W', r, k, title("Winners", r, rounds), slots)
            })
            .collect();
        if r == 1 {
            low = won.clone();
            continue;
        }
        if !last {
            low = among(&mut all, &low);
        }
        // Round 2r-2: against the losers of this winners' round, from the other end every second time, so that two who
        // just met do not meet again at once.
        low = (0..low.len())
            .map(|k| {
                let from = if r % 2 == 0 { low.len() - 1 - k } else { k };
                add(&mut all, 'L', 2 * r - 2, k, title("Losers", 2 * r - 2, low_rounds), [Slot::Winner(low[k]), Slot::Loser(won[from])])
            })
            .collect();
    }
    let below = if rounds == 1 { Slot::Loser(won[0]) } else { Slot::Winner(low[0]) };
    let f = add(&mut all, 'F', 1, 0, "Grand final".into(), [Slot::Winner(won[0]), below]);
    if second_final {
        add(&mut all, 'F', 2, 0, "Second final".into(), [Slot::Loser(f), Slot::Winner(f)]);
    }
    all
}

fn show(all: &[Match], results: &BTreeMap<String, Outcome>) -> Vec<Shown> {
    let mut out: Vec<Shown> = Vec::new();
    for m in all {
        let mut who = m.slots.map(|s| match s {
            Slot::Seed(t) => Who::Team(t),
            Slot::Bye => Who::Bye,
            Slot::Winner(i) | Slot::Loser(i) => {
                let from: &Shown = &out[i];
                let win = matches!(s, Slot::Winner(_));
                match (from.winner, from.who) {
                    (Some(w), _) => from.who[if win { w } else { 1 - w }],
                    (None, [Who::Bye, Who::Bye]) => Who::Bye,
                    _ => Who::Open,
                }
            }
        });
        // The second final is only played when the losers' bracket's team won the first.
        if m.id == "F2" {
            let f = out.last().expect("the grand final comes before the second");
            match f.winner {
                Some(1) => who = f.who,
                Some(_) => {
                    out.push(Shown { who, winner: None, skipped: true });
                    continue;
                }
                None => who = [Who::Open; 2],
            }
        }
        let bye = who.contains(&Who::Bye);
        let winner = match who {
            [Who::Bye, Who::Team(_)] => Some(1),
            [Who::Team(_), Who::Bye] => Some(0),
            [Who::Team(a), Who::Team(b)] => results.get(&m.id).and_then(|r| (r.winner == a).then_some(0).or((r.winner == b).then_some(1))),
            _ => None,
        };
        out.push(Shown { who, winner, skipped: bye });
    }
    out
}

// ------------------------------------------------------------------ sign-ups, start, results

fn clean(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control() && !"\"\\;".contains(*c)).take(max).collect::<String>().trim().to_string()
}

/// A bot number the plugin uses instead of a Steam ID.
pub fn is_bot(steamid: &str) -> bool {
    steamid.parse::<u64>().is_ok_and(|n| n <= 200)
}

fn bot(no: u64) -> Player {
    Player { steamid: no.to_string(), name: format!("Bot {no}") }
}

fn only_bots(players: &[Player]) -> bool {
    players.iter().all(|p| is_bot(&p.steamid))
}

fn random(n: usize) -> usize {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new().build_hasher().finish() as usize % n.max(1)
}

fn shuffle<T>(v: &mut [T]) {
    for i in (1..v.len()).rev() {
        v.swap(i, random(i + 1));
    }
}

impl Tournament {
    fn matches(&self) -> Vec<Match> {
        let second = self.settings.as_ref().is_some_and(|s| s.second_final);
        if self.state == State::Signup || self.teams.len() < 2 { vec![] } else { bracket(self.teams.len(), second) }
    }

    /// The next match to play, and the team that won it all.
    fn current(&self) -> (Option<(Match, [usize; 2])>, Option<usize>) {
        let all = self.matches();
        let shown = show(&all, &self.results);
        for (m, s) in all.iter().zip(&shown) {
            if let ([Who::Team(a), Who::Team(b)], None, false) = (s.who, s.winner, s.skipped) {
                return (Some((m.clone(), [a, b])), None);
            }
        }
        let last = shown.iter().rev().find(|s| !s.skipped).and_then(|s| match s.who[s.winner?] {
            Who::Team(t) => Some(t),
            _ => None,
        });
        (None, last)
    }

    fn everyone(&self) -> impl Iterator<Item = &Player> {
        self.teams.iter().flat_map(|t| &t.players).chain(&self.solo)
    }

    fn take_out(&mut self, steamid: &str) -> Option<Player> {
        let mut found = None;
        for list in self.teams.iter_mut().map(|t| &mut t.players).chain([&mut self.solo]) {
            if let Some(i) = list.iter().position(|p| p.steamid == steamid) {
                found = Some(list.remove(i));
                // The bots that filled their team go with its last player.
                if !is_bot(steamid) && only_bots(list) {
                    list.clear();
                }
            }
        }
        self.teams.retain(|t| !t.players.is_empty());
        found
    }

    fn free_name(&self, want: &str) -> String {
        let taken = |n: &str| self.teams.iter().any(|t| t.name.to_lowercase() == n.to_lowercase());
        (1..).map(|k| if k == 1 { want.to_string() } else { format!("{want} {k}") }).find(|n| !taken(n)).unwrap_or_default()
    }

    /// Everyone without a team gets one: free places first, then new teams called after their first player.
    fn fill(&mut self, size: usize) {
        let mut solo = std::mem::take(&mut self.solo);
        shuffle(&mut solo);
        for t in self.teams.iter_mut() {
            while t.players.len() < size && !solo.is_empty() && !only_bots(&t.players) {
                t.players.push(solo.pop().expect("checked"));
            }
        }
        while !solo.is_empty() {
            let players = solo.split_off(solo.len().saturating_sub(size));
            let name = if size == 1 { players[0].name.clone() } else { format!("{}'s team", players[0].name) };
            let name = self.free_name(&name);
            self.teams.push(Team { name, players });
        }
    }

    /// The highest bot number in use.
    fn last_bot(&self) -> u64 {
        self.everyone().filter_map(|p| p.steamid.parse::<u64>().ok()).filter(|n| *n <= 200).max().unwrap_or(0)
    }

    /// Bots in the free places of this team; how many.
    fn add_bots(&mut self, team: usize, size: usize) -> usize {
        let (mut no, had) = (self.last_bot(), self.teams[team].players.len());
        while self.teams[team].players.len() < size {
            no += 1;
            self.teams[team].players.push(bot(no));
        }
        size.saturating_sub(had)
    }

    /// All places taken once those without a team are spread out (or bots take the rest), and enough teams for a bracket.
    fn complete(&self, size: usize, bots: bool) -> bool {
        let free: usize = self.teams.iter().map(|t| size.saturating_sub(t.players.len())).sum();
        let more = self.solo.len().saturating_sub(free);
        (bots || (self.solo.len() >= free && more % size == 0)) && (MIN_TEAMS..=MAX_TEAMS).contains(&(self.teams.len() + more.div_ceil(size)))
    }

    /// One action from the game or the page; the answer is what to say about it. `now` is the running gamemode's settings.
    pub fn act(&mut self, b: &Value, now: &Settings) -> Result<String, String> {
        let text = |k: &str| b.get(k).and_then(Value::as_str).unwrap_or("");
        let what = text("do");
        let size = now.team_size.clamp(1, 5) as usize;
        let steamid = text("steamid").to_string();
        let name = match clean(text("name"), 32) {
            n if n.is_empty() => "A player".to_string(),
            n => n,
        };
        if matches!(what, "enter" | "team" | "leave" | "seed" | "shuffle" | "draw" | "rename" | "bots" | "fill" | "start") {
            if self.state == State::Running {
                return Err("The tournament is running already.".into());
            }
            // The first sign-up after a finished one starts a new one.
            if self.state == State::Done {
                if !matches!(what, "enter" | "team" | "bots" | "fill") {
                    return Err("This tournament is over: a new sign-up opens the next one.".into());
                }
                *self = Tournament::default();
            }
        }
        match what {
            // {steamid, name, team?: number or (part of) a name}
            "enter" => {
                if steamid.is_empty() || !steamid.chars().all(|c| c.is_ascii_digit()) {
                    return Err("no Steam ID".into());
                }
                let want = clean(text("team"), 32).to_lowercase();
                if want.is_empty() || size == 1 || now.random_teams {
                    if self.everyone().any(|p| p.steamid == steamid) {
                        return Err("You are in already.".into());
                    }
                    if self.everyone().count() >= MAX_TEAMS * size {
                        return Err("The tournament is full.".into());
                    }
                    let p = Player { steamid, name: name.clone() };
                    if size == 1 {
                        let team = self.free_name(&name);
                        self.teams.push(Team { name: team, players: vec![p] });
                    } else {
                        self.solo.push(p);
                    }
                    return Ok(format!("{name} is in."));
                }
                let by_no = want.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).filter(|i| *i < self.teams.len());
                let fits: Vec<usize> = (0..self.teams.len()).filter(|i| self.teams[*i].name.to_lowercase().contains(&want)).collect();
                let exact = self.teams.iter().position(|t| t.name.to_lowercase() == want);
                let i = match by_no.or(exact).or((fits.len() == 1).then(|| fits[0])) {
                    Some(i) => i,
                    None if fits.is_empty() => return Err(format!("No team called {want}: /join lists them, /team {want} makes it.")),
                    None => return Err(format!("Which one: {}?", fits.iter().map(|i| self.teams[*i].name.as_str()).collect::<Vec<_>>().join(", "))),
                };
                let team = self.teams[i].name.clone();
                if self.teams[i].players.iter().any(|p| p.steamid == steamid) {
                    return Err(format!("You are in {team} already."));
                }
                // A bot that only fills the team makes room.
                let fills = if only_bots(&self.teams[i].players) { None } else { self.teams[i].players.iter().rposition(|p| is_bot(&p.steamid)) };
                if self.teams[i].players.len() >= size && fills.is_none() {
                    return Err(format!("{team} is full."));
                }
                self.take_out(&steamid);
                match self.teams.iter_mut().find(|t| t.name == team) {
                    Some(t) => {
                        if let Some(k) = fills.filter(|_| t.players.len() >= size) {
                            t.players.remove(k);
                        }
                        t.players.push(Player { steamid, name: name.clone() })
                    }
                    None => return Err("That team is gone.".into()),
                }
                Ok(format!("{name} joins {team}."))
            }
            // {steamid, name, team: the new team's name}
            "team" => {
                if size == 1 {
                    return Err("It is 1v1: /join is all it takes.".into());
                }
                if now.random_teams {
                    return Err("The teams are drawn here: /join is all it takes.".into());
                }
                if steamid.is_empty() {
                    return Err("no Steam ID".into());
                }
                let team = match clean(text("team"), 24) {
                    t if t.is_empty() => format!("{name}'s team"),
                    t => t,
                };
                if self.teams.iter().any(|t| t.name.to_lowercase() == team.to_lowercase()) {
                    return Err(format!("There is a team {team} already: /join {team}"));
                }
                if self.teams.len() >= MAX_TEAMS {
                    return Err("There are enough teams.".into());
                }
                self.take_out(&steamid);
                self.teams.push(Team { name: team.clone(), players: vec![Player { steamid, name: name.clone() }] });
                Ok(format!("{name} makes the team {team}."))
            }
            // {steamid, name}: bots in the free places of their team, or those out again; without a team they get one
            "fill" => {
                if size == 1 {
                    return Err("It is 1v1: there is no place to fill.".into());
                }
                if now.random_teams {
                    return Err("The teams are drawn here, there is no team to fill yet.".into());
                }
                if steamid.is_empty() {
                    return Err("no Steam ID".into());
                }
                let i = match self.teams.iter().position(|t| t.players.iter().any(|p| p.steamid == steamid)) {
                    Some(i) => i,
                    None if self.teams.len() >= MAX_TEAMS => return Err("There are enough teams.".into()),
                    None => {
                        self.take_out(&steamid);
                        let team = self.free_name(&format!("{name}'s team"));
                        self.teams.push(Team { name: team, players: vec![Player { steamid, name }] });
                        self.teams.len() - 1
                    }
                };
                let team = self.teams[i].name.clone();
                if self.teams[i].players.iter().any(|p| is_bot(&p.steamid)) {
                    self.teams[i].players.retain(|p| !is_bot(&p.steamid));
                    return Ok(format!("{team} plays without bots again."));
                }
                match self.add_bots(i, size) {
                    0 => Err(format!("{team} is full.")),
                    1 => Ok(format!("A bot takes the free place in {team}.")),
                    n => Ok(format!("Bots take the {n} free places in {team}.")),
                }
            }
            "leave" => self.take_out(&steamid).map(|p| format!("{} is out.", p.name)).ok_or_else(|| "Not signed up.".into()),
            "rename" => {
                let i = b.get("team").and_then(Value::as_u64).map(|n| n as usize).filter(|i| *i < self.teams.len()).ok_or("no such team")?;
                let n = clean(text("name"), 24);
                if n.is_empty() || self.teams.iter().enumerate().any(|(k, t)| k != i && t.name.to_lowercase() == n.to_lowercase()) {
                    return Err("Every team needs a name of its own.".into());
                }
                self.teams[i].name = n;
                Ok("Renamed.".into())
            }
            // {order: every team's number once}
            "seed" => {
                let order: Vec<usize> = b.get("order").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).map(|n| n as usize).collect()).unwrap_or_default();
                let mut sorted = order.clone();
                sorted.sort_unstable();
                if sorted != (0..self.teams.len()).collect::<Vec<_>>() {
                    return Err("The teams changed meanwhile, try again.".into());
                }
                self.teams = order.iter().map(|i| self.teams[*i].clone()).collect();
                self.seeded = true;
                Ok("Seeding saved.".into())
            }
            "shuffle" => {
                shuffle(&mut self.teams);
                self.seeded = true;
                Ok("Seeding drawn.".into())
            }
            // The teams now instead of at the start, so that they can be seeded.
            "draw" => {
                self.fill(size);
                Ok("Teams drawn.".into())
            }
            // {count}: teams of bots up to this many teams, to try it out
            "bots" => {
                let want = b.get("count").and_then(Value::as_u64).unwrap_or(4).clamp(MIN_TEAMS as u64, 8) as usize;
                self.fill(size);
                let mut no = self.last_bot();
                while self.teams.len() < want {
                    let players = (0..size).map(|_| { no += 1; bot(no) }).collect();
                    let team = self.free_name(if size == 1 { "Bot" } else { "Bots" });
                    self.teams.push(Team { name: team, players });
                }
                Ok("Bots fill the bracket.".into())
            }
            // {force?, players?: [{steamid, name}]}: forced, everyone the plugin names (those on a side) is in as well.
            "start" => {
                let force = b.get("force").and_then(Value::as_bool).unwrap_or(false);
                if !force && !self.complete(size, now.fill_teams) {
                    return Err("Not everyone has a full team yet.".into());
                }
                let mut next = Tournament { solo: self.solo.clone(), teams: self.teams.clone(), ..Default::default() };
                for p in b.get("players").and_then(Value::as_array).into_iter().flatten().filter(|_| force) {
                    let (id, n) = (p["steamid"].as_str().unwrap_or(""), clean(p["name"].as_str().unwrap_or(""), 32));
                    if !id.is_empty() && !next.everyone().any(|q| q.steamid == id) {
                        next.solo.push(Player { steamid: id.into(), name: if n.is_empty() { "A player".into() } else { n } });
                    }
                }
                next.fill(size);
                if now.fill_teams {
                    for i in 0..next.teams.len() {
                        next.add_bots(i, size);
                    }
                }
                if next.teams.len() < MIN_TEAMS {
                    return Err(format!("A tournament needs at least {MIN_TEAMS} teams, there {}.", if next.teams.len() == 1 { "is 1".into() } else { format!("are {}", next.teams.len()) }));
                }
                if next.teams.len() > MAX_TEAMS {
                    return Err(format!("At most {MAX_TEAMS} teams."));
                }
                if !self.seeded {
                    shuffle(&mut next.teams);
                }
                next.state = State::Running;
                next.settings = Some(now.clone());
                let n = next.teams.len();
                *self = next;
                Ok(format!("The tournament starts with {n} teams."))
            }
            // {match, maps: [a, b], map}: how the running match stands
            "live" => {
                let (Some((m, _)), _) = self.current() else { return Err("No match is due.".into()) };
                if m.id != text("match") {
                    return Err("That is not the match being played.".into());
                }
                self.live = Some((m.id, maps_of(b.get("maps")), clean(text("map"), 60)));
                Ok(String::new())
            }
            // {match, winner: 0|1 (its place in the match), maps?: [a, b], why?}
            "result" => {
                if self.state == State::Signup {
                    return Err("No tournament is running.".into());
                }
                let all = self.matches();
                let shown = show(&all, &self.results);
                let at = all.iter().position(|m| m.id == text("match")).ok_or("no such match")?;
                let [Who::Team(x), Who::Team(y)] = shown[at].who else { return Err("The teams of that match are not known yet.".into()) };
                let w = b.get("winner").and_then(Value::as_u64).filter(|w| *w < 2).ok_or("winner is 0 or 1")? as usize;
                let (winner, loser) = if w == 0 { (x, y) } else { (y, x) };
                // A correction must not pull the ground from under a match that is already played.
                if shown[at].winner.is_some_and(|had| had != w) {
                    let later = all.iter().enumerate().any(|(i, m)| i > at && self.results.contains_key(&m.id) && follows(&all, i, at));
                    if later {
                        return Err("A later match was already played with that result.".into());
                    }
                }
                let maps = maps_of(b.get("maps"));
                self.results.insert(all[at].id.clone(), Outcome { winner, loser, score: [maps[w], maps[1 - w]], why: clean(text("why"), 80) });
                self.live = None;
                let (next, champion) = self.current();
                self.state = if next.is_none() { State::Done } else { State::Running };
                let line = format!("{} beats {} ({}).", self.teams[winner].name, self.teams[loser].name, all[at].title);
                Ok(match champion.filter(|_| next.is_none()) {
                    Some(c) => format!("{line} {} wins the tournament!", self.teams[c].name),
                    None => line,
                })
            }
            // Drops it all: back to sign-ups.
            "end" => {
                *self = Tournament::default();
                Ok("The tournament is over; sign-ups are open again.".into())
            }
            _ => Err(format!("unknown action {what:?}")),
        }
    }

    /// Everything the page and the plugin show. `now`: the running gamemode's settings, None when it has no tournament.
    pub fn view(&self, now: Option<&Settings>) -> Value {
        let settings = if self.state == State::Signup { now } else { self.settings.as_ref().or(now) };
        let size = settings.map_or(1, |s| s.team_size.clamp(1, 5) as usize);
        let all = self.matches();
        let shown = show(&all, &self.results);
        let (current, champion) = self.current();
        let numbers = numbers(&all, &shown);
        let matches: Vec<Value> = all
            .iter()
            .zip(&shown)
            .enumerate()
            .map(|(i, (m, s))| {
                let side = |k: usize| match s.who[k] {
                    Who::Team(t) => json!({ "team": t }),
                    Who::Bye => json!({ "bye": true }),
                    Who::Open => match m.slots[k] {
                        _ if m.id == "F2" => json!({ "from": "if needed" }),
                        Slot::Winner(j) => json!({ "from": format!("Winner of {}", label(&all, &numbers, j)) }),
                        Slot::Loser(j) => json!({ "from": format!("Loser of {}", label(&all, &numbers, j)) }),
                        _ => json!({}),
                    },
                };
                let r = self.results.get(&m.id).filter(|_| s.winner.is_some());
                let score = r.map(|r| if s.who[0] == Who::Team(r.winner) { r.score } else { [r.score[1], r.score[0]] });
                json!({ "id": m.id, "no": numbers[i], "side": m.side.to_string(), "round": m.round, "title": m.title, "slots": [side(0), side(1)], "winner": s.winner, "skipped": s.skipped, "maps": score, "why": r.map(|r| r.why.as_str()).unwrap_or("") })
            })
            .collect();
        let losses = |t: usize| self.results.values().filter(|r| r.loser == t).count();
        let teams: Vec<Value> = self.teams.iter().enumerate().map(|(i, t)| json!({ "name": t.name, "players": t.players, "losses": losses(i) })).collect();
        // Whoever plays after the current match, when that is known already.
        let then = current.as_ref().and_then(|(m, _)| {
            all.iter().zip(&shown).filter(|(x, s)| x.id != m.id && s.winner.is_none() && !s.skipped).find_map(|(x, s)| match s.who {
                [Who::Team(a), Who::Team(b)] => Some(json!({ "title": x.title, "teams": [a, b] })),
                _ => None,
            })
        });
        let next = current.as_ref().map(|(m, t)| {
            let s = settings.expect("a running tournament has settings");
            json!({ "id": m.id, "title": m.title, "teams": t, "bestOf": if m.side == 'F' { s.final_best_of } else { s.best_of } })
        });
        json!({
            "on": now.is_some(),
            "state": self.state,
            "settings": settings,
            "teams": teams,
            "solo": self.solo,
            "seeded": self.seeded,
            "complete": self.state == State::Signup && self.complete(size, settings.is_some_and(|s| s.fill_teams)),
            "matches": matches,
            "current": next,
            "then": then,
            "live": self.live.as_ref().map(|(m, maps, map)| json!({ "match": m, "maps": maps, "map": map })),
            "champion": champion.filter(|_| self.state == State::Done),
        })
    }
}

fn maps_of(v: Option<&Value>) -> [u32; 2] {
    let at = |i: usize| v.and_then(|v| v.get(i)).and_then(Value::as_u64).unwrap_or(0).min(9) as u32;
    [at(0), at(1)]
}

/// The matches that are really played, numbered; 0 for the others.
fn numbers(all: &[Match], shown: &[Shown]) -> Vec<usize> {
    let mut n = 0;
    all.iter().zip(shown).map(|(_, s)| if s.skipped { 0 } else { n += 1; n }).collect()
}

/// "match 3", or for one nobody plays where its team comes from does not matter: it is known already.
fn label(all: &[Match], numbers: &[usize], i: usize) -> String {
    if numbers[i] > 0 { format!("match {}", numbers[i]) } else { all[i].title.to_lowercase() }
}

/// Match `i` needs, directly or not, the result of match `of`.
fn follows(all: &[Match], i: usize, of: usize) -> bool {
    all[i].slots.iter().any(|s| matches!(s, Slot::Winner(j) | Slot::Loser(j) if *j == of || (*j > of && follows(all, *j, of))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(team_size: u32, second_final: bool) -> Settings {
        Settings { team_size, best_of: 1, final_best_of: 3, second_final, random_teams: false, fill_teams: false }
    }

    fn enter(t: &mut Tournament, s: &Settings, n: std::ops::Range<u64>) {
        for k in n {
            t.act(&json!({ "do": "enter", "steamid": (1000 + k).to_string(), "name": format!("P{k}") }), s).unwrap();
        }
    }

    #[test]
    fn seeds_meet_late() {
        assert_eq!(places(8), [0, 7, 3, 4, 1, 6, 2, 5]);
        for size in [2, 4, 8, 16, 32] {
            let mut p = places(size);
            assert!(p.chunks(2).all(|c| c[0] + c[1] == size - 1));
            p.sort_unstable();
            assert_eq!(p, (0..size).collect::<Vec<_>>());
        }
    }

    /// The finals come one after another: winners', losers', grand.
    #[test]
    fn finals_last() {
        for n in MIN_TEAMS..=MAX_TEAMS {
            let all = bracket(n, false);
            let end: Vec<&str> = all[all.len() - 3..].iter().map(|m| m.title.as_str()).collect();
            assert_eq!(end, ["Winners final", "Losers final", "Grand final"], "{n} teams");
            for (i, m) in all.iter().enumerate() {
                assert!(m.slots.iter().all(|s| !matches!(s, Slot::Winner(j) | Slot::Loser(j) if *j >= i)), "{n} teams, {}: needs a later match", m.id);
            }
        }
        let ids: Vec<String> = bracket(4, false).into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["W1-1", "W1-2", "L1-1", "W2-1", "L2-1", "F1"]);
    }

    /// Every size, every way the final can go: two losses and out, everyone else plays on.
    #[test]
    fn two_losses_and_out() {
        for n in MIN_TEAMS..=MAX_TEAMS {
            for second in [false, true] {
                for try_ in 0..8 {
                    let s = set(1, second);
                    let mut t = Tournament::default();
                    enter(&mut t, &s, 0..n as u64);
                    t.act(&json!({ "do": "start" }), &s).unwrap();
                    let (mut losses, mut played, mut met) = (vec![0; n], 0, Vec::new());
                    while let (Some((m, [a, b])), _) = t.current() {
                        assert!(losses[a] < 2 && losses[b] < 2 && a != b, "{n} teams, {}: someone who is out plays", m.id);
                        assert!(m.side != 'W' || losses[a] + losses[b] == 0, "{}: a loss in the winners' bracket", m.id);
                        assert!(m.side != 'L' || (losses[a], losses[b]) == (1, 1), "{}", m.id);
                        if met.last() == Some(&(a.min(b), a.max(b))) {
                            assert!(m.id == "F2" || m.side == 'F' || n < 5, "{n} teams, {}: the same two again at once", m.id);
                        }
                        met.push((a.min(b), a.max(b)));
                        let w = if m.side == 'F' { (try_ >> (m.round - 1)) & 1 } else { random(2) };
                        losses[if w == 0 { b } else { a }] += 1;
                        t.act(&json!({ "do": "result", "match": m.id, "winner": w, "maps": [2, 1] }), &s).unwrap();
                        played += 1;
                    }
                    assert_eq!(t.state, State::Done);
                    let c = t.current().1.unwrap();
                    assert!(losses[c] < 2 && (0..n).filter(|i| *i != c).all(|i| losses[i] == 2 || (!second && t.results["F1"].loser == i)), "{n} teams: {losses:?}, champion {c}");
                    assert!(played == 2 * n - 2 || (second && played == 2 * n - 1), "{n} teams: {played} matches");
                }
            }
        }
    }

    #[test]
    fn sign_ups() {
        let s = set(2, false);
        let mut t = Tournament::default();
        t.act(&json!({ "do": "team", "steamid": "1001", "name": "Ann", "team": "Red \"x\"" }), &s).unwrap();
        assert_eq!(t.teams[0].name, "Red x", "nothing that could end a console line");
        t.act(&json!({ "do": "enter", "steamid": "1002", "name": "Bob", "team": "red" }), &s).unwrap();
        assert!(t.act(&json!({ "do": "enter", "steamid": "1003", "name": "Cy", "team": "1" }), &s).unwrap_err().contains("full"));
        assert!(t.act(&json!({ "do": "enter", "steamid": "1003", "name": "Cy", "team": "blue" }), &s).unwrap_err().contains("/team blue"));
        enter(&mut t, &s, 3..6);
        assert!(!t.complete(2, false) && t.act(&json!({ "do": "start" }), &s).is_err(), "5 players are no teams of 2");
        assert!(t.act(&json!({ "do": "enter", "steamid": "1003", "name": "Cy" }), &s).unwrap_err().contains("already"));
        enter(&mut t, &s, 6..7);
        assert!(t.complete(2, false), "two in Red, four who take what is left");
        assert_eq!(t.view(Some(&s))["complete"], true);
        t.act(&json!({ "do": "draw" }), &s).unwrap();
        assert!(t.teams.len() == 3 && t.solo.is_empty() && t.teams.iter().all(|x| x.players.len() == 2));
        let last = t.teams[2].name.clone();
        assert!(t.act(&json!({ "do": "seed", "order": [2, 0] }), &s).is_err());
        t.act(&json!({ "do": "seed", "order": [2, 0, 1] }), &s).unwrap();
        t.act(&json!({ "do": "start" }), &s).unwrap();
        assert_eq!((t.teams[0].name.as_str(), t.state), (last.as_str(), State::Running), "the seeding by hand stays");
        assert!(t.act(&json!({ "do": "enter", "steamid": "1009", "name": "Late" }), &s).unwrap_err().contains("running"));
        // Leaving takes an empty team along; two are too few.
        let mut t = Tournament::default();
        enter(&mut t, &set(1, false), 0..3);
        t.act(&json!({ "do": "leave", "steamid": "1001" }), &set(1, false)).unwrap();
        assert!(t.teams.len() == 2 && t.act(&json!({ "do": "start", "force": true }), &set(1, false)).unwrap_err().contains("at least 3"));
    }

    #[test]
    fn a_forced_start_takes_who_is_on_a_side() {
        let s = set(2, false);
        let mut t = Tournament::default();
        enter(&mut t, &s, 0..2);
        let more = json!([{ "steamid": "1001", "name": "P1" }, { "steamid": "2001", "name": "X" }, { "steamid": "2002", "name": "Y" }, { "steamid": "2003", "name": "Z" }]);
        assert!(t.act(&json!({ "do": "start", "force": true }), &s).is_err() && t.solo.len() == 2, "a refused start changes nothing");
        t.act(&json!({ "do": "start", "force": true, "players": more }), &s).unwrap();
        let mut sizes: Vec<usize> = t.teams.iter().map(|x| x.players.len()).collect();
        sizes.sort_unstable();
        assert_eq!(sizes, [1, 2, 2], "5 players, one team is a player short");
    }

    #[test]
    fn results_and_corrections() {
        let s = set(1, true);
        let mut t = Tournament::default();
        enter(&mut t, &s, 0..5);
        t.act(&json!({ "do": "seed", "order": [0, 1, 2, 3, 4] }), &s).unwrap();
        t.act(&json!({ "do": "start" }), &s).unwrap();
        let v = t.view(None);
        // 5 teams: the first three seeds have a bye, 4 meets 5.
        assert_eq!((v["current"]["id"].as_str(), v["current"]["teams"].clone(), v["current"]["bestOf"].as_u64()), (Some("W1-2"), json!([3, 4]), Some(1)));
        assert_eq!(v["matches"].as_array().unwrap().iter().filter(|m| m["skipped"] == true && m["side"] == "W").count(), 3);
        t.act(&json!({ "do": "live", "match": "W1-2", "maps": [0, 1], "map": "Dust II" }), &s).unwrap();
        assert_eq!(t.view(None)["live"]["map"], "Dust II");
        assert!(t.act(&json!({ "do": "live", "match": "F1" }), &s).is_err() && t.act(&json!({ "do": "result", "match": "F1", "winner": 0 }), &s).is_err());
        t.act(&json!({ "do": "result", "match": "W1-2", "winner": 1, "maps": [0, 1] }), &s).unwrap();
        assert_eq!(t.view(None)["matches"][1]["maps"], json!([0, 1]), "in the order of the match's teams");
        // Nothing was played on it yet: it can be put right.
        t.act(&json!({ "do": "result", "match": "W1-2", "winner": 0 }), &s).unwrap();
        assert_eq!(t.view(None)["current"]["teams"], json!([0, 3]));
        t.act(&json!({ "do": "result", "match": "W2-1", "winner": 0 }), &s).unwrap();
        assert!(t.act(&json!({ "do": "result", "match": "W1-2", "winner": 1 }), &s).unwrap_err().contains("later match"));
        // Saved and read again it is the same.
        let back: Tournament = serde_json::from_slice(&serde_json::to_vec(&t).unwrap()).unwrap();
        assert_eq!(back.view(None), t.view(None));
        while let (Some((m, _)), _) = t.current() {
            t.act(&json!({ "do": "result", "match": m.id, "winner": 0 }), &s).unwrap();
        }
        assert_eq!((t.state, t.view(None)["champion"].clone()), (State::Done, json!(0)));
        assert_eq!(t.view(None)["matches"].as_array().unwrap().last().unwrap()["skipped"], true, "no second final when the first decided it");
        // The next sign-up opens a new one.
        enter(&mut t, &s, 9..10);
        assert!(t.state == State::Signup && t.teams.len() == 1 && t.results.is_empty());
    }

    #[test]
    fn bots_fill_it() {
        let s = set(2, false);
        let mut t = Tournament::default();
        enter(&mut t, &s, 0..1);
        t.act(&json!({ "do": "bots" }), &s).unwrap();
        assert_eq!(t.teams.len(), 4);
        let mut ids: Vec<&str> = t.everyone().map(|p| p.steamid.as_str()).filter(|i| is_bot(i)).collect();
        ids.dedup();
        assert_eq!(ids.len(), 6, "everyone has a number of their own");
        assert!(!is_bot("76561198000000000"));
    }

    #[test]
    fn fill_puts_bots_in_free_places() {
        let s = set(3, false);
        let mut t = Tournament::default();
        let fill = json!({ "do": "fill", "steamid": "1001", "name": "Ann" });
        assert!(t.act(&fill, &set(1, false)).unwrap_err().contains("1v1"));
        assert_eq!(t.act(&fill, &s).unwrap(), "Bots take the 2 free places in Ann's team.");
        assert_eq!((t.teams.len(), t.teams[0].players.len()), (1, 3));
        // A player who joins takes a bot's place, the last player takes the bots along.
        t.act(&json!({ "do": "enter", "steamid": "1002", "name": "Bob", "team": "1" }), &s).unwrap();
        assert_eq!(t.teams[0].players.iter().map(|p| is_bot(&p.steamid)).collect::<Vec<_>>(), [false, true, false]);
        t.act(&fill, &s).unwrap();
        assert_eq!(t.teams[0].players.len(), 2, "again: without them");
        t.act(&fill, &s).unwrap();
        t.act(&json!({ "do": "leave", "steamid": "1001" }), &s).unwrap();
        assert_eq!(t.teams[0].players.len(), 2);
        t.act(&json!({ "do": "leave", "steamid": "1002" }), &s).unwrap();
        assert!(t.teams.is_empty());
        // The setting: a start with short teams is fine, bots make them whole.
        let s = Settings { fill_teams: true, ..set(2, false) };
        let mut t = Tournament::default();
        enter(&mut t, &s, 0..4);
        assert!(!t.complete(2, true), "two teams are too few");
        enter(&mut t, &s, 4..5);
        assert!(!t.complete(2, false) && t.view(Some(&s))["complete"] == true);
        t.act(&json!({ "do": "start" }), &s).unwrap();
        assert!(t.teams.len() == 3 && t.teams.iter().all(|x| x.players.len() == 2));
        assert_eq!(t.everyone().filter(|p| is_bot(&p.steamid)).count(), 1);
    }
}
