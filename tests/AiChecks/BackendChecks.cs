using DynamicNotch.Services;
using System.Collections.Concurrent;
using System.IO;
using System.IO.Compression;
using System.Text;

internal static class BackendChecks
{
    internal static void Run(Action<bool, string> check)
    {
        var ui = System.Windows.Threading.Dispatcher.CurrentDispatcher;
        var media = new MediaService(ui);
        check(!media.TogglePlayPauseAsync().GetAwaiter().GetResult() && !media.NextAsync().GetAwaiter().GetResult() &&
            !media.PreviousAsync().GetAwaiter().GetResult() && !media.IsPlaying, "unavailable player refuses commands");
        using var link = new WebMediaLink(ui);
        var gone = new WebTab("missing", 1, 1, "browser", "title", "artist", "site", null, null, true, 0, 60, true, true, DateTime.UtcNow);
        check(!link.SendAsync(gone, "play").GetAwaiter().GetResult(), "missing browser link refuses media command");
        int reads = 0;
        check(DynamicNotch.NotchWindow.RadioReachedAsync(() => ++reads >= 3, true).GetAwaiter().GetResult(),
            "radio command waits for delayed state");
        check(!DynamicNotch.NotchWindow.RadioReachedAsync(() => false, true).GetAwaiter().GetResult(),
            "rejected radio change is reported");
        check(AudioService.MatchesPlayer("one", "one", "one") &&
            !AudioService.MatchesPlayer("one", "two", "one") &&
            !AudioService.MatchesPlayer("two", "two", "one") &&
            !AudioService.MatchesPlayer(null, null, null), "volume writes only reach the selected player");
        check(CallLeave.Press(Array.Empty<IntPtr>(), () => false) == null, "no leave action for expired call");
        check(TextFold.Fold("Café\ud800").Contains("cafe", StringComparison.OrdinalIgnoreCase), "malformed window title");
        Console.WriteLine("Checking local transfers, archives and terminal");
        var root = Directory.CreateTempSubdirectory("pixo-check-").FullName;
        try
        {
            SavedLists(root, check);
            Phone(root, check).GetAwaiter().GetResult();
            Files(root, check).GetAwaiter().GetResult();
            Terminal(root, check).GetAwaiter().GetResult();
        }
        finally
        {
            // Windows can briefly keep the shell's current directory open after Kill.
            for (int attempt = 0; ; attempt++)
            {
                try { Directory.Delete(root, true); break; }
                catch (IOException) when (attempt < 40) { Thread.Sleep(50); }
            }
        }
    }

    static void SavedLists(string root, Action<bool, string> check)
    {
        string path = Path.Combine(root, "notes.json");
        string valid = """[{"Title":"draft","Body":"hello"}]""";
        SafeFile.WriteText(path, valid);
        SafeFile.WriteText(path, "[null]");
        var notes = SafeFile.LoadList<Note>(path, out bool bad, "test notes");
        check(!bad && notes?.Single().Body == "hello", "null list entry recovers backup");
        File.WriteAllText(path, """[{"Body":null}]""");
        File.Delete(path + ".bak");
        check(SafeFile.LoadList<Note>(path, out bad, "test notes") == null && bad &&
            File.ReadAllText(path).Contains("null"), "malformed note without backup protected from overwrite");
        File.WriteAllText(path, "[]");
        check(SafeFile.LoadList<Note>(path, out bad, "test notes")?.Count == 0 && !bad, "empty list is valid");
    }

    static async Task<bool> Rejects<T>(Func<Task> run) where T : Exception
    {
        try { await run(); return false; }
        catch (T) { return true; }
    }

