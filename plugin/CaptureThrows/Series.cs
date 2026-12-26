namespace CaptureThrows;

/// <summary>
/// The rules of a versus series, without anything of the game: two teams of one player or more pick the maps in turns (one, two, one for a best
/// of 3, as Premier does since September 2026), a draw decides the order, and the first to win more than half wins. One map
/// more is picked than can be needed, so both pick the same number (best of 1: 2 maps, of 3: 4, of 5: 6). The last is spare: only played when a map before it counted for nobody (it ended level, or did not load).
/// </summary>
public sealed class Series
{
  public sealed record PoolMap(string Map, string Title);
  public sealed record Picked(PoolMap Map, int By);

  /// <summary>1, 3 or 5.</summary>
  public readonly int BestOf;
  /// <summary>How many maps are picked, and how many wins decide it.</summary>
  public int Maps => MapsFor(BestOf);
  public int Needed => BestOf / 2 + 1;
  public static int MapsFor(int bestOf) => bestOf + 1;

  /// <summary>The two teams' players; the first team picks first.</summary>
  public readonly ulong[][] Teams;
  public readonly string[] Names;
  public readonly List<PoolMap> Pool;
  public readonly List<Picked> Picks = new();
  public readonly int[] Wins = new int[2];
  /// <summary>The picks in playing order, once drawn.</summary>
  public List<Picked> Order { get; private set; } = new();
  /// <summary>Which map of the order is on.</summary>
  public int At { get; private set; }

  public Series(ulong[][] teams, string[] names, List<PoolMap> pool, int bestOf)
  {
    if (teams.Length != 2 || teams.Any(t => t.Length == 0) || names.Length != 2 || bestOf is not (1 or 3 or 5) || pool.Count < MapsFor(bestOf)) throw new ArgumentException($"a series takes two teams, a best of 1, 3 or 5 and enough maps (best of {bestOf}, {pool.Count} maps)");
    (Teams, Names, Pool, BestOf) = (teams, names, pool, bestOf);
  }

  /// <summary>Whose pick it is, -1 when all are picked: 0, 1, 1, 0, 0, 1.</summary>
  public int Turn => Picks.Count >= Maps ? -1 : Picks.Count % 4 is 0 or 3 ? 0 : 1;

  /// <summary>The team this player is on, -1 for neither.</summary>
  public int Team(ulong id) => Array.FindIndex(Teams, t => t.Contains(id));

  /// <summary>What a team can pick besides the maps of the pool: any of those left.</summary>
  public int RandomChoice => Pool.Count;

  /// <summary>All maps were drawn, nobody picked.</summary>
  public bool Drawn { get; private set; }

  public bool Taken(int map) => map < Pool.Count && Picks.Any(p => p.Map == Pool[map]);

  /// <summary>The team whose turn it is picks map <paramref name="map"/> of the pool (from 0); false when it is not there to pick.</summary>
  public bool Pick(int map)
  {
    if (Turn < 0 || map < 0 || map >= Pool.Count || Taken(map)) return false;
    Picks.Add(new(Pool[map], Turn));
    return true;
  }

  /// <summary>The maps with the most votes of a team: more than one when it is tied, none without votes.</summary>
  public static List<int> Leading(IEnumerable<int> votes)
  {
    var counts = votes.GroupBy(v => v).Select(g => (Map: g.Key, Votes: g.Count())).ToList();
    return counts.Where(c => c.Votes == counts.Max(x => x.Votes)).Select(c => c.Map).ToList();
  }

  /// <summary>Everyone voted, or the votes still to come cannot change which map has the most.</summary>
  public static bool Decided(IReadOnlyCollection<int> votes, int voters)
  {
    if (votes.Count == 0 || votes.Count >= voters) return votes.Count > 0;
    var counts = votes.GroupBy(v => v).Select(g => g.Count()).OrderDescending().ToList();
    return counts[0] > counts.ElementAtOrDefault(1) + voters - votes.Count;
  }

  /// <summary>A map nobody picked yet.</summary>
  public int AnyLeft(Random r)
  {
    var left = Enumerable.Range(0, Pool.Count).Where(i => !Taken(i)).ToList();
    return left[r.Next(left.Count)];
  }

  /// <summary>Random maps: the picks are drawn as well.</summary>
  public void PickAll(Random r)
  {
    Drawn = true;
    while (Turn >= 0) Pick(AnyLeft(r));
  }

  public void Draw(Random r)
  {
    var order = Picks.ToArray();
    r.Shuffle(order);
    Order = order.ToList();
    _ct = order.Select(_ => r.Next(2)).ToArray();
    At = 0;
  }

  public Picked? Now => At < Order.Count ? Order[At] : null;

  private int[] _ct = Array.Empty<int>();

  /// <summary>Which team starts as CT on this map: drawn for each map.</summary>
  public int StartsCt => _ct.ElementAtOrDefault(At);

  public bool Over => Wins.Max() >= Needed || (Order.Count > 0 && At >= Order.Count);

  /// <summary>Who won the series, or leads it; -1 when level.</summary>
  public int Leader => Wins[0] == Wins[1] ? -1 : Wins[0] > Wins[1] ? 0 : 1;

  /// <summary>This map is done: won by team <paramref name="winner"/>, or -1 when it counts for nobody. True when that ends the series.</summary>
  public bool MapDone(int winner)
  {
    if (Over) return true;
    if (winner >= 0) Wins[winner]++;
    At++;
    return Over;
  }

  /// <summary>The other team gave up: the series is theirs.</summary>
  public void Forfeit(int loser) => Wins[1 - loser] = Math.Max(Needed, Wins[loser] + 1);
}
