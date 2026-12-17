using System.IO;
using System.Runtime.InteropServices;
using System.Windows.Threading;
using NAudio.CoreAudioApi;
using NAudio.CoreAudioApi.Interfaces;

namespace DynamicNotch.Services;

public sealed record AudioDevice(string Id, string Name, bool IsHeadphones, bool IsDefault);

/// <summary>One app in the mixer: all of its sound sessions on the current output, as one volume.</summary>
public sealed record MixerApp(string Key, string? Path, bool IsSystem, float Volume, bool Muted, bool Active);

/// <summary>Volume, mute, microphone and output-device switching through Windows Core Audio. Fully event driven.</summary>
public sealed class AudioService : IMMNotificationClient
{
    readonly Dispatcher _ui;
    MMDeviceEnumerator? _en;
    MMDevice? _out, _mic;

    public float Volume { get; private set; }
    public bool Muted { get; private set; }
    public bool HasMic => _mic != null;
    public bool MicMuted { get; private set; }
    public string OutputName { get; private set; } = "";
    public bool OutputIsHeadphones { get; private set; }

    public event Action? VolumeChanged;
    public event Action? OutputChanged;
    public event Action? MicChanged;
    /// <summary>The devices were attached again (start, wake, a new default): the controls refresh, nothing pops up.</summary>
    public event Action? Refreshed;

    public AudioService(Dispatcher ui) => _ui = ui;

    /// <summary>Safe to call again after sleep / unlock: re-attaches to the current devices.</summary>
    public void Init()
    {
        if (_en == null)
        {
            try
            {
                _en = new MMDeviceEnumerator();
                _en.RegisterEndpointNotificationCallback(this);
            }
            catch { _en = null; return; }
        }
        try { BindOutput(notify: false); } catch { }
        try { BindMic(notify: false); } catch { }
        // the full list of speakers and mics (slow to read): a moment after start; the picker refreshes it when opened
        _ = Task.Delay(6000).ContinueWith(_ => RefreshDevices());
        // (no VolumeChanged here: the devices are attached in the background, and Refreshed tells the controls then;
        // firing it now showed a volume pop-up with the level from before)
    }

    int _outVersion, _micVersion;

    /// <summary>
    /// Attaches to the default speakers or headset. Done off the screen's thread (a headset connecting or the PC waking
    /// can keep Windows' audio busy for a second); the newest request wins, and the screen hears about it when it's done.
    /// </summary>
    void BindOutput(bool notify)
    {
        int version = ++_outVersion;
        var en = _en;
        Task.Run(() =>
        {
            MMDevice? dev = null;
            float vol = 0; bool muted = false; string id = "";
            try { dev = en?.GetDefaultAudioEndpoint(DataFlow.Render, Role.Multimedia); } catch { }
            if (dev != null)
            {
                try
                {
                    var v = dev.AudioEndpointVolume;
                    vol = v.MasterVolumeLevelScalar;
                    muted = v.Mute;
                    v.OnVolumeNotification += OnOutputVolume;
                }
                catch { }
                try { id = dev.ID; } catch { }
                try { _ = dev.AudioMeterInformation.MasterPeakValue; } catch { } // its meter switched on here: the first read can take a second (the visualizer's reads stay quick)
            }
            var (name, headphones) = id.Length > 0 ? DescribeById(id) : ("", false);
            _ui.InvokeAsync(() =>
            {
                if (version != _outVersion) { Task.Run(() => Release(dev, OnOutputVolume)); return; } // switched again meanwhile
                // the old one stays in use until this moment (the wheel and clicks keep working while the new one attaches)
                var old = _out;
                _out = dev;
                if (old != null && !ReferenceEquals(old, dev)) Task.Run(() => Release(old, OnOutputVolume));
                if (dev != null) { Volume = vol; Muted = muted; OutputName = name; OutputIsHeadphones = headphones; }
                Refreshed?.Invoke(); // (quietly: the controls show it, no pop-up)
                if (notify) OutputChanged?.Invoke();
            });
        });
    }

    void BindMic(bool notify)
    {
        int version = ++_micVersion;
        var en = _en;
        Task.Run(() =>
        {
            MMDevice? dev = null;
            bool muted = false; float level = 0;
            try { dev = en?.GetDefaultAudioEndpoint(DataFlow.Capture, Role.Console); } catch { }
            if (dev != null)
            {
                try
                {
                    var v = dev.AudioEndpointVolume;
                    muted = v.Mute;
                    level = v.MasterVolumeLevelScalar;
                    v.OnVolumeNotification += OnMicVolume;
                }
                catch { }
                try { _ = dev.AudioMeterInformation.MasterPeakValue; } catch { } // the mic's meter switched on here, not on the screen's thread
            }
            _ui.InvokeAsync(() =>
            {
                if (version != _micVersion) { Task.Run(() => Release(dev, OnMicVolume)); return; }
                var old = _mic;
                _mic = dev;
                if (old != null && !ReferenceEquals(old, dev)) Task.Run(() => Release(old, OnMicVolume));
                MicMuted = muted;
                _micLevel = level;
                Refreshed?.Invoke();
                if (notify) MicChanged?.Invoke();
            });
        });
    }

