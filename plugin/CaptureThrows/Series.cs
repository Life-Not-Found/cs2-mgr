namespace CaptureThrows;

/// <summary>
/// The rules of a 1v1 series, without anything of the game: two players pick four maps (one, two, one, as Premier does
/// since September 2026), a draw decides the order, and the first to win two maps wins. The fourth map is spare: it is
/// only played when a map before it counted for nobody (it ended level, or did not load).
/// </summary>
public sealed class Series
{
  public sealed record PoolMap(string Map, string Title);
  public sealed record Picked(PoolMap Map, int By);

  public const int Maps = 4, Needed = 2;
  private static readonly int[] Turns = { 0, 1, 1, 0 };

  /// <summary>The two players; the first one picks first.</summary>
  public readonly ulong[] Ids;
  public readonly string[] Names;
  public readonly List<PoolMap> Pool;
  public readonly List<Picked> Picks = new();
  public readonly int[] Wins = new int[2];
  /// <summary>The picks in playing order, once drawn.</summary>
  public List<Picked> Order { get; private set; } = new();
  /// <summary>Which map of the order is on.</summary>
  public int At { get; private set; }

  public Series(ulong[] ids, string[] names, List<PoolMap> pool)
  {
    if (ids.Length != 2 || names.Length != 2 || pool.Count < Maps) throw new ArgumentException($"a series takes two players and {Maps} maps or more");
    (Ids, Names, Pool) = (ids, names, pool);
  }

  /// <summary>Whose pick it is, -1 when all four are picked.</summary>
  public int Turn => Picks.Count < Maps ? Turns[Picks.Count] : -1;

  public int Player(ulong id) => Array.IndexOf(Ids, id);

  public bool Taken(int map) => Picks.Any(p => p.Map == Pool[map]);

  /// <summary>The player whose turn it is picks map <paramref name="map"/> of the pool (from 0); false when it is not there to pick.</summary>
  public bool Pick(int map)
  {
    if (Turn < 0 || map < 0 || map >= Pool.Count || Taken(map)) return false;
    Picks.Add(new(Pool[map], Turn));
    return true;
  }

  /// <summary>A map nobody picked yet.</summary>
  public int AnyLeft(Random r)
  {
    var left = Enumerable.Range(0, Pool.Count).Where(i => !Taken(i)).ToList();
    return left[r.Next(left.Count)];
  }

  public void Draw(Random r)
  {
    var order = Picks.ToArray();
    r.Shuffle(order);
    Order = order.ToList();
    At = 0;
  }

  public Picked? Now => At < Order.Count ? Order[At] : null;

  /// <summary>Who starts as CT on this map: the player who did not pick it.</summary>
  public int StartsCt => 1 - (Now?.By ?? 1);

  public bool Over => Wins.Max() >= Needed || (Order.Count > 0 && At >= Order.Count);

  /// <summary>Who won the series, or leads it; -1 when level.</summary>
  public int Leader => Wins[0] == Wins[1] ? -1 : Wins[0] > Wins[1] ? 0 : 1;

  /// <summary>This map is done: won by player <paramref name="winner"/>, or -1 when it counts for nobody. True when that ends the series.</summary>
  public bool MapDone(int winner)
  {
    if (Over) return true;
    if (winner >= 0) Wins[winner]++;
    At++;
    return Over;
  }

  /// <summary>The other player gave up: the series is theirs.</summary>
  public void Forfeit(int loser) => Wins[1 - loser] = Math.Max(Needed, Wins[loser] + 1);
}
