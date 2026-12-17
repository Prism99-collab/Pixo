using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Shapes;
using System.Windows.Threading;
using DynamicNotch.Services;
using static DynamicNotch.Interop.Native;

namespace DynamicNotch;

/// <summary>
/// Live call activity: while a calling app (Discord, Teams, Zoom, WhatsApp, a browser for Meet...) holds the
/// microphone, the notch becomes a call pill with the app's icon, a running timer and bars that move with
/// your voice. The control center shows a call card with a big mute button and "back to the call".
/// </summary>
public partial class NotchWindow
{
    sealed record CallState(string Key, string Name, ImageSource? Icon, string? Path, DateTime Started);

    CallState? _call;
    bool _callBarsOn;
    readonly DispatcherTimer _callTick = new(DispatcherPriority.Normal) { Interval = TimeSpan.FromSeconds(1) };
    readonly double[] _callLevel = new double[9];
    double _voice;

    bool OnCall => _call != null;

    void WireCall()
    {
        _privacy.Changed += () => { PaceCallWatch(); OnCallCheck(); };
        _callWatch.Tick += (_, _) =>
        {
            PaceCallWatch();
            OnCallCheck();
        };
        _callWatch.Start();
        _audio.MicChanged += () => { if (OnCall && _page == CallsPage && _mode == Mode.Expanded) UpdateCallsPage(); if (OnCall) { UpdateCallUi(); if (_mode == Mode.Activity) UpdateActivityContent(); UpdateRim(); UpdateSlimGlow(); UpdatePanelTint(); } };
        _callTick.Tick += (_, _) =>
        {
            // the next tick just after the next whole second of the call: a timer that drifts shows one second twice
            // and then skips one
            if (_call != null)
            {
                double ms = (DateTime.UtcNow - _call.Started).TotalMilliseconds % 1000;
                _callTick.Interval = TimeSpan.FromMilliseconds(1000 - ms + 30);
            }
            if (_mode == Mode.Activity && CurrentActivity == LiveActivity.Call) UpdateActivityContent();
            else if (_secondShown == LiveActivity.Call) { FillSecond(LiveActivity.Call); PlaceSecond(); }
            if (_slotLShown == LiveActivity.Call || _slotRThird == LiveActivity.Call) UpdateSecond(); // inside the island's slot: its text follows too
            if (_mode == Mode.Expanded && _page == 0) UpdateCallUi();
            if (_mode == Mode.Expanded && _page == CallsPage) UpdateCallsPage();
        };
        CallMuteBtn.Click += (_, _) =>
        {
            bool mute = !CallMuted;
            _ = SetCallMutedAsync(mute);
            UpdateCallUi();
            // a squeeze on the button, and the notch's rim answers in the new state's colour
            var pop = new DoubleAnimation(0.86, 1, TimeSpan.FromMilliseconds(420)) { EasingFunction = new Controls.SpringEase { Damping = 0.5 } };
            if (CallMuteBtn.RenderTransform is not ScaleTransform st) { CallMuteBtn.RenderTransformOrigin = new Point(0.5, 0.5); CallMuteBtn.RenderTransform = st = new ScaleTransform(); }
            st.BeginAnimation(ScaleTransform.ScaleXProperty, pop);
            st.BeginAnimation(ScaleTransform.ScaleYProperty, pop);
            FlashRim(((SolidColorBrush)(mute ? Red : Green)).Color);
        };
        CallBackBtn.Click += async (_, _) => { await BackToCallAsync(); Collapse(); };
        for (int i = 0; i < _callLevel.Length; i++)
        {
            _callLevel[i] = 0.2;
            CallVoice.Children.Add(new Rectangle
            {
                Width = 3, Height = 14, RadiusX = 1.5, RadiusY = 1.5, Margin = new Thickness(0, 0, 3, 0), Fill = Green,
                VerticalAlignment = VerticalAlignment.Center, RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = new ScaleTransform(1, 0.2),
            });
        }
        foreach (var r in CallBars.Children.OfType<Rectangle>())
        {
            r.RenderTransformOrigin = new Point(0.5, 0.5);
            r.RenderTransform = new ScaleTransform(1, 0.25);
        }
    }