    /// <summary>Lets go of a device (a removed headset can refuse: never left half-attached).</summary>
    static void Release(MMDevice? dev, AudioEndpointVolumeNotificationDelegate handler)
    {
        if (dev == null) return;
        try { dev.AudioEndpointVolume.OnVolumeNotification -= handler; } catch { }
        try { dev.Dispose(); } catch { }
    }

    void OnOutputVolume(AudioVolumeNotificationData d)
    {
        float vol;
        bool muted;
        try { vol = d.MasterVolume; muted = d.Muted; } catch { return; } // COM thread: never throw
        _ui.InvokeAsync(() =>
        {
            // our own slider already stored the value, so only real outside changes fire the event
            bool changed = Math.Abs(vol - Volume) > 0.002f || muted != Muted;
            Volume = vol;
            Muted = muted;
            if (changed) VolumeChanged?.Invoke();
        });
    }

    void OnMicVolume(AudioVolumeNotificationData d)
    {
        bool muted;
        try { muted = d.Muted; _micLevel = d.MasterVolume; } catch { return; } // COM thread: never throw
        _ui.InvokeAsync(() =>
        {
            if (muted == MicMuted) return;
            MicMuted = muted;
            MicChanged?.Invoke();
        });
    }

    /// <summary>
    /// How loud the speakers are right now (left / right peak, 0–1), what Windows' own volume meter shows. Never waits:
    /// like the mic's, the meter is read on a thread of its own (60 times a second while something on screen asks, and
    /// for 1.5 s after) and this returns the latest reading, so a slow first read after a rest can't stop a frame.
    /// </summary>
    public bool TryGetPeaks(out float left, out float right)
    {
        left = right = 0;
        if (_out == null) return false;
        Volatile.Write(ref _outWantedAt, Environment.TickCount64);
        if (Interlocked.CompareExchange(ref _outReading, 1, 0) == 0)
            new Thread(ReadOutLevel) { IsBackground = true, Name = "Pixo output level", Priority = ThreadPriority.BelowNormal }.Start();
        if (!_outOk) return false;
        left = _outL;
        right = _outR;
        return true;
    }

    volatile float _outL, _outR;
    volatile bool _outOk = true;
    long _outWantedAt;
    int _outReading;

    void ReadOutLevel()
    {
        try
        {
            while (Environment.TickCount64 - Volatile.Read(ref _outWantedAt) < 1500)
            {
                var dev = _out;
                try
                {
                    if (dev == null) { _outL = _outR = 0; }
                    else
                    {
                        var meter = dev.AudioMeterInformation;
                        var peaks = meter.PeakValues;
                        if (peaks.Count >= 2) { _outL = peaks[0]; _outR = peaks[1]; }
                        else _outL = _outR = meter.MasterPeakValue;
                    }
                    _outOk = true;
                }
                catch { _outOk = false; _outL = _outR = 0; }
                Thread.Sleep(16);
            }
        }
        finally
        {
            _outL = _outR = 0;
            Volatile.Write(ref _outReading, 0);
        }
    }

    // one enumerator for the looks at who's playing or recording (they run every few seconds: a new one each time was
    // a pile of Windows objects made and thrown away all day)
    static readonly object LookGate = new();
    static MMDeviceEnumerator? _lookEnum;
    static MMDeviceEnumerator LookEnum() { lock (LookGate) return _lookEnum ??= new MMDeviceEnumerator(); }
    static void ForgetLookEnum() { lock (LookGate) _lookEnum = null; }