    static async Task Phone(string root, Action<bool, string> check)
    {
        var bytes = Encoding.UTF8.GetBytes("J🌎y");
        check(await PhoneLink.ReadTextAsync(new MemoryStream(bytes[3..]), bytes[..3], bytes.Length, default) == "J🌎y",
            "phone text preserves split UTF-8");
        check(await Rejects<EndOfStreamException>(() => PhoneLink.ReadTextAsync(Stream.Null, bytes, bytes.Length + 1, default)),
            "phone refuses truncated body");
        check(await Rejects<DecoderFallbackException>(() => PhoneLink.ReadTextAsync(Stream.Null, [0xff], 1, default)),
            "phone refuses invalid UTF-8");
        check(await Rejects<InvalidDataException>(() => PhoneLink.ReadTextAsync(Stream.Null, [], PhoneLink.MaxTextBytes + 1, default)),
            "phone rejects oversize text");
        var phone = new PhoneLink { Folder = () => root };
        int done = 0, failed = 0;
        phone.FileDone += (_, _) => Interlocked.Increment(ref done);
        phone.FileFailed += (_, _) => Interlocked.Increment(ref failed);
        string original = Path.Combine(root, "item.txt");
        File.WriteAllText(original, "original");
        File.WriteAllText(original + ".part", "unrelated");
        await Task.WhenAll(Enumerable.Range(0, 6).Select(i =>
            phone.ReceiveFileAsync(new MemoryStream([(byte)('0' + i)]), [(byte)'#'], "item.txt", 2, default)));
        check(Directory.GetFiles(root, "item*.txt").Select(File.ReadAllText).Order().SequenceEqual(
            new[] { "#0", "#1", "#2", "#3", "#4", "#5", "original" }) && File.ReadAllText(original) == "original",
            "simultaneous same-name uploads survive intact");
        check(await Rejects<EndOfStreamException>(() => phone.ReceiveFileAsync(Stream.Null, [1], "short", 2, default)),
            "short upload fails");
        check(await Rejects<OperationCanceledException>(() => phone.ReceiveFileAsync(Stream.Null, [1], "stop", 1, new(true))),
            "cancelled upload fails");
        check(done == 6 && failed == 2 && Directory.GetFiles(root, "item*").Length == 8 && !Directory.GetFiles(root, ".pixo-*").Any() &&
            !File.Exists(Path.Combine(root, "short")) && !File.Exists(Path.Combine(root, "stop")) &&
            File.ReadAllText(original + ".part") == "unrelated", "one result per upload and no staging debris");
    }

    static async Task Files(string root, Action<bool, string> check)
    {
        var before = (Toolbox.SaveTo, Toolbox.Folder);
        try
        {
            Toolbox.SaveTo = "folder";
            Toolbox.Folder = root;
            Task<Toolbox.Done> Run(string key, string[] files, CancellationToken ct = default) =>
                Toolbox.RunAsync(key, null, files, null, null, ct);
            check(await Rejects<Toolbox.Refused>(() => Run("zip", [])), "no input is handled");
            var source = Path.Combine(root, "item.txt");
            var hash = await Run("hash", [source]);
            check(hash.Copy == Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(File.ReadAllBytes(source))).ToLowerInvariant(),
                "toolbox SHA-256");
            var zip = await Run("zip", [source]);
            var output = await Run("unzip", zip.Files);
            check(File.ReadAllText(Path.Combine(output.Files.Single(), "item.txt")) == "original", "toolbox archive round trip");
            var broken = Path.Combine(root, "broken.zip");
            using (var file = ZipFile.Open(broken, ZipArchiveMode.Create))
            {
                file.CreateEntry("ok.txt");
                file.CreateEntry("ok.txt");
            }
            check(await Rejects<IOException>(() => Run("unzip", [broken])) &&
                !Directory.Exists(Path.Combine(root, "broken")) && !Directory.EnumerateFileSystemEntries(root, ".pixo-*").Any(),
                "partial archive extraction is cleaned up");
            check(await Rejects<OperationCanceledException>(() => Run("unzip", zip.Files, new(true))), "unzip cancellation");
        }
        finally { (Toolbox.SaveTo, Toolbox.Folder) = before; }
    }

    static async Task Terminal(string root, Action<bool, string> check)
    {
        using var shell = new ShellSession(root);
        var output = new ConcurrentQueue<string>();
        shell.Line += (line, err) => { if (!err) output.Enqueue(line); };
        async Task<bool> Failed(string cmd, bool stop = false)
        {
            var done = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
            void End(int code, bool failed, string dir) => done.TrySetResult(failed);
            shell.Done += End;
            try
            {
                if (!shell.Run(cmd)) throw new InvalidOperationException("Terminal refused a command");
                if (stop)
                {
                    check(!shell.Run("Write-Output 'busy'"), "terminal serializes submissions");
                    shell.Stop();
                }
                return await done.Task.WaitAsync(TimeSpan.FromSeconds(15));
            }
            finally { shell.Done -= End; }
        }
        check(!await Failed("$sample = 'two words'\nWrite-Output $sample") && output.Contains("two words"), "terminal multiline input");
        check(await Failed("Write-Output 'unfinished"), "terminal finishes malformed input");
        check(!await Failed("Write-Output $sample") && output.Count(s => s == "two words") == 2, "terminal keeps session after malformed input");
        check(await Failed("Start-Sleep -Seconds 10", stop: true), "terminal stop completes");
        check(!await Failed("Write-Output 'fresh'") && output.Contains("fresh") && !output.Contains("busy"), "terminal restarts without stale callbacks");
    }
}
