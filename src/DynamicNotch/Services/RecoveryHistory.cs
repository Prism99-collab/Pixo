using System.Diagnostics;
using System.IO;
using System.Text.Json;

namespace DynamicNotch.Services;

/// <summary>Bounded local recovery history. Never serialize exception text, paths, window titles or stack traces.</summary>
public sealed class RecoveryHistory(string folder)
{
    public enum Kind { Startup, Fatal, Handled }
    public sealed record Entry(DateTimeOffset At, string Build, Kind Failure, string Error, long UptimeSeconds,
        bool RestartPaused, DateTimeOffset? Reopened = null);

    public static RecoveryHistory Local { get; } = new(Settings.Folder);
    readonly object Gate = new();
    string FileName => Path.Combine(folder, "recovery.json");

    public Entry[] Read()
    {
        lock (Gate)
        {
            try
            {
                if (new FileInfo(FileName) is not { Exists: true, Length: > 0 and <= 32768 }) return [];
                var entries = JsonSerializer.Deserialize<Entry[]>(File.ReadAllText(FileName)) ?? [];
                return entries.Where(e => e != null && e.Error is { Length: > 0 and <= 96 } &&
                    e.Error.All(c => char.IsAsciiLetterOrDigit(c) || c == '_') &&
                    Version.TryParse(e.Build, out _) && Enum.IsDefined(e.Failure)).OrderByDescending(e => e.At).Take(10).ToArray();
            }
            catch { return []; }
        }
    }

    void Save(Entry[] entries)
    {
        Directory.CreateDirectory(folder);
        File.WriteAllText(FileName + ".tmp", JsonSerializer.Serialize(entries));
        File.Move(FileName + ".tmp", FileName, overwrite: true);
    }

    public void Record(Kind failure, Exception? exception, bool paused = false)
    {
        try
        {
            var type = exception?.GetBaseException().GetType().Name ?? "Unknown";
            if (type.Length > 96 || !type.All(c => char.IsAsciiLetterOrDigit(c) || c == '_')) type = "Exception";
            using var process = Process.GetCurrentProcess();
            var entry = new Entry(DateTimeOffset.UtcNow, PixoRelease.Installed.ToString(3), failure, type,
                Math.Max(0, (long)(DateTime.UtcNow - process.StartTime.ToUniversalTime()).TotalSeconds), paused);
            lock (Gate) Save(Read().Prepend(entry).Take(10).ToArray());
        }
        catch { } // Diagnostics must never block the restart path on a disk error.
    }

    public void StartupSucceeded()
    {
        try
        {
            lock (Gate)
            {
                var history = Read();
                int last = Array.FindIndex(history, e => e.Failure != Kind.Handled);
                if (last < 0 || history[last].Reopened != null) return;
                history[last] = history[last] with { Reopened = DateTimeOffset.UtcNow };
                Save(history);
            }
        }
        catch { }
    }

    public bool Clear()
    {
        lock (Gate)
        {
            try { File.Delete(FileName + ".tmp"); File.Delete(FileName); return true; }
            catch { return false; }
        }
    }
}
