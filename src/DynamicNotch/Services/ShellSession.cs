using System.Diagnostics;
using System.IO;
using System.Text;
using System.Text.RegularExpressions;

namespace DynamicNotch.Services;

/// <summary>
/// The Terminal page's shell: one PowerShell kept open in the background (PowerShell 7 when it's installed, else the
/// Windows PowerShell every PC has), fed one command at a time. The folder and your variables stay from one command to
/// the next. After each command a marker line comes back with its exit code and the folder it ended in; anything
/// written to the error stream, or a non-zero exit code, marks the command as failed.
/// It is not a console: programs that wait for keys (an editor, a REPL, a password prompt) belong in Windows Terminal,
/// and Stop ends the shell and starts a fresh one in the same folder. Colour codes are removed from the text.
/// </summary>
public sealed class ShellSession : IDisposable
{
    const char Mark = '\u0001';
    static readonly Regex Ansi = new(@"\x1B(\[[0-9;?]*[ -/]*[@-~]|\][^\x07\x1B]*(\x07|\x1B\\)|[@-Z\\-_])", RegexOptions.Compiled);

    Process? _p;
    int _gen; // (each shell started: lines of an ended one are ignored)
    public string Folder { get; private set; }
    volatile bool _busy;
    public bool Busy => _busy;
    public string ShellName { get; private set; } = "PowerShell";

    /// <summary>A line of output (true: from the error stream), on a background thread.</summary>
    public event Action<string, bool>? Line;
    /// <summary>The command ended: its exit code, whether it failed, the folder it left you in (background thread).</summary>
    public event Action<int, bool, string>? Done;

    bool _errSeen, _outEnded, _errEnded;
    int _endCode;
    readonly object _gate = new();
    const string ErrMark = "\u0001PIXOERR";

    public ShellSession(string folder) => Folder = Directory.Exists(folder) ? folder : Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);

    static string? Pwsh7()
    {
        foreach (var dir in (Environment.GetEnvironmentVariable("PATH") ?? "").Split(';', StringSplitOptions.RemoveEmptyEntries))
            try { var f = Path.Combine(dir.Trim(), "pwsh.exe"); if (File.Exists(f)) return f; } catch { }
        var pf = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "PowerShell", "7", "pwsh.exe");
        return File.Exists(pf) ? pf : null;
    }

    void Start()
    {
        var exe = Pwsh7();
        ShellName = exe != null ? "PowerShell 7" : "Windows PowerShell";
        var psi = new ProcessStartInfo(exe ?? "powershell.exe", "-NoLogo -NoProfile -NonInteractive -Command -")
        {
            UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = Folder,
            RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true,
            StandardOutputEncoding = Encoding.UTF8, StandardErrorEncoding = Encoding.UTF8, StandardInputEncoding = new UTF8Encoding(false),
        };
        psi.Environment["NO_COLOR"] = "1";
        psi.Environment["TERM"] = "dumb";
        var p = new Process { StartInfo = psi, EnableRaisingEvents = true };
        int gen = ++_gen;
        p.OutputDataReceived += (_, e) =>
        {
            lock (_gate)
            {
                if (gen != _gen || !Busy || e.Data == null) return;
                OnOut(e.Data);
            }
        };
        p.ErrorDataReceived += (_, e) =>
        {
            lock (_gate)
            {
                if (gen != _gen || !Busy || e.Data == null) return;
                int at = e.Data.IndexOf(ErrMark, StringComparison.Ordinal);
                if (at != 0)
                {
                    _errSeen = true;
                    Line?.Invoke(Clean(at < 0 ? e.Data : e.Data[..at]), true);
                }
                if (at < 0) return;
                _errEnded = true;
                TryEnd();
            }
        };
        p.Exited += (_, _) => FinishProcess(p);
        _p = p;
        p.Start();
        p.BeginOutputReadLine();
        p.BeginErrorReadLine();
        p.StandardInput.WriteLine("[Console]::InputEncoding = [Text.Encoding]::UTF8; [Console]::OutputEncoding = [Text.Encoding]::UTF8; $OutputEncoding = [Text.Encoding]::UTF8; $ProgressPreference = 'SilentlyContinue'; " +
              "$PSDefaultParameterValues['Format-Table:AutoSize'] = $true; if ($PSStyle) { $PSStyle.OutputRendering = 'PlainText' }");
    }

    void OnOut(string data)
    {
        // the marker: "PIXO <exit code> <folder>", at the start of its line or after output that had no line end
        int at = data.IndexOf(Mark + "PIXO ", StringComparison.Ordinal);
        if (at < 0) { Line?.Invoke(Clean(data), false); return; }
        if (at > 0) Line?.Invoke(Clean(data[..at]), false);
        var rest = data[(at + 6)..];
        int sp = rest.IndexOf(' ');
        int code = int.TryParse(sp > 0 ? rest[..sp] : rest, out var c) ? c : 0;
        if (sp > 0 && rest[(sp + 1)..] is { Length: > 0 } dir) Folder = dir;
        _endCode = code;
        _outEnded = true;
        TryEnd();
    }

    // Both streams must finish. Their callbacks and Stop serialize on _gate.
    void TryEnd()
    {
        if (!_outEnded || !_errEnded || !Busy) return;
        _busy = false;
        Done?.Invoke(_endCode, _endCode != 0 || _errSeen, Folder);
    }

    static string Clean(string s) => Ansi.Replace(s, "").TrimEnd();

    // Keep the command a single parser input, even for pasted blocks or unfinished
    // quotes. PowerShell also treats smart quotes as delimiters in single-quoted text.
    static string ScriptLiteral(string command) =>
        "'" + Regex.Replace(command, @"['\u2018-\u201b\r\n]", m => $"' + [char]{(int)m.Value[0]} + '") + "'";

    public bool Run(string command)
    {
        if (string.IsNullOrWhiteSpace(command)) return false;
        lock (_gate)
        {
            if (Busy) return false;
            if (_p?.HasExited == true) FinishProcess(_p);
            if (_p == null)
            {
                try { Start(); }
                catch { FinishProcess(_p); throw; }
            }
            var p = _p!;
            _busy = true;
            _errSeen = _outEnded = _errEnded = false;
            // A large paste can fill the pipe. Keep the UI free to stop it.
            _ = Task.Run(() =>
            {
                try
                {
                    var input = p.StandardInput;
                    input.WriteLine("$global:LASTEXITCODE = 0");
                    input.WriteLine(". ([ScriptBlock]::Create(" + ScriptLiteral(command) + "))");
                    input.WriteLine("\"$([char]1)PIXO $(if ($null -eq $LASTEXITCODE) { 0 } else { $LASTEXITCODE }) $((Get-Location).ProviderPath)\"");
                    input.WriteLine("[Console]::Error.WriteLine(\"$([char]1)PIXOERR\")");
                    input.Flush();
                }
                catch (Exception ex)
                {
                    AppLog.Write("terminal: " + ex.Message);
                    FinishProcess(p);
                }
            });
            return true;
        }
    }

    void FinishProcess(Process? p)
    {
        lock (_gate)
        {
            if (p == null || p != _p) return;
            _p = null;
            _gen++;
            // Process.Dispose waits on the reader callbacks. They need this gate
            // to observe the generation change, so never dispose under the gate.
            try { if (!p.HasExited) p.Kill(entireProcessTree: true); } catch { }
            _ = Task.Run(p.Dispose);
            if (!Busy) return;
            _busy = false;
            Done?.Invoke(-1, true, Folder);
        }
    }

    public void Stop()
    {
        lock (_gate) FinishProcess(_p);
    }

    public void Dispose() => Stop();
}
