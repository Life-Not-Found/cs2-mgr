namespace CaptureThrows;

/// <summary>One jump: where the feet left the ground, how fast, and where they came down.</summary>
internal sealed record Hop(float[] From, float Speed, float[] To);

/// <summary>
/// Someone the player stood on: a teammate (or a bot) giving a boost. Id tells them apart. Crouch is how they were when
/// the player got on, Stands that they stood up from there with the player on their head.
/// </summary>
internal sealed record Base(int Id, float[] Pos, float Yaw, bool Crouch, float Speed, bool Stands = false)
{
  /// <summary>Feet this far above someone's feet are on their head: 54 crouched, 72 standing.</summary>
  public static bool? CrouchedUnder(float[] feet, float[] other)
  {
    var up = feet[2] - other[2];
    if (MathF.Abs(feet[0] - other[0]) > 34 || MathF.Abs(feet[1] - other[1]) > 34 || up is < 46 or > 80) return null;
    return up < 63;
  }
}

/// <summary>
/// Follows a player through a run-up and one or more jumps, fed once a tick. No game types here, so it can be tested
/// without a server. The start is the last spot they stood still on before the first jump, for a boost one that is not
/// right at the teammate: getting on them is part of it (unless the recording began up there).
/// </summary>
internal sealed class JumpTrack
{
  private const float StillSpeed = 5f, PathSeconds = 0.06f;
  /// <summary>Shorter than this off the ground is a stair or a bump, not a jump.</summary>
  public const float MinAir = 0.2f;
  private const int MaxPoints = 900;
  /// <summary>A boost starts at least this far from the teammate if they came from there: lining up at their feet is not the start.</summary>
  private const float RunUpToBase = 150f;
  private readonly List<(float[] Pos, float[] Ang, float At, bool Still)> _before = new();   // all of it, also from before Start

  public float[] Start, Ang;
  public readonly List<float[]> Path = new();   // x, y, z, seconds since the start
  public readonly List<Hop> Hops = new();
  public readonly List<Base> Bases = new();     // who they stood on, in order
  /// <summary>One of them went up: walking off a ledge is a hop too, but not a jump.</summary>
  public bool Jumped { get; private set; }
  /// <summary>Who they stand on now.</summary>
  public Base? Under { get; private set; }
  public bool Air { get; private set; }
  public float[] From { get; private set; }     // last (or current) take-off
  public float Speed { get; private set; }
  public float PeakZ { get; private set; }
  public float StillFor { get; private set; }
  private readonly bool _fixed;   // Start is a waypoint: standing still elsewhere before the jump does not move it
  private float[] _last;
  private float _startAt, _lastAt, _airAt;

  public JumpTrack(float[] pos, float[] ang, float now, bool waypoint = false)
  {
    _fixed = waypoint;
    Start = From = _last = pos; Ang = ang; _startAt = _lastAt = now; PeakZ = pos[2];
    Path.Add(new[] { pos[0], pos[1], pos[2], 0f });
  }