    /// <summary>
    /// The apps recording from any microphone right now (exe paths), straight from Windows' audio engine:
    /// every active capture stream, whichever app or virtual mic setup it goes through. Off the UI thread.
    /// </summary>
    public static Task<List<string>> ActiveCaptureAppsAsync() => Task.Run(() =>
    {
        var paths = new List<string>();
        try
        {
            var en = LookEnum();
            foreach (var dev in en.EnumerateAudioEndPoints(DataFlow.Capture, DeviceState.Active))
            {
                using (dev)
                {
                    try
                    {
                        var sessions = dev.AudioSessionManager.Sessions;
                        for (int i = 0; i < sessions.Count; i++)
                        {
                            using var s = sessions[i];
                            try
                            {
                                if (s.State != NAudio.CoreAudioApi.Interfaces.AudioSessionState.AudioSessionStateActive) continue;
                                uint pid = s.GetProcessID;
                                if (pid == 0 || pid == Environment.ProcessId) continue;
                                if (Interop.Native.ProcessPathById(pid) is { } path && !paths.Contains(path, StringComparer.OrdinalIgnoreCase)) paths.Add(path);
                            }
                            catch { }
                        }
                    }
                    catch { }
                }
            }
        }
        catch { ForgetLookEnum(); } // (a dead enumerator, after Windows audio restarted: a new one next time)
        return paths;
    });

    /// <summary>
    /// Mutes (or unmutes) one app's own microphone streams, on every microphone, leaving the microphone itself on:
    /// the call hears nothing, yet the notch can still hear you (to tell you you're talking while muted).
    /// True if the app had a stream to mute.
    /// </summary>
    public static Task<bool> SetAppMicMutedAsync(string path, bool mute) => Task.Run(() =>
    {
        bool any = false;
        try
        {
            using var en = new MMDeviceEnumerator();
            foreach (var dev in en.EnumerateAudioEndPoints(DataFlow.Capture, DeviceState.Active))
            {
                using (dev)
                {
                    try
                    {
                        var mgr = dev.AudioSessionManager;
                        mgr.RefreshSessions();
                        var sessions = mgr.Sessions;
                        for (int i = 0; i < sessions.Count; i++)
                        {
                            using var s = sessions[i];
                            try
                            {
                                uint pid = s.GetProcessID;
                                if (pid == 0 || pid == Environment.ProcessId) continue;
                                if (!string.Equals(Interop.Native.ProcessPathById(pid), path, StringComparison.OrdinalIgnoreCase)) continue;
                                s.SimpleAudioVolume.Mute = mute;
                                any = true;
                            }
                            catch { }
                        }
                    }
                    catch { }
                }
            }
        }
        catch { }
        return any;
    });

    /// <summary>The apps playing sound right now on the default output (exe paths). Off the UI thread.</summary>
    public static Task<List<string>> ActiveRenderAppsAsync() => Task.Run(() =>
    {
        var paths = new List<string>();
        try
        {
            var en = LookEnum();
            using var dev = en.GetDefaultAudioEndpoint(DataFlow.Render, Role.Multimedia);
            var sessions = dev.AudioSessionManager.Sessions;
            for (int i = 0; i < sessions.Count; i++)
            {
                using var s = sessions[i];
                try
                {
                    if (s.State != AudioSessionState.AudioSessionStateActive || s.IsSystemSoundsSession) continue;
                    uint pid = s.GetProcessID;
                    if (pid == 0 || pid == Environment.ProcessId) continue;
                    if (Interop.Native.ProcessPathById(pid) is { } path && !paths.Contains(path, StringComparer.OrdinalIgnoreCase)) paths.Add(path);
                }
                catch { }
            }
        }
        catch { ForgetLookEnum(); } // (a dead enumerator, after Windows audio restarted: a new one next time)
        return paths;
    });

    /// <summary>How loud an app is right now on the default output (0–1, its loudest session); 0 when silent or absent.</summary>
    public static Task<float> AppPeakAsync(string path) => Task.Run(() =>
    {
        float peak = 0;
        try
        {
            var en = LookEnum();
            using var dev = en.GetDefaultAudioEndpoint(DataFlow.Render, Role.Multimedia);
            var sessions = dev.AudioSessionManager.Sessions;
            for (int i = 0; i < sessions.Count; i++)
            {
                using var s = sessions[i];
                try
                {
                    if (s.State != AudioSessionState.AudioSessionStateActive) continue;
                    if (!string.Equals(Interop.Native.ProcessPathById(s.GetProcessID), path, StringComparison.OrdinalIgnoreCase)) continue;
                    peak = Math.Max(peak, s.AudioMeterInformation.MasterPeakValue);
                }
                catch { }
            }
        }
        catch { ForgetLookEnum(); } // (a dead enumerator, after Windows audio restarted: a new one next time)
        return peak;
    });

