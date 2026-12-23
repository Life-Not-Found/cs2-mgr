using System.Text.Json;

namespace CaptureThrows;

/// <summary>What can be trained, each with its own difficulty.</summary>
internal enum Kind { Lineups, Jumps, Boosts, Wallbangs }

/// <summary>
/// The difficulties players picked (/train jumps hard), by SteamID, kept in a file so they outlast the server:
/// { "7656...": { "jumps": "hard" } }. No game types here, so it can be tested without a server.
/// </summary>
internal sealed class Levels
{
  public static readonly string[] Modes = { "easy", "medium", "hard" }, Kinds = { "lineups", "jumps", "boosts", "wallbangs" };

  private readonly string _file;
  private readonly Dictionary<string, Dictionary<string, string>> _all = new();
  private readonly object _writing = new();
  private int _version, _written;

  public int Players => _all.Count;

  public Levels(string file)
  {
    _file = file;
    try
    {
      if (!File.Exists(file)) return;
      foreach (var (id, own) in JsonSerializer.Deserialize<Dictionary<string, Dictionary<string, string>>>(File.ReadAllText(file)) ?? new())
        if (own != null) _all[id] = own.Where(kv => Kinds.Contains(kv.Key) && Modes.Contains(kv.Value)).ToDictionary(kv => kv.Key, kv => kv.Value);
    }
    catch (Exception e) { Console.WriteLine($"[CaptureThrows] {Path.GetFileName(file)}: {e.Message}"); }
  }

  /// <summary>What the player picked for this kind; null = nothing, the gamemode's counts.</summary>
  public string? Get(ulong id, Kind kind) => _all.TryGetValue(id.ToString(), out var own) && own.TryGetValue(Kinds[(int)kind], out var m) ? m : null;

  /// <summary>Saved in the background: the server does not wait for the disk.</summary>
  public Task Set(ulong id, Kind kind, string mode)
  {
    if (!_all.TryGetValue(id.ToString(), out var own)) _all[id.ToString()] = own = new();
    own[Kinds[(int)kind]] = mode;
    var (text, version) = (JsonSerializer.Serialize(_all, new JsonSerializerOptions { WriteIndented = true }), ++_version);
    return Task.Run(() =>
    {
      lock (_writing)
      {
        if (version < _written) return;   // a newer one is there already
        try
        {
          Directory.CreateDirectory(Path.GetDirectoryName(_file)!);
          File.WriteAllText(_file + ".tmp", text);
          File.Move(_file + ".tmp", _file, true);
          _written = version;
        }
        catch (Exception e) { Console.WriteLine($"[CaptureThrows] {Path.GetFileName(_file)}: {e.Message}"); }
      }
    });
  }
}