  /// <summary>Returns the jump that ended this tick, if one did.</summary>
  public Hop? Feed(float[] pos, float[] vel, float[] ang, bool onGround, float now, Base? under = null)
  {
    Hop? hop = null;
    if (onGround) Under = under;
    var speed = MathF.Sqrt(vel[0] * vel[0] + vel[1] * vel[1]);
    if (onGround && speed < StillSpeed) StillFor += now - _lastAt; else StillFor = 0;
    if (!Air && !onGround) { Air = true; From = _last; Speed = speed; PeakZ = pos[2]; _airAt = now; if (Under != null) StoodOn(Under); Under = null; }
    else if (Air && !onGround) PeakZ = MathF.Max(PeakZ, pos[2]);
    else if (Air) { Air = false; if (now - _airAt >= MinAir) { Hops.Add(hop = new Hop(From, Speed, pos)); Jumped |= PeakZ > From[2] + 8; if (under != null) StoodOn(under); } }
    if (Hops.Count == 0 && !Air && StillFor > 0 && (!_fixed || Flat(pos, Start) < 4))
    {
      Bases.Clear();
      if (Under != null) Bases.Add(Under);
      if (!_fixed) Start = pos;
      Ang = ang; _startAt = now;
      Path.Clear(); Path.Add(new[] { Start[0], Start[1], Start[2], 0f });
    }
    else if (Path.Count < MaxPoints && (hop != null || now - _startAt - Path[^1][3] >= PathSeconds)) Path.Add(new[] { pos[0], pos[1], pos[2], now - _startAt });
    if (Bases.Count == 0 || Hops.Count == 0 || hop != null)
      if (_before.Count == 0 || hop != null || now - _before[^1].At >= PathSeconds || (StillFor > 0 && !_before[^1].Still)) _before.Add((pos, ang, now, onGround && StillFor > 0));
    if (_before.Count > MaxPoints) _before.RemoveAt(0);
    if (hop != null && under != null && Bases.Count == 1 && !_fixed) StartFurtherBack(Bases[0]);
    _last = pos; _lastAt = now;
    return hop;
  }

  /// <summary>Just got on the first teammate: a start right beside them moves back to where they came from.</summary>
  private void StartFurtherBack(Base b)
  {
    float Off(float[] p) => Flat(p, b.Pos);
    if (Off(Start) >= RunUpToBase || Base.CrouchedUnder(Start, b.Pos) != null) return;
    var i = _before.FindLastIndex(q => q.At < _startAt && q.Still && Off(q.Pos) >= RunUpToBase);
    if (i < 0)   // did not stop out there: where they turned around
    {
      for (var k = 0; k < _before.Count && _before[k].At < _startAt; k++) if (i < 0 || Off(_before[k].Pos) >= Off(_before[i].Pos)) i = k;
      if (i < 0 || Off(_before[i].Pos) < Off(Start) + 30) return;
    }
    (Start, Ang, _startAt) = (_before[i].Pos, _before[i].Ang, _before[i].At);
    Path.Clear();
    foreach (var q in _before.Skip(i)) Path.Add(new[] { q.Pos[0], q.Pos[1], q.Pos[2], q.At - _startAt });
  }

  /// <summary>Where they stood at the last contact counts: a teammate may stand up or shuffle before the jump.</summary>
  private void StoodOn(Base b)
  {
    var i = Bases.FindIndex(x => x.Id == b.Id);
    if (i < 0) Bases.Add(b); else Bases[i] = b with { Crouch = Bases[i].Crouch, Stands = Bases[i].Stands || Bases[i].Crouch && !b.Crouch };
  }

  /// <summary>How far they went over the ground.</summary>
  public float Length() { var d = 0f; for (var i = 1; i < Path.Count; i++) d += Flat(Path[i - 1], Path[i]); return d; }

  /// <summary>
  /// /rec, moved and jumped without throwing: a skill jump when it ended near where the last jump came down and none of it was
  /// further than JumpMax, else a route with a hop in it. path is all that was recorded, failed tries too.
  /// </summary>
  public bool LooksLikeJump(IReadOnlyList<float[]> path) =>
    Jumped && Length() <= JumpMax && path.All(q => Flat(q, Start) <= JumpMax) && Flat(path[^1], Hops[^1].To) <= JumpEnd;
  /// <summary>8 s of running. The longest known one, Ancient mid from red room to the jump up cat, is about 1300.</summary>
  public const float JumpMax = 2000f;
  /// <summary>A few steps on after the landing are fine: 1.6 s of running.</summary>
  private const float JumpEnd = 400f;

  /// <summary>Where they are now, up there: a teammate may have stood up since the player got on.</summary>
  public float[] Settle() { if (Under != null) StoodOn(Under); return _last; }