    /// <summary>
    /// Does this app have a sound stream running on any speaker or headset (even a silent one)? An app in a call
    /// always does: it plays the other side. One recording a voice message or testing the microphone doesn't.
    /// </summary>
    public static Task<bool> AppPlaysAsync(string path) => Task.Run(() =>
    {
        try
        {
            var en = LookEnum();
            foreach (var dev in en.EnumerateAudioEndPoints(DataFlow.Render, DeviceState.Active))
            {
                using (dev)
                {
                    try
                    {
                        var sessions = dev.AudioSessionManager.Sessions;
                        for (int i = 0; i < sessions.Count; i++)
                        {
                            using var s = sessions[i];
                            try
                            {
                                if (s.State == AudioSessionState.AudioSessionStateActive
                                    && string.Equals(Interop.Native.ProcessPathById(s.GetProcessID), path, StringComparison.OrdinalIgnoreCase)) return true;
                            }
                            catch { }
                        }
                    }
                    catch { }
                }
            }
        }
        catch { ForgetLookEnum(); } // (a dead enumerator, after Windows audio restarted: a new one next time)
        return false;
    });

    /// <summary>
    /// How loud your microphone hears you right now (0–1); 0 while it's muted. Never waits: Windows' meter is read on a
    /// thread of its own, 25 times a second, while someone asks (and for 1.5 s after), and this returns the latest
    /// reading. (Read here on the screen's thread, the first reading after a rest took 240 ms on a slow audio stack:
    /// the opening notch stopped for a quarter of a second, Home's mic ring asking.)
    /// </summary>
    public bool TryGetMicPeak(out float level)
    {
        level = 0;
        if (_mic == null) return false;
        if (MicMuted) return true;
        Volatile.Write(ref _micWantedAt, Environment.TickCount64);
        if (Interlocked.CompareExchange(ref _micReading, 1, 0) == 0)
            new Thread(ReadMicLevel) { IsBackground = true, Name = "Pixo mic level", Priority = ThreadPriority.BelowNormal }.Start();
        level = _micPeak;
        return true;
    }

    volatile float _micPeak;
    long _micWantedAt;
    int _micReading;

    void ReadMicLevel()
    {
        try
        {
            while (Environment.TickCount64 - Volatile.Read(ref _micWantedAt) < 1500)
            {
                var dev = _mic;
                try { _micPeak = dev == null || MicMuted ? 0 : dev.AudioMeterInformation.MasterPeakValue; }
                catch { _micPeak = 0; }
                Thread.Sleep(40);
            }
        }
        finally
        {
            _micPeak = 0;
            Volatile.Write(ref _micReading, 0);
        }
    }

    // Every change to Windows' volume goes to one background queue, in order: each is a call into Windows' audio (and
    // down to a Bluetooth headset's own volume), 5–50 ms, which made a slider stutter on the screen's thread. A slider
    // dragged sends many values: only the latest one still waiting is written.
    readonly object _writeGate = new();
    Task _writes = Task.CompletedTask;
    float? _volWanted, _micWanted;

    void Queue(Action write)
    {
        lock (_writeGate) _writes = _writes.ContinueWith(_ => { try { write(); } catch { } }, TaskScheduler.Default);
    }

    public void SetVolume(float v)
    {
        var dev = _out;
        if (dev == null) return;
        v = Math.Clamp(v, 0f, 1f);
        Volume = v;
        bool unmute = Muted && v > 0;
        if (unmute) Muted = false;
        bool queued;
        lock (_writeGate) { queued = _volWanted != null; _volWanted = v; }
        if (unmute) Queue(() => dev.AudioEndpointVolume.Mute = false);
        if (queued) return; // the write already waiting takes the newest value
        Queue(() =>
        {
            float? want;
            lock (_writeGate) { want = _volWanted; _volWanted = null; }
            if (want is { } w) dev.AudioEndpointVolume.MasterVolumeLevelScalar = w;
        });
    }

    public void ToggleMute()
    {
        var dev = _out;
        if (dev == null) return;
        Muted = !Muted;
        bool m = Muted;
        Queue(() => dev.AudioEndpointVolume.Mute = m);
    }

    float _micLevel;

    /// <summary>How loud the microphone records (Windows' own input level, 0–1), as last heard from Windows.</summary>
    public float MicVolume => _mic == null ? 0 : _micLevel;

    public void SetMicVolume(float v)
    {
        var dev = _mic;
        if (dev == null) return;
        _micLevel = v = Math.Clamp(v, 0f, 1f);
        bool queued;
        lock (_writeGate) { queued = _micWanted != null; _micWanted = v; }
        if (queued) return;
        Queue(() =>
        {
            float? want;
            lock (_writeGate) { want = _micWanted; _micWanted = null; }
            if (want is { } w) dev.AudioEndpointVolume.MasterVolumeLevelScalar = w;
        });
    }

    /// <summary>Mutes or unmutes the microphone (rather than flipping it).</summary>
    public void SetMicMuted(bool muted)
    {
        var dev = _mic;
        if (dev == null || MicMuted == muted) return;
        MicMuted = muted;
        Queue(() => dev.AudioEndpointVolume.Mute = muted);
    }