    // apps whose use of the microphone means "a call" (a browser: Meet, Teams web, Discord web...), by the program's own name
    static bool IsCallApp(string key) => CallText.IsCallProgram(key);

    int _callHits, _callMisses;
    bool _callChecking;
    readonly DispatcherTimer _callWatch = new(DispatcherPriority.Background) { Interval = TimeSpan.FromSeconds(2.5) };

    /// <summary>
    /// How often the capture streams are read. Reading them means going through every microphone's sound sessions,
    /// so it's only done briskly when a call can actually be starting or ending: on a call, or while Windows says some
    /// app holds a microphone. Otherwise (and while nobody can see the notch) a slow look every 15 s is kept as a safety
    /// net, for setups where Windows' microphone indicator doesn't see the app; the indicator changing still checks at
    /// once and brings the brisk pace back.
    /// </summary>
    void PaceCallWatch()
    {
        // brisk on a call, while an app holds the mic, or after a first hit (a call needs two in a row: the second
        // one shouldn't wait the slow pace)
        double s = OnCall || _callHits > 0 || (_privacy.MicInUse && !Unseen) ? (Eco ? 5 : 2.5) : 15;
        var pace = TimeSpan.FromSeconds(s);
        if (_callWatch.Interval != pace) _callWatch.Interval = pace; // (setting it restarts the wait, so only when it changes)
    }

    /// <summary>
    /// Is a calling app recording from a microphone? Asked of Windows' audio engine (every active capture
    /// stream, so it works behind virtual mics too) when the privacy indicator changes and every couple of
    /// seconds. A call starts after two checks in a row (not a quick voice search) and ends after two misses.
    /// </summary>
    async void OnCallCheck()
    {
        if (_callChecking) return;
        _callChecking = true;
        try
        {
            var apps = await AudioService.ActiveCaptureAppsAsync();
            var calling = apps.Where(IsCallApp).ToList();
            if (_call != null && calling.Any(p => string.Equals(p, _call.Key, StringComparison.OrdinalIgnoreCase))) { _callMisses = 0; return; }
            // a call also plays the other side (a running sound stream, even in silence); recording a voice message or
            // testing the microphone in the app's settings doesn't, and isn't a call
            string? path = null;
            foreach (var p in calling)
                if (!p.Contains('\\') || await AudioService.AppPlaysAsync(p)) { path = p; break; }
            if (path != null)
            {
                _callMisses = 0;
                if (++_callHits >= 2) { _callHits = 0; await StartCallAsync(path); }
                PaceCallWatch(); // (a first hit: the next look comes quickly)
            }
            else
            {
                _callHits = 0;
                if (_call != null && ++_callMisses >= 2) { _callMisses = 0; EndCall(); }
            }
        }
        finally { _callChecking = false; }
    }