  /// <summary>
  /// Where it ends: a boost where they stood at the end, also when they walked on from the last landing (to the far side of
  /// a box, say); a jump where it came down.
  /// </summary>
  public float[] End()
  {
    if (Hops.Count == 0 || Under != null) return Settle();
    return Bases.Count > 0 && !Air && Flat(_last, Hops[^1].To) > WalkedOn ? _last : Hops[^1].To;
  }
  /// <summary>The path up to where it ends: not what came after, nor the standing about.</summary>
  public List<float[]> PathTo(float[] land)
  {
    bool At(float[] q) => Flat(q, land) < 1 && MathF.Abs(q[2] - land[2]) < 1;
    var end = Path.FindLastIndex(At);
    while (end > 1 && At(Path[end - 1])) end--;
    return end > 0 ? Path.Take(end + 1).ToList() : Path;
  }

  /// <summary>Further than this from the last landing is a walk that belongs to the boost.</summary>
  public const float WalkedOn = 24f;

  /// <summary>Walking on after a boost was done.</summary>
  public void Walk(float[] pos, float now)
  {
    if (Path.Count < MaxPoints && now - _startAt - Path[^1][3] >= PathSeconds && Flat(pos, Path[^1]) > 1) Path.Add(new[] { pos[0], pos[1], pos[2], now - _startAt });
    _last = pos;
  }

  public static float Flat(float[] a, float[] b) => MathF.Sqrt((a[0] - b[0]) * (a[0] - b[0]) + (a[1] - b[1]) * (a[1] - b[1]));
}

/// <summary>
/// The jump side of a /rec: keeps the last run-up that had a jump in it. Standing still for a second ends a try, so failed ones are
/// replaced by the next and nobody has to restart the recording.
/// </summary>
internal sealed class JumpRecording
{
  private const float TryEnds = 1f;
  private JumpTrack _now;
  private JumpTrack? _done, _boosted;
  private JumpTrack? _walking;   // the boost just done, while they walk on from it

  public JumpRecording(float[] pos, float[] ang, float now, bool waypoint = false) { _now = new JumpTrack(pos, ang, now, waypoint); }

  /// <summary>The try before the last /w, when it was a jump: it counts until there is another one.</summary>
  public JumpTrack? Kept { get; private set; }

  /// <summary>/w: a new try from the waypoint. path is what was recorded since the last one.</summary>
  public void Restart(float[] pos, float[] ang, float now, IReadOnlyList<float[]> path)
  {
    if (_now.Hops.Count > 0 && !_now.Air) { _done = _now; if (_now.Bases.Count > 0) _boosted = _now; }
    if (_done != null && path.Count > 0 && _done.LooksLikeJump(path)) Kept = _done;
    _now = new JumpTrack(pos, ang, now, true); _walking = null;
  }

  /// <summary>The last try: null while nothing was jumped yet.</summary>
  public JumpTrack? Best => _now.Hops.Count > 0 ? _now : _done;
  public bool Air => _now.Air;
  /// <summary>The last try with someone's head in it, also when they hopped on alone after it.</summary>
  public JumpTrack? Boost => _now.Under != null || (_now.Bases.Count > 0 && _now.Hops.Count > 0) ? _now : _boosted;
  public void Feed(float[] pos, float[] vel, float[] ang, bool onGround, float now, Base? under = null)
  {
    _now.Feed(pos, vel, ang, onGround, now, under);
    if (_now.Hops.Count > 0 || under != null) _walking = null;   // the next try, or they got down
    else if (!_now.Air) _walking?.Walk(pos, now);
    if (_now.Hops.Count > 0 && _now.StillFor >= TryEnds && _now.Under == null) { _done = _now; if (_now.Bases.Count > 0) _boosted = _walking = _now; _now = new JumpTrack(pos, ang, now); }
  }
}

/// <summary>
/// Whether a recording ends crouched. Opening the chat to type /s lets go of every key, so the player stands up first:
/// crouched on the ground until all keys went at once, and none since, still counts.
/// </summary>
internal sealed class EndPose
{
  /// <summary>Shorter than this is only the end of a crouch jump; longer after standing up than Typing was meant.</summary>
  private const float Held = 0.5f, Typing = 8f;
  private float _down = -1, _last, _up = -1;