    public void ToggleMic()
    {
        var dev = _mic;
        if (dev == null) return;
        MicMuted = !MicMuted;
        bool m = MicMuted;
        Queue(() => dev.AudioEndpointVolume.Mute = m);
    }

    // device lists -----------------------------------------------------------------------------
    // Reading every device's name and form factor is slow (worse with wireless headsets), so the lists
    // are kept ready in the background and refreshed only when Windows reports a device change.

    List<AudioDevice> _outputs = new(), _inputs = new();
    int _scanVersion, _scanLogged;

    public IReadOnlyList<AudioDevice> Outputs => _outputs;
    public IReadOnlyList<AudioDevice> Inputs => _inputs;
    /// <summary>The device lists changed (UI thread).</summary>
    public event Action? DevicesChanged;

    public void RefreshDevices()
    {
        int version = Interlocked.Increment(ref _scanVersion);
        Task.Run(async () =>
        {
            // a headset unplugged sends 6–10 of these at once: only the last one (after a short quiet) reads the lists
            await Task.Delay(400);
            if (version != Volatile.Read(ref _scanVersion)) return;
            // Windows can be busy right after a device change: try again shortly instead of showing nothing
            var took = System.Diagnostics.Stopwatch.StartNew();
            List<AudioDevice>? outs = null, ins = null;
            for (int attempt = 0; attempt < 3 && (outs == null || ins == null); attempt++)
            {
                if (attempt > 0) Thread.Sleep(300);
                outs ??= Scan(DataFlow.Render, Role.Multimedia);
                ins ??= Scan(DataFlow.Capture, Role.Console);
            }
            _ = _ui.InvokeAsync(() =>
            {
                if (version != Volatile.Read(ref _scanVersion)) return; // a newer scan is on its way
                if ((outs?.Count ?? _outputs.Count) != _outputs.Count || (ins?.Count ?? _inputs.Count) != _inputs.Count || _scanLogged++ == 0)
                    AppLog.Write($"audio devices: {outs?.Count.ToString() ?? "scan failed"} outputs, {ins?.Count.ToString() ?? "scan failed"} inputs ({took.ElapsedMilliseconds} ms)");
                if (outs != null) _outputs = outs; // a failed scan keeps the last good list
                if (ins != null) _inputs = ins;
                DevicesChanged?.Invoke();
            });
        });
    }

    /// <summary>Active devices of one kind, or null if Windows couldn't be asked.</summary>
    static List<AudioDevice>? Scan(DataFlow flow, Role role)
    {
        var list = new List<AudioDevice>();
        try
        {
            // let go of it at once: this runs on every device change (and again when Windows is busy)
            using var en = new MMDeviceEnumerator();
            string? def = null;
            try { using var d = en.GetDefaultAudioEndpoint(flow, role); def = d.ID; } catch { }
            var all = en.EnumerateAudioEndPoints(flow, DeviceState.Active);
            for (int i = 0; i < all.Count; i++)
            {
                // one odd device (virtual cable, a headset that's half connected) shouldn't hide the rest
                try
                {
                    using var d = all[i];
                    string id = d.ID;
                    var (name, headphones) = Describe(d);
                    list.Add(new AudioDevice(id, name, headphones, id == def));
                }
                catch (Exception ex) { AppLog.Write($"audio device skipped ({flow}): {ex.Message}"); }
            }
        }
        catch (Exception ex)
        {
            AppLog.Write($"audio device scan failed ({flow}): {ex.Message}");
            return null;
        }
        return list;
    }

    /// <summary>Makes a speaker / headset / microphone the Windows default, without blocking the UI.</summary>
    public void SetDefaultDevice(string id)
    {
        // tick the new choice right away; Windows confirms through OnDefaultDeviceChanged
        if (_outputs.Any(d => d.Id == id)) _outputs = _outputs.Select(d => d with { IsDefault = d.Id == id }).ToList();
        if (_inputs.Any(d => d.Id == id)) _inputs = _inputs.Select(d => d with { IsDefault = d.Id == id }).ToList();
        DevicesChanged?.Invoke();
        Task.Run(() =>
        {
            try
            {
                var cfg = (IPolicyConfig)new PolicyConfigClient();
                cfg.SetDefaultEndpoint(id, 0); // console
                cfg.SetDefaultEndpoint(id, 1); // multimedia
                cfg.SetDefaultEndpoint(id, 2); // communications
                Marshal.ReleaseComObject(cfg);
            }
            catch { }
        });
    }