    async Task StartCallAsync(string key)
    {
        bool packaged = !key.Contains('\\');
        // Store apps are known by their package ("MSTeams_8wekyb3d8bbwe"): find the running exe from its folder
        string[] parts = packaged ? key.Split('_', StringSplitOptions.RemoveEmptyEntries) : Array.Empty<string>();
        var (_, path) = await Task.Run(() => FindAppWindow(p => packaged
            ? parts.All(part => p.Contains(part, StringComparison.OrdinalIgnoreCase))
            : string.Equals(p, key, StringComparison.OrdinalIgnoreCase)));
        path ??= packaged ? null : key;
        var (name, icon) = await DescribeAppAsync(path);
        if (path == null) name = packaged ? parts.FirstOrDefault()?.Split('.').Last() ?? "Call" : System.IO.Path.GetFileNameWithoutExtension(key);

        bool switched = _call != null;
        bool answered = !switched && (Ringing || (DateTime.UtcNow - _answeredAt).TotalSeconds < 20 || (DateTime.UtcNow - _ringEndedAt).TotalSeconds < 20);
        if (!switched) { ResetPriority(); StopRinging(); } // a new call takes the front; the ringing is over
        var previous = _call;
        _call = new CallState(key, name, icon, path, switched ? _call!.Started : DateTime.UtcNow);
        var startedCall = _call;
        _callTick.Start();
        if (!switched) LearnCallPlace(_call); // which conversation it's in (NotchWindow.ChatSend)
        RefreshPrivacyStatus(); UpdatePrivacyBubble(); // the status line's mic shows on a call
        UpdateCallUi();
        RefreshBase();
        if (previous != null)
        {
            ResetCallControls(previous);
            BuildCallButtons();
            _ = FindCallMixAsync();
            if (_settings.CallQuietOthers) _ = SetQuietOthersAsync(true);
            UpdateCallsPage();
            return;
        }
        OnCallBegan();
        RememberCallPeople(); // who it's with, from the call window's title
        AppLog.Write($"call started: {name}");
        // End call works in any app: its own leave button, else its shortcut, else its window (NotchWindow.CallsLeave)
        var endLook = !_settings.CallButtons ? null : new ToastLook(null, null, null, 0, null, null, null, new List<CardAction>
        {
            new("", Loc.T("End call"), () => { if (!_leaving && ReferenceEquals(startedCall, _call)) { _leaving = true; _ = LeaveCallAsync(); } }, Primary: true, Tone: Color.FromRgb(0xFF, 0x45, 0x3A)),
            new("", Loc.T("Calls page"), () => ExpandTo(CallsPage)),
        }, null);
        if ((DateTime.Now - System.Diagnostics.Process.GetCurrentProcess().StartTime).TotalSeconds < 20) return; // already going when Pixo started: nothing to tell
        // answered from its ring: the ring card was the notice, the call shows in the closed notch now (no second card)
        if (answered) { if (_cyber) CyberGlitch(strong: false); return; }
        ShowOsd("call", icon == null ? "" : null, null, Loc.T("On a call"), name, null, art: icon, glyphBrush: Green,
            seconds: endLook != null ? 3.5 : 2.4, motion: Motion.Pulse, onClick: () => ExpandTo(0), look: endLook);
        After(320, () => { if (_mode == Mode.Osd && _osd?.Kind == "call") { CardOpen(); ApplyShape(); } }); // End call is there from the start
    }

    void EndCall()
    {
        var call = _call!;
        _call = null;
        _callTick.Stop();
        RefreshPrivacyStatus(); UpdatePrivacyBubble(); // (the status line's mic goes with it)
        ResetPriority();
        var length = DateTime.UtcNow - call.Started;
        AppLog.Write($"call ended: {call.Name} after {length:hh\\:mm\\:ss}");
        UpdateCallUi();
        RefreshBase();
        OnCallFinished(call, length);
        ShowOsd("call-end", call.Icon == null ? "" : null, null, $"Call ended · {FormatTimer(length)}", call.Name, null,
            art: call.Icon, seconds: 2.4, prio: Prio.Low);
    }

    async Task BackToCallAsync()
    {
        if (_call is not { } call) return;
        bool packaged = call.Path == null || !call.Key.Contains('\\');
        string[] parts = call.Key.Split('_', StringSplitOptions.RemoveEmptyEntries);
        var (hwnd, _) = await Task.Run(() => FindAppWindow(p => call.Path != null
            ? string.Equals(p, call.Path, StringComparison.OrdinalIgnoreCase)
            : parts.All(part => p.Contains(part, StringComparison.OrdinalIgnoreCase))));
        if (!ReferenceEquals(call, _call)) return;
        if (hwnd != IntPtr.Zero) FocusWindow(hwnd);
        else Tremble(((SolidColorBrush)Red).Color); // the call's window is gone
    }

    // ───────────────────────────── what's shown ─────────────────────────────

    Brush CallBrush => CallMuted ? Red : Green;

    /// <summary>The compact call pill: icon + live dot on the left, voice bars and the timer on the right.</summary>
    void FillCallPill()
    {
        if (_call is not { } call) return;
        var brush = CallBrush;
        ActGlyph.Visibility = call.Icon == null ? Visibility.Visible : Visibility.Collapsed;
        ActGlyph.Text = CallMuted ? "" : "";
        ActGlyph.Foreground = brush;
        CallArtHost.Visibility = call.Icon != null ? Visibility.Visible : Visibility.Collapsed;
        if (call.Icon != null) CallArt.Background = IconBrush(call.Icon);
        CallDot.Fill = brush;
        CallBars.Visibility = Visibility.Visible;
        foreach (var r in CallBars.Children.OfType<Rectangle>()) r.Fill = brush;
        ActText.Foreground = brush;
        SetDigits(ActText, FormatTimer(DateTime.UtcNow - call.Started));
    }