  /// <summary>keys: any movement, jump or attack key but crouch.</summary>
  public void Feed(bool ducked, bool duckKey, bool keys, bool onGround, float now)
  {
    if (!onGround) _down = _up = -1;
    else if (ducked) { if (_down < 0) _down = now; _last = now; _up = -1; }
    else if (_down >= 0) { _up = _last - _down >= Held ? now : -1; _down = -1; }
    if (_up >= 0 && (keys || duckKey)) _up = -1;
  }

  public bool Crouched(float now) => (_down >= 0 && now - _down >= Held) || (_up >= 0 && now - _up <= Typing);
}

/// <summary>A try that made it, to replace the recording with (/s).</summary>
internal sealed record MadeTry(float[] Start, float[] Ang, float[] Land, List<Hop> Hops, List<float[]> Path);

/// <summary>One try at a recorded jump: feed it every tick until it says Hit or Miss.</summary>
internal sealed class JumpTry
{
  public enum Result { Going, Hit, Miss }

  // How far from the recorded landing still counts as "up there", and how long they have to stay on.
  private const float NearFlat = 100f, NearHeight = 20f, StayOn = 0.15f, StartFlat = 64f, FallBelow = 48f, SpotFlat = 40f;

  private readonly float[] _start, _land, _spot;   // _land: the last jump's landing; _spot: where it ends, further on when _walk
  private readonly bool _walk, _crouch;
  private readonly IReadOnlyList<Hop> _want;
  private readonly float _low;
  private readonly JumpTrack _t;
  private float? _landedAt;
  private bool _step;         // got to a step on the way

  /// <summary>Made the last jump; what is left is the walk to the spot.</summary>
  public bool Walking { get; private set; }
  /// <summary>After a hit: what they did. Null when they did not start on the start (noclip).</summary>
  public MadeTry? Made { get; private set; }
  /// <summary>At the end, but standing where the recording crouches.</summary>
  public bool NeedCrouch { get; private set; }
  /// <summary>Speed of the last take-off, 0 before the first.</summary>
  public float Speed { get; private set; }

  public JumpTry(float[] start, float[] land, IReadOnlyList<Hop> want, float[] pos, float[] ang, float now, bool crouch = false)
  {
    _crouch = crouch; _start = start; _want = want; _spot = land;
    _walk = want.Count > 0 && JumpTrack.Flat(land, want[^1].To) > JumpTrack.WalkedOn;
    _land = _walk ? want[^1].To : land;
    _low = want.SelectMany(h => new[] { h.From[2], h.To[2] }).Append(start[2]).Min() - FallBelow;
    _t = new JumpTrack(pos, ang, now, true);
  }

  private static bool Near(float[] a, float[] b, float flat = NearFlat) => JumpTrack.Flat(a, b) <= flat && MathF.Abs(a[2] - b[2]) <= NearHeight;

  private static float Far(float[] a, float[] b) => JumpTrack.Flat(a, b) + MathF.Abs(a[2] - b[2]);