    static bool IsHeadphones(string name, uint? formFactor)
    {
        if (formFactor is 3 or 5) return true; // headphones / headset
        string n = name.ToLowerInvariant();
        return n.Contains("headphone") || n.Contains("headset") || n.Contains("airpods") || n.Contains("buds") || n.Contains("hands-free");
    }

    // Device names: NAudio reads a name by walking every property of the device (about half a second per
    // speaker on this PC), so each device is described once, off the UI thread, and remembered by its id.
    static readonly System.Collections.Concurrent.ConcurrentDictionary<string, (string Name, bool Headphones)> Names = new();

    static (string Name, bool Headphones) Describe(MMDevice d)
    {
        string id = d.ID;
        if (Names.TryGetValue(id, out var known)) return known;
        string name = "";
        try { name = d.FriendlyName; } catch { }
        uint? formFactor = null;
        try { if (d.Properties[PropertyKeys.PKEY_AudioEndpoint_FormFactor]?.Value is uint u) formFactor = u; } catch { }
        var info = (name, IsHeadphones(name, formFactor));
        if (name.Length > 0) Names[id] = info; // never remember a failed read
        return info;
    }

    static (string Name, bool Headphones) DescribeById(string id)
    {
        if (Names.TryGetValue(id, out var known)) return known;
        try
        {
            using var en = new MMDeviceEnumerator();
            using var d = en.GetDevice(id);
            return Describe(d);
        }
        catch { return ("", false); }
    }

    // per-app volume (the app that's playing media) ----------------------------------------------

    // Everything here runs on background threads with its own device handle (Core Audio is free-threaded),
    // so opening the control center or dragging the slider never waits on the audio service.
    // ───────────── mixer ─────────────
    readonly object _mixGate = new();
    MMDeviceEnumerator? _mixEnum;
    MMDevice? _mixDevice;
    readonly Dictionary<string, List<AudioSessionControl>> _mix = new(StringComparer.OrdinalIgnoreCase);
    readonly System.Collections.Concurrent.ConcurrentDictionary<string, float> _mixPending = new();
    int _mixBusy;
    // Opening, refreshing and closing queue work on different pool threads.
    // An old close must never release a newer view's live volume controls.
    int _mixRequest;

    /// <summary>
    /// Every app with a sound session on the current output (one entry per app, however many sessions it has),
    /// plus Windows' own system sounds. Read off the UI thread; the sessions are kept for the volume writes.
    /// </summary>
    public Task<List<MixerApp>> MixerAppsAsync()
    {
        int request = Interlocked.Increment(ref _mixRequest);
        return Task.Run(() => ReadMixer(request));
    }

    List<MixerApp> ReadMixer(int request)
    {
        var result = new List<MixerApp>();
        lock (_mixGate)
        {
            if (request != Volatile.Read(ref _mixRequest)) return result;
            ReleaseMix();
            try
            {
                _mixEnum ??= new MMDeviceEnumerator();
                _mixDevice = _mixEnum.GetDefaultAudioEndpoint(DataFlow.Render, Role.Multimedia);
                var mgr = _mixDevice.AudioSessionManager;
                mgr.RefreshSessions();
                var sessions = mgr.Sessions;
                for (int i = 0; i < sessions.Count; i++)
                {
                    var s = sessions[i];
                    try
                    {
                        if (s.State == AudioSessionState.AudioSessionStateExpired) { s.Dispose(); continue; }
                        string key;
                        if (s.IsSystemSoundsSession) key = "system";
                        else
                        {
                            uint pid = s.GetProcessID;
                            if (pid == 0 || pid == Environment.ProcessId) { s.Dispose(); continue; }
                            key = Interop.Native.ProcessPathById(pid) ?? $"pid:{pid}";
                        }
                        if (!_mix.TryGetValue(key, out var list)) _mix[key] = list = new();
                        list.Add(s);
                    }
                    catch { try { s.Dispose(); } catch { } }
                }
                foreach (var (key, list) in _mix)
                {
                    float vol = 0; bool muted = true, active = false;
                    foreach (var s in list)
                    {
                        try
                        {
                            var sv = s.SimpleAudioVolume;
                            vol = Math.Max(vol, sv.Volume);
                            muted &= sv.Mute;
                            active |= s.State == AudioSessionState.AudioSessionStateActive;
                        }
                        catch { }
                    }
                    bool system = key == "system";
                    result.Add(new MixerApp(key, system || key.StartsWith("pid:") ? null : key, system, vol, muted, active));
                }
            }
            catch { }
        }
        return result;
    }