    /// <summary>Back to the plain activity look (timer, download, focus).</summary>
    void ResetCallPill()
    {
        CallArtHost.Visibility = Visibility.Collapsed;
        CallBars.Visibility = Visibility.Collapsed;
        ActGlyph.Visibility = Visibility.Visible;
    }

    /// <summary>The call card on Home, and whether the voice meter needs to run.</summary>
    void UpdateCallUi()
    {
        bool on = OnCall;
        if (!CardFlipping) ApplyCardVisibility();
        if (on && _call is { } call)
        {
            var brush = CallBrush;
            CallCardArt.Background = call.Icon != null ? IconBrush(call.Icon) : new SolidColorBrush(Color.FromRgb(0x1E, 0x1E, 0x21));
            CallTitle.Text = call.Name;
            CallSub.Text = $"{Loc.T(CallMuted ? "Muted" : "On a call")} · {FormatTimer(DateTime.UtcNow - call.Started)}";
            CallCardDot.Fill = brush;
            CallRing.BorderBrush = brush;
            foreach (var r in CallVoice.Children.OfType<Rectangle>()) r.Fill = brush;
            CallMuteBg.Fill = CallMuted ? Red : (Brush)FindResource("Tile");
            CallMuteGlyph.Text = CallMuted ? "" : "";
            CallMuteGlyph.Foreground = CallMuted ? Brushes.Black : Brushes.White;
            CallMuteBtn.ToolTip = CallMuted ? "Unmute the call" : "Mute the call (the notch still hears you)";
        }
        bool bars = on && !Eco && !Unseen && ((_mode == Mode.Activity && CurrentActivity == LiveActivity.Call) || (_mode == Mode.Expanded && _page == 0)); // (hidden over a full-screen app: nothing to draw)
        if (bars != _callBarsOn) { _callBarsOn = bars; UpdateMeter(); }
    }

    bool _callQuietDrawn;

    /// <summary>Called by the shared ~30 Hz meter: your voice moves the bars, the ring, and the slim glow.</summary>
    void OnCallMeter()
    {
        if (!_audio.TryGetMicPeak(out float peak)) return;
        _voice += (Math.Clamp(Math.Sqrt(CallMuted ? 0 : peak) * 1.5, 0, 1) - _voice) * 0.35;
        double t = Environment.TickCount64 / 1000.0;
        // quiet (nobody talking, or muted): the bars settle once and then rest; nothing is redrawn until a voice comes
        bool quiet = _voice < 0.03;
        if (quiet && _callQuietDrawn) return;
        _callQuietDrawn = quiet && _voice < 0.005;
        if (_mode == Mode.Activity)
        {
            int i = 0;
            foreach (var r in CallBars.Children.OfType<Rectangle>())
            {
                double shape = 0.75 + 0.25 * Math.Sin(t * (6.1 + i * 2.3) + i * 1.7);
                double target = 0.25 + 0.75 * _voice * shape;
                var st = (ScaleTransform)r.RenderTransform;
                if (Math.Abs(st.ScaleY - target) > 0.01) st.ScaleY = st.ScaleY + (target - st.ScaleY) * 0.6;
                i++;
            }
        }
        if (_mode == Mode.Expanded)
        {
            // a little "spoken" waveform: centre bars tallest, each with its own wobble
            for (int i = 0; i < _callLevel.Length; i++)
            {
                double centre = 1 - Math.Abs(i - (_callLevel.Length - 1) / 2.0) / _callLevel.Length;
                double target = 0.18 + 0.82 * _voice * centre * (0.7 + 0.3 * Math.Sin(t * (5 + i * 1.3) + i));
                _callLevel[i] += (target - _callLevel[i]) * (target > _callLevel[i] ? 0.65 : 0.25);
                var st = (ScaleTransform)((Rectangle)CallVoice.Children[i]).RenderTransform;
                if (Math.Abs(st.ScaleY - _callLevel[i]) > 0.01) st.ScaleY = _callLevel[i];
            }
            double ring = 0.3 + 0.7 * _voice;
            if (Math.Abs(CallRing.Opacity - ring) > 0.02) CallRing.Opacity = ring;
        }
    }
}