  public Result Feed(float[] pos, float[] vel, float[] ang, bool onGround, float now, bool ducked = false)
  {
    var hop = _t.Feed(pos, vel, ang, onGround, now);
    if (_t.Air)
    {
      Speed = _t.Speed; _landedAt = null;
      if (pos[2] < _low) return Result.Miss;
    }
    if (hop != null)
    {
      // The recorded landing this one is closest to: a ledge may be about as high as the head next to it.
      var at0 = -1;
      for (var i = 0; i < _want.Count; i++) if (Near(hop.To, _want[i].To) && (at0 < 0 || Far(hop.To, _want[i].To) < Far(hop.To, _want[at0].To))) at0 = i;
      if (Near(hop.To, _land) && (at0 < 0 || at0 == _want.Count - 1)) { if (_walk) Walking = true; else _landedAt = now; }
      else if (Walking && Near(hop.To, _spot, SpotFlat)) { }   // hopped the last bit
      else if (Walking && at0 < 0) return Result.Miss;   // came down before the spot
      else if (at0 >= 0) _step = true;
      else if (!_step && Near(hop.To, _start, StartFlat)) _t.Hops.Clear();   // hopping about before the run
      else return Result.Miss;
    }
    if (Walking) { if (onGround && Near(pos, _spot, SpotFlat)) _landedAt ??= now; else _landedAt = null; }
    var there = _landedAt is { } at && Near(pos, _walk ? _spot : _land) && now - at >= StayOn;
    NeedCrouch = there && _crouch && !ducked;
    if (there && !NeedCrouch)
    {
      var land = _walk || _t.Hops.Count == 0 ? pos : _t.Hops[^1].To;
      if (JumpTrack.Flat(_t.Start, _start) < 8 && _t.Hops.Count > 0) Made = new MadeTry(_t.Start, _t.Ang, land, _t.Hops.ToList(), _t.PathTo(land));
      return Result.Hit;
    }
    return Result.Going;
  }
}

/// <summary>The recorded path as lines to draw. No game types here either.</summary>
internal static class Trail
{
  /// <summary>The path in at most this many lines, bends kept: within 3 units of it, or more when it is a long one.</summary>
  public static List<float[]> Simplify(IReadOnlyList<float[]> path, int most)
  {
    for (var off = 3f; ; off *= 1.5f)
    {
      var keep = new bool[path.Count];
      if (path.Count > 0) keep[0] = keep[^1] = true;
      var todo = new Stack<(int, int)>();
      todo.Push((0, path.Count - 1));
      while (todo.Count > 0)
      {
        var (a, b) = todo.Pop();
        var (far, at) = (off, -1);
        for (var i = a + 1; i < b; i++) if (Off(path[i], path[a], path[b]) is var d && d > far) (far, at) = (d, i);
        if (at < 0) continue;
        keep[at] = true; todo.Push((a, at)); todo.Push((at, b));
      }
      var r = path.Where((_, i) => keep[i]).ToList();
      if (r.Count <= most + 1) return r;
    }
  }

  /// <summary>How far a point is from the line between two others.</summary>
  private static float Off(float[] p, float[] a, float[] b)
  {
    var (len, dot) = (0f, 0f);
    for (var i = 0; i < 3; i++) { len += (b[i] - a[i]) * (b[i] - a[i]); dot += (p[i] - a[i]) * (b[i] - a[i]); }
    var k = len <= 0 ? 0 : Math.Clamp(dot / len, 0, 1);
    var d = 0f;
    for (var i = 0; i < 3; i++) { var x = p[i] - a[i] - k * (b[i] - a[i]); d += x * x; }
    return MathF.Sqrt(d);
  }

  /// <summary>From another start: straight to the closest point of the run-up (before the take-off), then along the path.</summary>
  public static List<float[]> From(float[] start, IReadOnlyList<float[]> path, float[]? takeOff)
  {
    int Closest(float[] to, int until)
    {
      var best = 0;
      for (var i = 1; i < until; i++) if (Far(path[i], to) < Far(path[best], to)) best = i;
      return best;
    }
    if (path.Count == 0) return new();
    var last = takeOff == null ? path.Count - 1 : Closest(takeOff, path.Count);
    return path.Skip(Closest(start, last + 1)).Prepend(start).ToList();
  }

  private static float Far(float[] a, float[] b) => JumpTrack.Flat(a, b) + MathF.Abs(a[2] - b[2]);

  public static List<float[]> Ring(float[] at, float radius, int sides) =>
    Enumerable.Range(0, sides).Select(i => i * 2 * MathF.PI / sides).Select(a => new[] { at[0] + radius * MathF.Cos(a), at[1] + radius * MathF.Sin(a), at[2] }).ToList();
}