    /// <summary>Called continuously while a mixer slider is dragged; only each app's latest value is written.</summary>
    public void SetMixerVolume(string key, float v)
    {
        _mixPending[key] = Math.Clamp(v, 0f, 1f);
        if (Interlocked.Exchange(ref _mixBusy, 1) == 1) return;
        Task.Run(() =>
        {
            while (true)
            {
                foreach (var k in _mixPending.Keys.ToList())
                {
                    if (!_mixPending.TryRemove(k, out float level)) continue;
                    lock (_mixGate)
                    {
                        if (!_mix.TryGetValue(k, out var list)) continue;
                        foreach (var s in list)
                        {
                            try
                            {
                                var sv = s.SimpleAudioVolume;
                                sv.Volume = level;
                                if (sv.Mute && level > 0) sv.Mute = false; // dragging up unmutes, like Windows' own mixer
                            }
                            catch { }
                        }
                    }
                }
                Interlocked.Exchange(ref _mixBusy, 0);
                if (_mixPending.IsEmpty || Interlocked.Exchange(ref _mixBusy, 1) == 1) return;
            }
        });
    }

    public void SetMixerMute(string key, bool mute) => Task.Run(() =>
    {
        lock (_mixGate)
            if (_mix.TryGetValue(key, out var list))
                foreach (var s in list) try { s.SimpleAudioVolume.Mute = mute; } catch { }
    });

    /// <summary>The mixer was closed: let go of the sessions.</summary>
    public void ReleaseMixer()
    {
        int request = Interlocked.Increment(ref _mixRequest);
        _ = Task.Run(() =>
        {
            lock (_mixGate)
                if (request == Volatile.Read(ref _mixRequest)) ReleaseMix();
        });
    }

    void ReleaseMix()
    {
        foreach (var list in _mix.Values)
            foreach (var s in list) try { s.Dispose(); } catch { }
        _mix.Clear();
        try { _mixDevice?.Dispose(); } catch { }
        _mixDevice = null;
    }

    readonly object _appGate = new();
    readonly List<AudioSessionControl> _appSessions = new();
    MMDeviceEnumerator? _appEnum;
    MMDevice? _appDevice;
    sealed record VolumeChange(string Player, float Level);
    VolumeChange? _appPending;
    int _appBusy;
    string? _appOwner;
    volatile string? _requestedPlayer;

    internal static bool MatchesPlayer(string? player, string? requested, string? owner) =>
        !string.IsNullOrWhiteSpace(player) && player == requested && player == owner;

    /// <summary>
    /// Finds the audio sessions of the app behind a media session (Spotify, a browser, Media Player...).
    /// Returns its volume 0–1, or null when it has no sound session on the current output.
    /// </summary>
    public Task<float?> FindAppVolumeAsync(string? mediaAppId)
    {
        _requestedPlayer = mediaAppId;
        return Task.Run(() => FindAppVolume(mediaAppId));
    }

    float? FindAppVolume(string? mediaAppId)
    {
        lock (_appGate)
        {
            // A slower lookup from a previous player must not replace the live sessions.
            if (mediaAppId != _requestedPlayer) return null;
            ReleaseAppSessions();
            _appOwner = mediaAppId;
            var keys = AppKeys(mediaAppId);
            if (keys.Count == 0) return (float?)null;
            try
            {
                _appEnum ??= new MMDeviceEnumerator();
                _appDevice = _appEnum.GetDefaultAudioEndpoint(DataFlow.Render, Role.Multimedia);
                var mgr = _appDevice.AudioSessionManager;
                mgr.RefreshSessions();
                var sessions = mgr.Sessions;
                for (int i = 0; i < sessions.Count; i++)
                {
                    var s = sessions[i];
                    bool match = false;
                    try
                    {
                        if (!s.IsSystemSoundsSession)
                        {
                            string id = s.GetSessionIdentifier ?? "";
                            string path = Interop.Native.ProcessPathById(s.GetProcessID) ?? "";
                            match = keys.Any(k => id.Contains(k, StringComparison.OrdinalIgnoreCase) || path.Contains(k, StringComparison.OrdinalIgnoreCase));
                        }
                    }
                    catch { }
                    if (match) _appSessions.Add(s); else s.Dispose();
                }
            }
            catch { }

            // the loudest of its sessions
            float? v = null;
            foreach (var s in _appSessions)
                try { var sv = s.SimpleAudioVolume; float x = sv.Mute ? 0 : sv.Volume; v = Math.Max(v ?? 0, x); } catch { }
            return v;
        }
    }

    /// <summary>
    /// How loud the media app (found by <see cref="FindAppVolumeAsync"/>) sounds right now, 0–1. A browser with several
    /// tabs tells Windows about one tab only, which may be paused while another plays: this is what's really heard.
    /// Call off the UI thread.
    /// </summary>
    public float AppPeak()
    {
        lock (_appGate)
        {
            float peak = 0;
            foreach (var s in _appSessions)
                try { peak = Math.Max(peak, s.AudioMeterInformation.MasterPeakValue); } catch { }
            return peak;
        }
    }

