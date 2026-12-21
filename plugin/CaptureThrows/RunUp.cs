namespace CaptureThrows;

/// <summary>
/// The movement that leads into a throw, from the last moment the player stood still: where it started, its path and
/// which movement keys were held for how long. A moving lineup (tap W, run + jump throw) is saved at that start, since
/// that is the spot to stand on; the grenade leaves the hand somewhere further on. No game types here, so it can be
/// tested without a server.
/// </summary>
internal sealed class RunUp
{
  /// <summary>Further than this from the start it is no longer a run-up (dust2: long doors to long corner is ~760).</summary>
  public const float MaxUnits = 1200f;
  /// <summary>A movement key held up to this long in all is a tap.</summary>
  public const float TapSeconds = 0.3f;
  private const float StillSpeed = 5f, MaxSeconds = 15f, TeleportUnits = 100f, PathSeconds = 0.06f;

  public readonly float[] Start;
  public readonly float StartAt;
  public readonly List<float[]> Path = new();     // x, y, z, seconds since the start
  public bool TooFar { get; private set; }
  private readonly float[] _held = new float[4];  // W, A, S, D seconds
  private float[] _last;
  private float _lastAt;

  private RunUp(float[] pos, float at) { Start = _last = pos; StartAt = _lastAt = at; Path.Add(new[] { pos[0], pos[1], pos[2], 0f }); }

  /// <summary>Once a tick. Standing still on the ground (or flying in noclip, or a teleport) starts over.</summary>
  public static RunUp Next(RunUp? r, float[] pos, float[] vel, bool onGround, bool noclip, bool[] keys, float now)
  {
    var still = onGround && MathF.Sqrt(vel[0] * vel[0] + vel[1] * vel[1]) < StillSpeed;
    if (r == null || still || noclip || now < r._lastAt || Dist(pos, r._last) > TeleportUnits) return new RunUp(pos, now);
    var dt = Math.Min(now - r._lastAt, 0.1f);
    for (var i = 0; i < 4; i++) if (keys[i]) r._held[i] += dt;
    r._last = pos; r._lastAt = now;
    if (r.TooFar || Dist(pos, r.Start) > MaxUnits || now - r.StartAt > MaxSeconds) { r.TooFar = true; return r; }
    if (now - r.StartAt - r.Path[^1][3] >= PathSeconds) r.Path.Add(new[] { pos[0], pos[1], pos[2], now - r.StartAt });
    return r;
  }

  /// <summary>The key of a short tap ("W"), null when the player stood still or really ran.</summary>
  public string? Tap(float[] vel, float yaw)
  {
    if (TooFar) return null;
    var speed = MathF.Sqrt(vel[0] * vel[0] + vel[1] * vel[1]);
    var longest = _held.Max();
    if (speed < StillSpeed || longest > TapSeconds) return null;
    if (longest > 0) return "WASD"[Array.IndexOf(_held, longest)].ToString();
    // Pressed and let go between two ticks: the way they drift says which key it was.
    var turn = MathF.IEEERemainder(MathF.Atan2(vel[1], vel[0]) * 180f / MathF.PI - yaw, 360f);
    return MathF.Abs(turn) <= 45 ? "W" : MathF.Abs(turn) >= 135 ? "S" : turn > 0 ? "A" : "D";
  }

  public static float Dist(float[] a, float[] b)
  {
    var (x, y, z) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    return MathF.Sqrt(x * x + y * y + z * z);
  }
}