    /// <summary>Called continuously while dragging; only the latest value is ever written.</summary>
    public void SetAppVolume(string? player, float v)
    {
        if (string.IsNullOrWhiteSpace(player) || player != _requestedPlayer || !float.IsFinite(v)) return;
        Interlocked.Exchange(ref _appPending, new VolumeChange(player, Math.Clamp(v, 0f, 1f)));
        if (Interlocked.Exchange(ref _appBusy, 1) == 1) return;
        Task.Run(() =>
        {
            while (true)
            {
                if (Interlocked.Exchange(ref _appPending, null) is { } change)
                {
                    float level = change.Level;
                    lock (_appGate)
                    {
                        if (!MatchesPlayer(change.Player, _requestedPlayer, _appOwner)) continue;
                        foreach (var s in _appSessions)
                        {
                            try
                            {
                                var sv = s.SimpleAudioVolume;
                                sv.Volume = level;
                                if (sv.Mute && level > 0) sv.Mute = false;
                            }
                            catch { }
                        }
                    }
                    continue;
                }
                Interlocked.Exchange(ref _appBusy, 0);
                // a value may have arrived between the check and releasing the flag
                if (Volatile.Read(ref _appPending) == null || Interlocked.Exchange(ref _appBusy, 1) == 1) return;
            }
        });
    }

    void ReleaseAppSessions()
    {
        foreach (var s in _appSessions) try { s.Dispose(); } catch { }
        _appSessions.Clear();
        try { _appDevice?.Dispose(); } catch { }
        _appDevice = null;
    }

    /// <summary>What to look for in an audio session's id / exe path for a media app id.</summary>
    static List<string> AppKeys(string? appId)
    {
        var keys = new List<string>();
        if (string.IsNullOrWhiteSpace(appId)) return keys;
        int bang = appId.IndexOf('!');
        if (bang > 0)
        {
            // Store app ("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"): its exe lives in a folder named after the package
            string family = appId[..bang];
            int us = family.IndexOf('_');
            keys.Add((us > 0 ? family[..us] : family) + "_");
            return keys;
        }
        string exe = appId.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) ? appId : appId + ".exe";
        // browsers report a short name; Firefox reports a hash of its install folder
        if (appId.Equals("MSEdge", StringComparison.OrdinalIgnoreCase)) exe = "msedge.exe";
        else if (appId.Length == 16 && appId.All(Uri.IsHexDigit)) exe = "firefox.exe";
        keys.Add("\\" + Path.GetFileName(exe));
        return keys;
    }

    // IMMNotificationClient ------------------------------------------------------------------
    public void OnDefaultDeviceChanged(DataFlow flow, Role role, string defaultDeviceId)
    {
        if (flow == DataFlow.Render && role == Role.Multimedia) { SoundOut.DeviceChanged(); _ui.InvokeAsync(() => BindOutput(notify: true)); } // Pixo's sounds follow to the new output
        else if (flow == DataFlow.Capture && role == Role.Console) _ui.InvokeAsync(() => BindMic(notify: true));
        else return;
        RefreshDevices();
    }
    public void OnDeviceStateChanged(string deviceId, DeviceState newState) => RefreshDevices();
    public void OnDeviceAdded(string pwstrDeviceId) => RefreshDevices();
    public void OnDeviceRemoved(string deviceId) => RefreshDevices();
    public void OnPropertyValueChanged(string pwstrDeviceId, PropertyKey key) { }

    // Undocumented but long-stable interface Windows' own sound settings use to change the default device.
    [ComImport, Guid("f8679f50-850a-41cf-9c72-430f290290c8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IPolicyConfig
    {
        [PreserveSig] int GetMixFormat();
        [PreserveSig] int GetDeviceFormat();
        [PreserveSig] int ResetDeviceFormat();
        [PreserveSig] int SetDeviceFormat();
        [PreserveSig] int GetProcessingPeriod();
        [PreserveSig] int SetProcessingPeriod();
        [PreserveSig] int GetShareMode();
        [PreserveSig] int SetShareMode();
        [PreserveSig] int GetPropertyValue();
        [PreserveSig] int SetPropertyValue();
        [PreserveSig] int SetDefaultEndpoint([MarshalAs(UnmanagedType.LPWStr)] string deviceId, int role);
        [PreserveSig] int SetEndpointVisibility();
    }

    [ComImport, Guid("870af99c-171d-4f9e-af0d-e63df40c2bc9")]
    class PolicyConfigClient { }
}
