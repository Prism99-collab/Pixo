using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Shapes;
using System.Windows.Threading;
using DynamicNotch.Controls;
using DynamicNotch.Services;
using Microsoft.Win32;
using static DynamicNotch.Interop.Native;

namespace DynamicNotch;

/// <summary>
/// Core of the notch: the shape state machine, spring animations, click-through, hover / hotkey and
/// window-level system messages. Pages, alerts and the home view live in the other partial files.
/// </summary>
public partial class NotchWindow : Window
{
    enum Mode { Idle, Slim, Media, Activity, Osd, Expanded, Drop, Game }

    // Shapes, in device-independent pixels (rendered crisply at the monitor's real DPI).
    static Size IdleSize = new(150, 26); // (its size is yours to pick: NotchWindow.NotchSize)
    static double IdleRadius => IdleSize.Height / 2;
    static Size SlimSize = new(118, 6); // (the line's size is yours too: NotchWindow.NotchSize)
    static double SlimRadius => SlimSize.Height / 2;
    static Size MediaSize = new(252, 30), ActivitySize = new(230, 30); // (they follow your size: NotchWindow.NotchSize)
    static double MediaRadius => MediaSize.Height / 2;
    // the drop zone: wider when it holds both the Toolbox and Pixo next to the shelf (NotchWindow.Toolbox)
    Size DropSize => new(DropToolOn && _settings.AiChat ? 520 : 440, 92);
    static readonly Size ExpandedSize = new(440, 272),
        GameSize = new(54, 18); // in a game: just the frame rate, as small as it can be
    const double ExpandedRadius = 30, DropRadius = 28;
    const int HotkeyId = 0x4E01;

    readonly Settings _settings;
    readonly MediaService _media;
    readonly WebMediaLink _webLink;
    readonly AudioService _audio;
    readonly RadioService _radio;
    readonly BluetoothService _bt;
    readonly BrightnessService _bri;
    readonly MonitorBrightnessService _extBri;
    readonly PowerService _power;
    readonly FocusService _focus;
    readonly PrivacyService _privacy;
    readonly FilesService _files;
    readonly NotificationService _notifications;
    readonly NotificationSoundService _notificationSound = new();
    readonly SystemMonitor _monitor = new();

    IntPtr _hwnd;
    double _scale = 1;
    int _winLeft, _winTop, _winW;
    uint _shellMsg;
    RECT _mon;

    Mode _mode = Mode.Slim;
    bool _hidden, _clickThrough = true, _overWindow, _eqRunning;
    FrameworkElement? _activePanel;
    Size _osdSize = new(300, 36);

    readonly DispatcherTimer _poll, _osdTimer, _tick;
    readonly Rectangle[] _eqBars;
    DateTime _lastPoll = DateTime.UtcNow, _expandedAt;
    double _dwell, _leave;
    bool _byHotkey, _entered;
    int _pollCount;
    WinEventDelegate? _winEventProc, _alertEventProc;
    IntPtr _winEventHook, _alertEventHook;

    public static readonly DependencyProperty RadiusProperty = DependencyProperty.Register(
        nameof(Radius), typeof(double), typeof(NotchWindow), new PropertyMetadata(3.0, (d, _) => ((NotchWindow)d).ApplyRadius()));

    public double Radius { get => (double)GetValue(RadiusProperty); set => SetValue(RadiusProperty, value); }

    public NotchWindow(Settings settings)
    {
        _settings = settings;
        NotifHistory.KeepDays = () => settings.NotifKeepDays; // (before anything reads the history: what's older goes then)
        InitializeComponent();
        if (Composed) AllowsTransparency = false; // (drawn straight by the graphics card: see OnSourceInitialized)
        LocTiles();
        Localized(ClipTitle, "Clipboard");
        Localized(ClipEmpty, ClipEmpty.Text);

        _media = new MediaService(Dispatcher);
        _webLink = new WebMediaLink(Dispatcher);
        _audio = new AudioService(Dispatcher);
        _radio = new RadioService(Dispatcher);
        _bt = new BluetoothService(Dispatcher);
        _bri = new BrightnessService(Dispatcher);
        _extBri = new MonitorBrightnessService(Dispatcher);
        _power = new PowerService(Dispatcher);
        _focus = new FocusService(Dispatcher);
        _privacy = new PrivacyService(Dispatcher);
        _files = new FilesService(Dispatcher);
        _devices = new DeviceBatteryService(Dispatcher);
        _notifications = new NotificationService(Dispatcher);

        foreach (var p in new FrameworkElement[] { CompactMedia, CompactActivity, Osd, Expanded, DropPanel, GamePanel })
        {
            p.RenderTransformOrigin = new Point(0.5, 0);
            p.RenderTransform = new ScaleTransform(1, 1);
        }
        _eqBars = Eq.Children.OfType<Rectangle>().ToArray(); // their height is set directly (NotchWindow.Home: OnMeter)

        // ~16 checks a second: a few cheap Win32 calls, nothing is redrawn unless something changes
        // Normal priority: the edge check keeps its rhythm even while frames are rendering (Background could lag)
        _poll = new DispatcherTimer(DispatcherPriority.Normal) { Interval = TimeSpan.FromMilliseconds(60) };
        _poll.Tick += OnPoll;
        _osdTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1.6) };
        _tick = new DispatcherTimer(DispatcherPriority.Background) { Interval = TimeSpan.FromSeconds(1) };
        _tick.Tick += (_, _) => RefreshClockAndProgress();

        Root.RenderTransform = _leanShift;
        _lean.Configure(SpringStyle.Peek);
        Pill.SizeChanged += (_, _) => { UpdateClip(); PlacePrivacyBubble(); PlaceSecond(); };
        SecondBubble.SizeChanged += (_, _) => PlaceSecond();
        PrivacyBubble.SizeChanged += (_, _) => PlacePrivacyBubble();
        SourceInitialized += OnSourceInitialized;
        if (FrameLog != null) LayoutUpdated += (_, _) => { if (_animating) _layouts++; };
        Loaded += async (_, _) => await InitServicesAsync();
        Loaded += (_, _) => After(4000, WarmExpanded);
        Loaded += (_, _) => After(5500, WarmNextPage);
        Loaded += (_, _) => { if (_settings.HideFromCapture) CaptureGuard.Set(true); WireScriptNotices(); WirePanelScale(); ApplyUserFont(); ApplyTextSharpness(); }; // (Services/CaptureGuard, NotchWindow.ScriptNotices)
        Loaded += (_, _) => After(12000, TellFileTroubles); // saved data that couldn't be read: said once (NotchWindow.SaveAll)
        // a note being written is kept even if Windows shuts down or Pixo closes within its half second (NotchWindow.Notes)
        Loaded += (_, _) =>
        {
            if (Application.Current is { } app) app.SessionEnding += (_, _) => SaveEverythingNow(); // everything you keep, not just notes (NotchWindow.SaveAll)
            Dispatcher.ShutdownStarted += (_, _) => SaveEverythingNow();
        };

        // each feature starts on its own: one that can't (no Bluetooth radio, no battery, no audio device on
        // this PC...) is logged and skipped, and the notch still comes up
        Safe(nameof(WireHome), WireHome);
        Safe(nameof(WirePages), WirePages);
        Safe(nameof(WireAlerts), WireAlerts);
        Safe(nameof(WireAlertCard), WireAlertCard);
        Safe(nameof(WireSmart), WireSmart);
        Safe(nameof(WireAwareness), WireAwareness);
        Safe(nameof(WireShelf), WireShelf);
        Safe(nameof(WireCall), WireCall);
        Safe(nameof(WireTips), WireTips);
        Safe(nameof(WireBatteryTip), WireBatteryTip);
        Safe(nameof(WirePriority), WirePriority);
        // (the old System page's download card isn't wired any more: that page left the strip, and its endless
        // animations kept running on a card nobody could see; the System page shows downloads itself now)
        Safe(nameof(WireTouch), WireTouch);
        Safe(nameof(WireGame), WireGame);
        Safe(nameof(WireMixer), WireMixer);
        Safe(nameof(WireLock), WireLock);
        Safe(nameof(WireCyber), WireCyber);
        Safe(nameof(WireStrain), WireStrain);
        Safe(nameof(WireHolo), WireHolo);
        Safe(nameof(WireGlide), WireGlide);
        Safe(nameof(ApplyFpsScale), ApplyFpsScale);
        Safe(nameof(WireDesktopIcons), WireDesktopIcons);
        Safe(nameof(WireStrainLog), WireStrainLog);
        Safe(nameof(WireCompanion), WireCompanion);
        Safe(nameof(WireFace), WireFace);
        Safe(nameof(WireHeader), WireHeader);
        Safe(nameof(WireFeel), WireFeel);
        Safe(nameof(WireFaceTips), WireFaceTips);
        Safe(nameof(WireIsland), WireIsland); // at rest it floats below the edge (NotchWindow.Island)
        Safe(nameof(WireSongFind), WireSongFind);
        Safe(nameof(WireRadioSheet), WireRadioSheet); // hold Wi-Fi / Bluetooth for networks and devices (NotchWindow.RadioSheet) // "what's this song?" on Home (NotchWindow.SongFind)
        Safe(nameof(WireTextBoxes), WireTextBoxes);
        Safe(nameof(WireFaceCompanion), WireFaceCompanion); // the face comes down to visit (NotchWindow.FaceCompanion) // every box: the keyboard on click, a right-click Cut / Copy / Paste
        Safe(nameof(StyleArtDisc), StyleArtDisc); // the cover is a record in every theme (NotchWindow.Disc)
        Safe(nameof(WireLauncher), WireLauncher);
        Safe(nameof(ApplyCustomColors), ApplyCustomColors); // your colours from the Colors page
        Safe(nameof(WireColors), WireColors);
        Safe(nameof(WireDevices), WireDevices);
        Safe(nameof(WireRinging), WireRinging);
    }

    /// <summary>DYNAMICNOTCH_STARTLOG=1: each startup step's time (and the process's CPU) in app.log, to find what's heavy.</summary>
    static readonly bool StartLog = Environment.GetEnvironmentVariable("DYNAMICNOTCH_STARTLOG") == "1";

    static void Safe(string what, Action action)
    {
        var sw = StartLog ? System.Diagnostics.Stopwatch.StartNew() : null;
        var cpu = StartLog ? System.Diagnostics.Process.GetCurrentProcess().TotalProcessorTime : default;
        try { action(); }
        catch (Exception ex) { Services.AppLog.Write($"startup: {what} skipped: {ex.GetBaseException().Message}"); }
        if (sw != null && sw.ElapsedMilliseconds >= 15) Services.AppLog.Write($"startlog: {what} {sw.ElapsedMilliseconds} ms (cpu {(System.Diagnostics.Process.GetCurrentProcess().TotalProcessorTime - cpu).TotalMilliseconds:0} ms, all threads)");
    }

    static async Task SafeAsync(string what, Func<Task> action)
    {
        var sw = StartLog ? System.Diagnostics.Stopwatch.StartNew() : null;
        try { await action(); }
        catch (Exception ex) { Services.AppLog.Write($"startup: {what} skipped: {ex.GetBaseException().Message}"); }
        if (sw != null && sw.ElapsedMilliseconds >= 15) Services.AppLog.Write($"startlog: {what} {sw.ElapsedMilliseconds} ms (async)");
    }

    // ───────────────────────────── window plumbing ─────────────────────────────

    /// <summary>
    /// A see-through WPF window (AllowsTransparency) is copied out of the graphics card and handed to Windows through
    /// the processor on every frame: on a fast screen the motion can't keep the screen's pace. Composed, the window is
    /// an ordinary one whose empty parts Windows itself leaves clear (the frame extended over all of it), so each
    /// frame goes from the graphics card straight to the screen.
    /// Only with a full graphics card: drawn by the processor (no card, a remote desktop, DYNAMICNOTCH_SOFTWARE=1) the
    /// window stays the see-through kind, which is right everywhere. DYNAMICNOTCH_COMP=0 / =1 forces one or the other.
    /// </summary>
    static readonly bool Composed = Environment.GetEnvironmentVariable("DYNAMICNOTCH_COMP") switch
    {
        "0" => false,
        "1" => true,
        _ => RenderOptions.ProcessRenderMode != RenderMode.SoftwareOnly && RenderCapability.Tier >> 16 >= 2,
    };

    void ComposeWindow()
    {
        if (HwndSource.FromHwnd(_hwnd)?.CompositionTarget is { } target) target.BackgroundColor = Colors.Transparent;
        var all = new MARGINS { Left = -1, Right = -1, Top = -1, Bottom = -1 };
        DwmExtendFrameIntoClientArea(_hwnd, ref all);
        int square = 1, none = unchecked((int)0xFFFFFFFE);
        DwmSetWindowAttribute(_hwnd, 33, ref square, 4); // Windows 11: no rounded corners of its own
        DwmSetWindowAttribute(_hwnd, 34, ref none, 4);   // and no border line
        KeepLayered();
    }

    /// <summary>
    /// Layered (by a plain opacity, not per pixel) is what lets WS_EX_TRANSPARENT pass clicks to the apps underneath:
    /// without it the whole window, clear parts included, takes every click on the top of the screen. WPF takes the
    /// flag off again on its own (it isn't one of its see-through windows), so it's put back the moment the style
    /// changes, checked on every poll, and whenever click-through is set.
    /// </summary>
    void KeepLayered()
    {
        if (!Composed || _hwnd == IntPtr.Zero) return;
        long ex = GetWindowLongPtr(_hwnd, GWL_EXSTYLE).ToInt64();
        if ((ex & 0x80000) != 0) return;
        SetWindowLongPtr(_hwnd, GWL_EXSTYLE, new IntPtr(ex | 0x80000));
        SetLayeredWindowAttributes(_hwnd, 0, 255, 2);
    }

    [StructLayout(LayoutKind.Sequential)] struct MARGINS { public int Left, Right, Top, Bottom; }
    [DllImport("dwmapi.dll")] static extern int DwmExtendFrameIntoClientArea(IntPtr hwnd, ref MARGINS m);
    [DllImport("dwmapi.dll")] static extern int DwmSetWindowAttribute(IntPtr hwnd, int attr, ref int value, int size);
    [DllImport("user32.dll")] static extern bool SetLayeredWindowAttributes(IntPtr hwnd, uint key, byte alpha, uint flags);

    void OnSourceInitialized(object? sender, EventArgs e)
    {
        _hwnd = new WindowInteropHelper(this).Handle;
        HwndSource.FromHwnd(_hwnd)?.AddHook(WndProc);
        if (Composed) ComposeWindow();
        ApplyNotchSize(); // your notch size and body (NotchWindow.NotchSize)
        WireBodyOpacity();

        // never steal focus, never show in Alt+Tab, start fully click-through
        long ex = GetWindowLongPtr(_hwnd, GWL_EXSTYLE).ToInt64();
        ex = (ex | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT) & ~WS_EX_APPWINDOW;
        SetWindowLongPtr(_hwnd, GWL_EXSTYLE, new IntPtr(ex));

        ResolveDisplay();
        // Win+Alt+N (another app may already own it: the notch still opens from the top edge and the tray icon)
        if (!RegisterHotKey(_hwnd, HotkeyId, MOD_WIN | MOD_ALT | MOD_NOREPEAT, 0x4E)) Services.AppLog.Write("Win+Alt+N is taken by another app: open the notch from the top edge or its tray icon");
        ConfigureSpending();
        RegisterLauncherKey(); // Alt+Space: the notch's search
        System.Windows.Media.RenderCapability.TierChanged += (_, _) =>
        {
            _lowGraphics = null;
            if (Composed && RenderCapability.Tier >> 16 < 2 && Environment.GetEnvironmentVariable("DYNAMICNOTCH_COMP") != "1")
            {
                // the graphics card is gone (a remote desktop, a driver change): a composed window can't stay clear
                // without it, so Pixo starts again as the see-through kind
                Services.AppLog.Write("graphics changed: no graphics hardware, starting again");
                Services.AppLog.Flush();
                if (Environment.ProcessPath is { } exe) try { System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(exe, KeepAlive.RestartArg) { UseShellExecute = false }); } catch { }
                Application.Current.Shutdown();
                return;
            }
            Services.AppLog.Write($"graphics changed: {(LowGraphics ? "light motion (no graphics hardware)" : "full motion")}");
            ApplyPowerProfile();
        };
        AddClipboardFormatListener(_hwnd);
        WatchScreenState(); // the screen off: nothing drawn for nobody (NotchWindow.Away)
        StartAppTime(); // how long each app is in front, for the AI (NotchWindow.ActivityLog)
        _shellMsg = RegisterWindowMessage("SHELLHOOK");
        RegisterShellHookWindow(_hwnd);

        // called straight from Windows: an exception escaping here would end the app, so contain it
        _winEventProc = (_, _, hwnd, _, _, _, _) =>
        {
            try { CheckForeground(); OnForegroundChanged(hwnd); ToastSeenInApp(hwnd); }
            catch (Exception ex) { Services.AppLog.Write("foreground check failed: " + ex.Message); }
        };
        _winEventHook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, IntPtr.Zero, _winEventProc, 0, 0, WINEVENT_OUTOFCONTEXT);
        // any app's error / warning dialog ("Wrong password", "Access denied"...): delivered on this thread
        _alertEventProc = (_, _, hwnd, _, child, _, _) =>
        {
            try { OnAppAlert(hwnd, child); }
            catch (Exception ex) { Services.AppLog.Write("alert check failed: " + ex.Message); }
        };
        _alertEventHook = SetWinEventHook(EVENT_SYSTEM_ALERT, EVENT_SYSTEM_ALERT, IntPtr.Zero, _alertEventProc, 0, 0, WINEVENT_OUTOFCONTEXT);

        DpiChanged += (_, _) => ScheduleDisplayFit();
        RenderOptions.SetBitmapScalingMode(Expanded, BitmapScalingMode.HighQuality); // covers, icons and pictures drawn smaller than they are: smooth, not jagged or soft
        SystemEvents.DisplaySettingsChanged += OnDisplayChanged;
        SystemEvents.SessionSwitch += OnSessionSwitch;
        SystemEvents.PowerModeChanged += OnPowerMode;
        _poll.Start();
        CheckForeground();
        SetMode(BaseMode);
    }

    void OnDisplayChanged(object? s, EventArgs e) => Dispatcher.InvokeAsync(() =>
    {
        ResolveDisplay();
        CheckForeground();
        DisplaysChanged?.Invoke();
        OnScreensChanged();
        // a monitor may have been plugged in, unplugged or switched on: look again, and keep looking a little while
        _ = _extBri.RefreshAsync(MonitorInUse(), rescan: true);
        _extBri.RetryUntilFound(MonitorInUse);
    });

    /// <summary>The screen of the window you're working in.</summary>
    IntPtr MonitorInUse()
    {
        var fg = GetForegroundWindow();
        return MonitorFromWindow(fg != IntPtr.Zero && fg != _hwnd ? fg : _hwnd, MONITOR_DEFAULTTONEAREST);
    }

    void OnSessionSwitch(object? s, SessionSwitchEventArgs e)
    {
        Services.AppLog.Write($"session {e.Reason}");
        if (e.Reason is SessionSwitchReason.SessionLock or SessionSwitchReason.ConsoleDisconnect or SessionSwitchReason.RemoteDisconnect)
            Dispatcher.InvokeAsync(() => SetAway(locked: true, screenOff: _screenOff)); // nobody can see it: it rests (NotchWindow.Away)
        if (e.Reason is SessionSwitchReason.SessionUnlock or SessionSwitchReason.ConsoleConnect or SessionSwitchReason.SessionLogon)
            Dispatcher.InvokeAsync(() => { SetAway(locked: false, screenOff: _screenOff); Recover(); });
        else if (e.Reason is SessionSwitchReason.RemoteConnect)
            Dispatcher.InvokeAsync(() => SetAway(locked: false, screenOff: _screenOff)); // seen again, over remote desktop
    }

    void OnPowerMode(object? s, PowerModeChangedEventArgs e)
    {
        if (e.Mode == PowerModes.Suspend) Services.AppLog.Write("going to sleep");
        if (e.Mode == PowerModes.Resume) { Services.AppLog.Write("woke up"); Dispatcher.InvokeAsync(Recover); }
    }

    /// <summary>After unlock / wake: screens and audio devices may have changed while we were away.</summary>
    async void Recover()
    {
        try
        {
            await Task.Delay(800); // let Windows finish re-attaching displays
            ResolveDisplay();
            KeepOnTop();
            CheckForeground();
            if (_mode == Mode.Expanded) Collapse();
            else SetMode(BaseMode);
            _audio.Init();
            _ = _extBri.RefreshAsync(MonitorInUse(), rescan: true); // the monitor may still be waking up
            _extBri.RetryUntilFound(MonitorInUse);
        }
        catch (Exception ex) { Services.AppLog.Write("recover failed: " + ex.Message); }
    }

    // In a game the notch is a 54 px pill: the window shrinks around it, so each refresh of the frame rate redraws
    // a few thousand pixels instead of the whole 560 x 300 transparent window.
    // (FullWidth, FullHeight: the open panel's size decides them, NotchWindow.PanelScale)
    const double SmallWidth = 140, SmallHeight = 36;
    // (the window stays its full size when closed: shrinking it to a strip at rest and growing it back on every open
    // froze the notch 15 to 40 ms each time, a see-through window being redrawn whole when resized, and at rest with
    // music it cost more, not less: 21 % of a core against 14 % measured)
    bool _smallWindow;

    void SetSmallWindow(bool small)
    {
        if (small == _smallWindow) return;
        _smallWindow = small;
        Width = small ? Math.Max(SmallWidth, GamePillWidth + 40) : FullWidth; // wide enough for the FPS pill's extras
        Height = small ? Math.Max(SmallHeight, GamePillHeight + 18) : FullHeight + _chatExtra * _k;
        PositionWindow();
    }

    DateTime _refreshReadAt;

    void PositionWindow()
    {
        if (_hwnd == IntPtr.Zero) return;
        var display = TargetDisplay;
        // while the screen is off / locked Windows can report no display or an empty one: keep the old position
        if (display == null || display.Bounds.Width <= 0 || display.Bounds.Height <= 0) return;
        var screen = display.Bounds; // physical pixels (per-monitor DPI aware)
        // the screen may have switched between 60 and 180 Hz (asked again at most every few seconds: this runs on every
        // resize, the peek just before opening among them)
        if ((DateTime.UtcNow - _refreshReadAt).TotalSeconds > 5) { _refreshHz = RefreshRate(display.DeviceName); _refreshReadAt = DateTime.UtcNow; }
        _mon = new RECT { Left = screen.Left, Top = screen.Top, Right = screen.Right, Bottom = screen.Bottom };
        // The first move onto another screen may synchronously change the window DPI.
        // Recompute from logical dimensions, never from the previous rounded width.
        uint dpi = GetDpiForWindow(_hwnd);
        for (int pass = 0; pass < 2; pass++)
        {
            var frame = DisplayPlacement.Frame(screen.Left,screen.Top,screen.Width,Width,Height,_settings.PosX,dpi);
            (_winLeft,_winTop,_winW,_scale) = (frame.Left,frame.Top,frame.Width,frame.Scale);
            SetWindowPos(_hwnd, HWND_TOPMOST, _winLeft, _winTop, _winW, frame.Height, SWP_NOACTIVATE);
            uint current = GetDpiForWindow(_hwnd);
            if (current == dpi || current == 0) break;
            dpi = current;
        }
    }

    IntPtr WndProc(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (msg == 0x007D /* WM_STYLECHANGED */ && wParam.ToInt64() == GWL_EXSTYLE) KeepLayered();
        switch (msg)
        {
            case WM_MOUSEACTIVATE:
                handled = true;
                return new IntPtr(LauncherTakesClicks ? 1 /* MA_ACTIVATE */ : MA_NOACTIVATE);
            case WM_HOTKEY when wParam.ToInt32() == StopAiKey:
                handled = true;
                StopAssistant();
                return IntPtr.Zero;
            case WM_HOTKEY when wParam.ToInt32() == LauncherHotkeyId:
                handled = true;
                OnLauncherHotkey();
                break;
            case WM_HOTKEY when wParam.ToInt32() == HotkeyId:
                handled = true;
                if (_settings.Locked) { SetLocked(false); Expand(byHotkey: true); } // the shortcut is deliberate: it unlocks
                else if (_mode == Mode.Expanded) Collapse(); else Expand(byHotkey: true);
                break;
            case 0x00FF: // WM_INPUT: a key went down or up somewhere (the companion's typing pose); left to Windows to free
                PalKeyEvent();
                break;
            case WM_CLIPBOARDUPDATE:
                Dispatcher.InvokeAsync(OnClipboardChanged, DispatcherPriority.Background);
                break;
            case 0x0218: // WM_POWERBROADCAST: the screen went off or on (NotchWindow.Away)
                OnPowerBroadcast(wParam, lParam);
                break;
            case WM_DEVICECHANGE:
                if (wParam.ToInt32() is 0x0007 or 0x8000 or 0x8004) _devices.DeviceArrived(); // any device came or went: wireless batteries look again (Pinitor)
                OnDeviceChange(wParam.ToInt32(), lParam);
                break;
            case WM_MOUSEHWHEEL when _mode == Mode.Expanded:
                OnHorizontalWheel((short)((wParam.ToInt64() >> 16) & 0xFFFF));
                handled = true;
                break;
            default:
                if (msg == _shellMsg && _shellMsg != 0 && wParam.ToInt32() == HSHELL_FLASH) OnWindowFlash(lParam);
                break;
        }
        return IntPtr.Zero;
    }

    /// <summary>
    /// The notch takes the mouse only when it has something to offer: open, a clickable pop-up, the drop zone,
    /// or while something is being dragged toward it. Otherwise everything under it keeps working.
    /// </summary>
    void RefreshClickThrough() =>
        SetClickThrough(_settings.Locked && _mode != Mode.Expanded || !(_mode is Mode.Expanded or Mode.Drop || (_mode == Mode.Osd && _osd?.OnClick != null) || _dropArmed
            || (_touchMode && IsBase(_mode) && !_hidden))); // with a finger the notch itself takes the tap (only its own pixels)

    void SetClickThrough(bool on)
    {
        _wantThrough = on;
        // (composed: taking the mouse starts from what's under the pointer right now, not from the next poll)
        if (Composed && !on && GetCursorPos(out var p)) EmptyUnderPointer(p); else ApplyClickThrough();
    }

    bool _wantThrough = true, _overEmpty;

    /// <summary>
    /// A see-through window lets a click on its empty parts fall to the app underneath by itself; a composed one
    /// doesn't. So while the notch takes the mouse, the pointer over nothing of the notch's (the clear room around
    /// the panel) makes the whole window pass clicks, until it's back over something.
    /// </summary>
    void EmptyUnderPointer(POINT p)
    {
        if (_wantThrough) _overEmpty = false;
        else if (System.Windows.Input.Mouse.Captured == null && !IsButtonDown()) // (a drag or a held slider keeps what it had)
            try { _overEmpty = NothingAt(PointFromScreen(new Point(p.X, p.Y))); } catch { _overEmpty = false; }
        ApplyClickThrough();
    }

    /// <summary>Nothing of the notch's at this point of its window (the window's own clear backdrop doesn't count).</summary>
    bool NothingAt(Point at) => InputHitTest(at) is not { } hit || ReferenceEquals(hit, this) || hit is FrameworkElement fe && ReferenceEquals(fe.TemplatedParent, this);

    void ApplyClickThrough()
    {
        KeepLayered();
        bool on = _wantThrough || _overEmpty;
        if (on == _clickThrough || _hwnd == IntPtr.Zero) return;
        _clickThrough = on;
        long ex = GetWindowLongPtr(_hwnd, GWL_EXSTYLE).ToInt64();
        ex = on ? ex | WS_EX_TRANSPARENT : ex & ~WS_EX_TRANSPARENT;
        SetWindowLongPtr(_hwnd, GWL_EXSTYLE, new IntPtr(ex));
    }

    void KeepOnTop() => SetWindowPos(_hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);

    public void Shutdown()
    {
        _updateClock.Stop();
        _updateLifetime.Cancel();
        _poll.Stop();
        _shell?.Dispose(); // the Terminal page's PowerShell
        ScriptNotices.Listen(false, _ => { });
        StopGameTracing(); // a frame-count trace must not outlive the notch
        _bt.Stop();
        _devices.Dispose();
        _notificationSound.Dispose();
        if (_hwnd != IntPtr.Zero)
        {
            _budgetTimer.Stop();
            StopAssistant();
            if (_stopRegistered) UnregisterHotKey(_hwnd, StopAiKey);
            UnregisterHotKey(_hwnd, HotkeyId);
            UnregisterHotKey(_hwnd, LauncherHotkeyId);
            _fileIndex.SaveIfChanged();
            UpdateTypeToSearch(false);
            RemoveClipboardFormatListener(_hwnd);
            UnwatchScreenState();
            DeregisterShellHookWindow(_hwnd);
        }
        if (_winEventHook != IntPtr.Zero) UnhookWinEvent(_winEventHook);
        if (_alertEventHook != IntPtr.Zero) UnhookWinEvent(_alertEventHook);
        SystemEvents.DisplaySettingsChanged -= OnDisplayChanged;
        SystemEvents.SessionSwitch -= OnSessionSwitch;
        SystemEvents.PowerModeChanged -= OnPowerMode;
        Close();
    }

    public void OnSettingsChanged()
    {
        _eqRunning = !_eqRunning; // force refresh
        CheckForeground();
        RefreshBase();
        ApplyPowerProfile();
        SyncSettingsPage();
        ApplyShape(); // the floating island on or off
        TimerSettingsChanged(); // the timer's lengths (Settings → Pages)
    }

    /// <summary>Battery mode: on battery (or Windows battery saver) do the same job with fewer wake-ups.</summary>
    // the motion is the same on every PC: unplugged is not enough to strip it. It goes light only on a PC that really
    // can't draw it (no graphics chip, two cores, under 3 GB), or when Windows' battery saver is on (your choice to save)
    internal bool ReduceMotion => Eco || !SystemParameters.ClientAreaAnimation;
    bool Eco => LowGraphics || (_settings.EcoOnBattery && _power.HasBattery && _power.Saver);
    /// <summary>On battery: background checks run less often (what you see stays the same).</summary>
    bool SaveCpu => Eco || _power.HasBattery && !_power.PluggedIn;

    /// <summary>
    /// No graphics hardware for WPF to draw with (an old or basic GPU, a virtual machine, Remote Desktop, or hardware
    /// drawing switched off): every frame is drawn by the CPU, so the notch keeps to its light motion (the same as
    /// battery mode). Checked again whenever Windows reports the graphics changed.
    /// </summary>
    internal static bool LowGraphics => _lowGraphics ??= DetectLowGraphics();
    static bool? _lowGraphics;

    static bool DetectLowGraphics()
    {
        try
        {
            // tier 2 is a full graphics card; below it (none, or partial: no pixel shaders) every glow and blur is drawn
            // by the processor, a frame at a time
            if ((System.Windows.Media.RenderCapability.Tier >> 16) < 2) return true;
            // a weak PC: two cores or less, or under 4 GB of memory (animations would take time from the apps in use)
            if (Environment.ProcessorCount <= 2) return true;
            if (GC.GetGCMemoryInfo().TotalAvailableMemoryBytes is > 0 and < 2_900_000_000L) return true; // a 4 GB PC shows ~3.8 GB: it draws fine
            using var key = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Avalon.Graphics");
            return key?.GetValue("DisableHWAcceleration") is int v && v != 0;
        }
        catch { return false; }
    }

    void ApplyPowerProfile()
    {
        bool eco = SaveCpu;
        _notifications.SetInterval(NotificationPace(eco));
        UpdateEqualizer();
    }

    // ───────────────────────────── state machine ─────────────────────────────

    Mode BaseMode
    {
        get
        {
            // over a window's tabs / title bar: step aside into the slim bar; a glowing line shows what's live
            // (a game is the exception: the frame rate stays, in its own tiny pill)
            if (CurrentActivity == LiveActivity.Game) return Mode.Game;
            if (_overWindow && _settings.SlimOverWindows && !DevNoSlim) return Mode.Slim;
            if (ClosedStyleNow == "line") return Mode.Slim; // the line: music, a call, a timer glow along it (UpdateSlimGlow)
            switch (CurrentActivity)
            {
                case LiveActivity.Media: return Mode.Media;
                case LiveActivity.Timer or LiveActivity.Download or LiveActivity.Focus or LiveActivity.Call: return Mode.Activity;
            }
            // the face needs the small idle notch to live in: with it on, "minimal" is that small notch, not the thin bar
            return _settings.MinimalWhenIdle && !_settings.NotchFace || (_overWindow && _settings.SlimOverWindows) ? Mode.Slim : Mode.Idle;
        }
    }

    static readonly bool DevNoSlim = Environment.GetEnvironmentVariable("DYNAMICNOTCH_NOSLIM") == "1"; // (dev: stay full over windows, to look at the resting notch)

    bool IsBase(Mode m) => m is Mode.Idle or Mode.Slim or Mode.Media or Mode.Activity or Mode.Game;

    void RefreshBase()
    {
        if (CurrentActivity != _pulseActivity) { _pulseActivity = CurrentActivity; CyberPulse(); } // a new live activity
        if (IsBase(_mode) && _mode != BaseMode) SetMode(BaseMode);
        else if (_mode == Mode.Activity) UpdateActivityContent();
        UpdateSecond();
        UpdateSlimGlow(); // the live activity may have changed while staying slim
        RenderSwitch();
        UpdatePanelTint();
    }

    void SetMode(Mode m)
    {
        bool modeChanged = m != _mode;
        var from = _mode;
        if (modeChanged) ClosePagePicker();
        if (modeChanged) MotionPower(m); // full speed while it moves, even on battery (NotchWindow.Smoothness)
        if (modeChanged) { HideTip(); HideLiveMenu(); TipHide(); } // hints and the face's tip never outlive the shape they were for
        if (m != Mode.Game) SetSmallWindow(false); // anything else gets the full window back before it starts to grow
        else if (modeChanged) After(350, () => { if (_mode == Mode.Game) SetSmallWindow(true); }); // once the pill has settled
        _mode = m;
        HitchWatch(m == Mode.Expanded); // a freeze while it's open is written down (NotchWindow.Hitch)
        if (m != Mode.Osd) _osd = null;
        if (m == Mode.Expanded) _osdQueue.Clear(); // you're looking at the notch already
        if (m == Mode.Expanded) _lean.Target = 0; // open: centred, no leaning
        if (modeChanged) { _peek = false; _osdHover = false; _pressed = false; }
        FrameworkElement? panel = m switch
        {
            Mode.Expanded => Expanded,
            Mode.Drop => DropPanel,
            Mode.Osd => Osd,
            Mode.Media => CompactMedia,
            Mode.Activity => CompactActivity,
            Mode.Game => GamePanel,
            _ => null,
        };
        if (m == Mode.Activity) UpdateActivityContent();

        ApplyShape();
        ShowPanel(panel);
        if (modeChanged)
        {
            CompactPlayback();
            if (m != Mode.Activity) CompactTask();
            if (!_cyber && EaseCompact && m == Mode.Media) EnterCompact(CompactMedia);
        }
        StyleSync(); // resting with an island style: it takes over from the pill (and hands back for the rest)
        Fade(EarL, m == Mode.Slim ? 0 : 1, 160);
        Fade(EarR, m == Mode.Slim ? 0 : 1, 160);
        RefreshClickThrough();
        UpdateEqualizer();
        UpdatePrivacyBubble();
        UpdateOsdChrome();
        UpdateRim(); // and the glow under the notch: the pop-up's colour, or what's live
        UpdateSecond();
        UpdateSlimGlow();
        UpdateCallUi();
        if (!IsBase(m)) SetDodged(false); // pop-ups and the open notch never hide from the cursor
        if (modeChanged) { CyberMoment(from, m); LookMoment(from, m); }
        if (modeChanged && m != Mode.Expanded) Untarget();
        UpdateRain(); // Neon: rain behind the open cards, or in the idle notch
        UpdateAmbient(); // the other themes: their living background while it's open
        if (modeChanged) { PalMode(); FaceMode(); } // the companion and the face get out of the way
    }

    // ───────────────────────────── spring-driven shape ─────────────────────────────

    readonly Spring _sw = new(SlimSize.Width), _sh = new(SlimSize.Height), _sr = new(SlimRadius), _pageX = new(0), _lean = new(0);
    readonly TranslateTransform _leanShift = new();
    bool _animating, _peek, _osdHover, _pressed, _atEdge;
    RectangleGeometry? _clip;
    TimeSpan _lastFrameRaw;
    double _passSum, _passMax;
    double _frameWork; int _layouts; // (frame log only: the notch's own work per frame, and layout passes while it moves)
    static readonly List<double>? FrameLog = Environment.GetEnvironmentVariable("DYNAMICNOTCH_FRAMELOG") == "1" ? new() : null;
    TimeSpan _lastFrame;

    /// <summary>Target shape for the current mode, plus small "alive" offsets for hover / press.</summary>
    void ApplyShape()
    {
        double w, h, r;
        switch (_mode)
        {
            case Mode.Expanded:
                // the search fits the notch to its results
                w = OpenSize.Width; h = (_launcherOpen && _launchWantH > 0 ? _launchWantH : ExpandedSize.Height) * _k; r = ExpandedRadius * _k; break;
            case Mode.Drop:
                // the file is right over it: the receptacle swells to welcome it
                w = DropSize.Width + (_dropHot ? 16 : 0); h = DropSize.Height + (_dropHot ? 6 : 0); r = DropRadius; break;
            case Mode.Osd: w = _osdSize.Width; h = _osdSize.Height; r = Math.Min(_osdSize.Height / 2, 25); break; // opened up: a card, not a capsule
            // resting (nothing used for 5 s) it tucks in small, like the idle notch with the song on it
            case Mode.Media: w = _rest ? Math.Max(IdleSize.Width, MediaSize.Width - 80) : MediaSize.Width; h = _rest ? Math.Max(IdleSize.Height, 26) : MediaSize.Height; r = _rest ? Math.Max(IdleSize.Height, 26) / 2 : MediaRadius; break;
            case Mode.Activity: w = ActivitySize.Width; h = ActivitySize.Height; r = MediaRadius; break;
            // the cyber skin's FPS tag is a touch tighter (just the number, small cuts, no flares)
            case Mode.Game: w = GamePillWidth; h = GamePillHeight; r = h / 2; break;
            case Mode.Slim: w = SlimSize.Width; h = SlimSize.Height; r = SlimRadius; break;
            // with the parts beside the face (NotchWindow.ClosedParts) it keeps their room, resting or not
            default: w = PartsWidthNow > 0 ? Math.Max(IdleSize.Width, PartsWidthNow) : _rest ? IdleSize.Width - 32 : IdleSize.Width; h = IdleSize.Height; r = IdleRadius; break;
        }

        var style = w * h > _sw.Value * _sh.Value + 1 ? (_mode == Mode.Expanded ? SpringStyle.Open : SpringStyle.Pop) : SpringStyle.Close;

        if (_peek && _mode is Mode.Slim or Mode.Idle)
        {
            // anticipation: the bar swells as soon as the cursor touches the edge
            w = Math.Max(IdleSize.Width, PartsWidthNow) + 16; h = IdleSize.Height + 3; r = (IdleSize.Height + 3) / 2;
            style = SpringStyle.Peek;
        }
        else if (_peek && _mode is Mode.Media or Mode.Activity)
        {
            w += 16; h += 4; r += 2; style = SpringStyle.Peek;
        }
        else if (_pulling && IsBase(_mode))
        {
            // a finger pulling it down: it stretches after the finger, less and less the further it goes
            if (_mode is Mode.Slim or Mode.Idle) { w = IdleSize.Width; h = IdleSize.Height; r = IdleRadius; }
            double stretch = 1 - Math.Exp(-_pull / 140);
            h += 110 * stretch;
            w += 90 * stretch;
            r = Math.Min(h / 2, r + 22 * stretch);
            style = SpringStyle.Peek;
        }
        else if (_pressed && _touchMode && IsBase(_mode) && _mode != Mode.Game)
        {
            if (_mode is Mode.Slim) { w = IdleSize.Width; h = IdleSize.Height; r = IdleRadius; }
            w -= 8; h -= 2; style = SpringStyle.Press;
        }
        else if (_mode == Mode.Osd && (_osdHover || _pressed))
        {
            if (_pressed) { w -= 8; h -= 2; style = SpringStyle.Press; }
            else { w += 14; h += 4; r += 2; style = SpringStyle.Peek; }
        }

        bool styled = StyleFootprint(ref w, ref h, ref r); // an island style: the pill underneath is its size (NotchWindow.IslandStyles)
        if (!styled) IslandSize(ref w, ref h, ref r); // floating: the slim bar is a small capsule (NotchWindow.Island)
        if (!styled && IslandWanted && IsBase(_mode) && _mode != Mode.Game)
        {
            // something live beside the music (a call, the mic): the middle draws in to just what it shows (cover, face,
            // the wave, evenly spaced), so the island stays compact instead of growing by the slots' whole width
            if (SlotSide > 0 && _mode == Mode.Media) w = Math.Min(w, 140);
            w += SlotRoomL + SlotRoomR; // room inside for what's live beside it (with the music, just what each side needs)
        }
        if (FaceGreetShape(ref w, ref h, ref r)) style = SpringStyle.Pop; // the face comes out to say hello
        if (WelcomeShape(ref w, ref h, ref r)) style = _welcomePhase == 1 ? SpringStyle.Close : SpringStyle.Pop; // Pixo starting: a point of light, then hello
        if (_mode == Mode.Expanded && _sh.Value > 120 && Math.Abs(_sw.Value - w) < 2) style = SpringStyle.Page; // already open, only its height changes (the search): quick and calm
        _sw.Configure(style);
        _sr.Configure(style);
        // jelly: height has its own timing, so the shape stretches like a drop instead of scaling like a box.
        // Opening, it trails the width and overshoots a touch; closing, it tucks in first.
        switch (style)
        {
            case SpringStyle.Open: _sh.Configure(LightOpen ? 0.28 : 0.34, LightOpen ? 0.9 : 0.78); break;
            case SpringStyle.Pop: _sh.Configure(0.36, 0.69); break;
            case SpringStyle.Close: _sh.Configure(0.19, 1.0); break;
            default: _sh.Configure(style); break;
        }
        QuietSprings(); // Minimal: straight to its size, no overshoot
        _sw.Target = w;
        _sh.Target = h;
        _sr.Target = r;
        IslandTarget();
        SyncSlotRoom();
        StartAnimating();
        StyleKick(); // (the island style follows: its springs pick up the new state)
    }

    /// <summary>
    /// The content beside the island's slots keeps clear of them: set with every new shape (a slot can arrive without
    /// the island resizing, and then no frame runs to move the content: the mic sat on the call's timer).
    /// </summary>
    void SyncSlotRoom()
    {
        PlaceSlots();
        var room = new Thickness(SlotRoomL, 0, SlotRoomR, 0);
        if (_mode == Mode.Activity && CompactActivity.Margin != room) CompactActivity.Margin = room;
        if (_mode == Mode.Media && CompactMedia.Margin != room) CompactMedia.Margin = room;
    }

    void StartAnimating()
    {
        if (_animating) return;
        _animating = true;
        _lastFrame = TimeSpan.Zero;
        CyberFrameGlow(); // the Neon glow rests while the frame changes shape
        CompositionTarget.Rendering += OnFrame;
        StartPacer();
    }

    // WPF raises CompositionTarget.Rendering only as fast as the fastest running animation asks for
    // (60 fps by default). While the springs move, an invisible animation at the screen's refresh rate
    // pulls the whole render loop up to 144 / 180 / 240 Hz; it stops with them, so idle stays idle.
    readonly TranslateTransform _pacer = new();
    int _refreshHz = 60;
    // even pacing: the frames of the last movements, and until when the motion runs at half the screen's rate
    int _paceN;
    double _paceSum;
    DateTime _halfUntil;

    void StartPacer()
    {
        // on battery saver keep 60 fps: same motion, a third of the frames. With the PC under heavy load (a render, an
        // export, a build: the graphics card past 85 % or the processor past 90 %), half the screen's rate on a fast
        // screen (90 on 180 Hz, evenly paced): each frame gets twice the time, so the motion stays even instead of
        // dropping frames at random
        bool loaded = _loadNow is { } ld && (DateTime.UtcNow - _loadAt).TotalSeconds < 15 && (ld.Gpu >= 85 || ld.Cpu >= 90);
        // and whenever the last movements couldn't keep the screen's rate: frames that last one refresh, then two, then
        // one read as stutter; every frame lasting exactly two reads as smooth (tried at the full rate again after a while)
        bool uneven = DateTime.UtcNow < _halfUntil && Environment.GetEnvironmentVariable("DYNAMICNOTCH_FULLRATE") != "1"; // (=1: always the full rate, for measuring)
        int hz = Eco ? 60 : (loaded || uneven) && _refreshHz >= 110 ? _refreshHz / 2 : _refreshHz;
        var a = new DoubleAnimation(0, 1, TimeSpan.FromSeconds(1)) { RepeatBehavior = RepeatBehavior.Forever };
        Timeline.SetDesiredFrameRate(a, hz);
        _pacer.BeginAnimation(TranslateTransform.XProperty, a);
    }

    void StopPacer() => _pacer.BeginAnimation(TranslateTransform.XProperty, null);

    /// <summary>Runs once per display refresh only while something is moving; unhooks itself when settled.</summary>
    void OnFrame(object? sender, EventArgs e)
    {
        var now = ((RenderingEventArgs)e).RenderingTime;
        if (now == _lastFrame) return; // WPF can raise this more than once per frame
        long work0 = FrameLog != null ? System.Diagnostics.Stopwatch.GetTimestamp() : 0;
        double dt = _lastFrame == TimeSpan.Zero ? 1 / 60.0 : (now - _lastFrame).TotalSeconds;
        _lastFrame = now;
        dt = Math.Clamp(dt, 1 / 400.0, 1 / 30.0); // real frame time, up to 360 Hz screens

        if (FrameLog != null && _lastFrameRaw != TimeSpan.Zero) FrameLog.Add((now - _lastFrameRaw).TotalMilliseconds);
        if (_lastFrameRaw != TimeSpan.Zero) { _paceN++; _paceSum += (now - _lastFrameRaw).TotalMilliseconds; }
        if (_swiping && _lastFrameRaw != TimeSpan.Zero) { _swipeFrames++; _swipeFrameWorst = Math.Max(_swipeFrameWorst, (now - _lastFrameRaw).TotalMilliseconds); }
        _lastFrameRaw = now;
        TimeOpening(dt);
        double oldIsle = Isle;
        bool done = _sw.Step(dt) & _sh.Step(dt) & _sr.Step(dt) & _pageX.Step(dt) & _lean.Step(dt) & _isle.Step(dt) & !_swiping; // (a finger on the strip keeps the frames coming)
        Pill.Width = Math.Max(4, _sw.Value);
        Pill.Height = Math.Max(3, _sh.Value);
        GlideFrame(); // a new panel size: the content rides the pill (NotchWindow.PanelScale)
        if (_mode == Mode.Media)
        {
            CompactMedia.Width = Math.Max(84, _sw.Value - SlotRoomL - SlotRoomR); // its cover and bars ride the edges as it tucks in (the island's slots keep their room, even while it widens for one)
            CompactMedia.Margin = new Thickness(SlotRoomL, 0, SlotRoomR, 0);   // the same room each side: the cover, the face and the bars stay centred
            // resting, the pill is 4 px shorter: the row shrinks with it, so the cover and the bars stay in its middle
            // (kept at 30 they sat low, the cover on the bottom edge)
            CompactMedia.Height = Math.Clamp(Pill.Height, Math.Min(Math.Max(IdleSize.Height, 26), MediaSize.Height), MediaSize.Height);
        }
        else if (_mode == Mode.Activity) SyncSlotRoom();
        // the face sits in the middle of what's between the slots (a call's time on one side and the small mic on the
        // other leave the middle off the island's centre: centred on the whole island it sat on the cover)
        if (_face is { } fc && ReferenceEquals(fc.Parent, Stage))
        {
            var fm = new Thickness(SlotRoomL, 3, SlotRoomR, 0);
            if (fc.Margin != fm) fc.Margin = fm;
        }
        // Radius changes update the clip through its property callback. SizeChanged
        // owns dimension changes. A page-only frame needs neither geometry pass.
        ApplyIsland();
        if (Radius != _sr.Value) Radius = _sr.Value;
        else if (oldIsle != Isle) ApplyRadius();
        if (_pageX.Active) PagesShift.X = _pageX.Value;
        else if (_swiping && PagesShift.X != _dragX) { PagesShift.X = _dragX; BarFollow(-_dragX / PageWidth); } // the strip under the finger, once a frame (NotchWindow.Pages)
        FollowLauncherEdge();
        _leanShift.X = _lean.Value;
        TipFollow();
        if (FrameLog != null)
        {
            _frameWork += System.Diagnostics.Stopwatch.GetElapsedTime(work0).TotalMilliseconds;
            // the whole pass on this thread (layout and the drawing walk come right after this handler)
            Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.Loaded, () => { double ms = System.Diagnostics.Stopwatch.GetElapsedTime(work0).TotalMilliseconds; _passSum += ms; _passMax = Math.Max(_passMax, ms); });
        }

        if (!done) return;
        if (_proxySlide) ProxyEnd(); // a far page lent beside the one in view goes back to its own slot (NotchWindow.Pages)
        if (_proxy == null) PageCache(false); // settled: every page is drawn live again (crisp text, live content)
        if (_proxy == null && Math.Abs(PagesShift.X + PagePos(_page) * PageWidth) < 1) PagesSleep(); // and the ones out of view sleep
        CompositionTarget.Rendering -= OnFrame;
        StopPacer();
        // the movement at the full rate came out uneven (frames over a refresh and a third, on average): the next ones run
        // at half the rate for two minutes, evenly; then the full rate is tried again
        // (not with the composed window: Windows paces its frames itself, and half the rate there only ever held in the
        // quiet themes, where nothing else is moving: Mono ran at half the rate of the others)
        if (!Composed && _paceN >= 12 && _refreshHz >= 110 && DateTime.UtcNow >= _halfUntil && _paceSum / _paceN > 1000.0 / _refreshHz * 1.35)
        {
            _halfUntil = DateTime.UtcNow.AddMinutes(2);
            Services.AppLog.Write($"motion: {_paceSum / _paceN:0.0} ms a frame on a {_refreshHz} Hz screen, {_refreshHz / 2} fps for a while (even)");
        }
        _paceN = 0; _paceSum = 0;
        _animating = false;
        ShowLandedPage(); // the page you landed on gets its refresh now that nothing moves (NotchWindow.Pages)
        _lastFrameRaw = TimeSpan.Zero;
        CyberFrameGlow(); // settled: the Neon frame's glow comes back
        if (FrameLog is { Count: > 0 })
        {
            // diagnostics only (DYNAMICNOTCH_FRAMELOG=1): frame pacing of the last animation
            var f = FrameLog;
            try
            {
                System.IO.File.AppendAllText(System.IO.Path.Combine(Settings.Folder, "frames.log"),
                    $"{_mode}: {f.Count} frames, avg {f.Average():0.0} ms, worst {f.Max():0.0} ms, >20ms: {f.Count(x => x > 20)} | one refresh {f.Count(x => x < 7.5)}, two {f.Count(x => x >= 7.5 && x < 13)}, more {f.Count(x => x >= 13)} | own work {_frameWork / f.Count:0.00} ms a frame, layouts {_layouts}, pass {_passSum / f.Count:0.00} ms (longest {_passMax:0.0})\n");
                _frameWork = 0; _layouts = 0; _passSum = 0; _passMax = 0;
            }
            catch { }
            f.Clear();
        }
    }

    void ShowPanel(FrameworkElement? panel)
    {
        if (_activePanel == panel) return;
        var old = _activePanel;
        _activePanel = panel;

        if (old != null && ReferenceEquals(old, Expanded) && !_cyber && !Eco) RetractExpanded(); // Neon: the tube switches off instead
        else if (old != null)
        {
            var fade = new DoubleAnimation(0, TimeSpan.FromMilliseconds(90));
            fade.Completed += (_, _) => { if (_activePanel != old) old.Visibility = Visibility.Collapsed; };
            old.BeginAnimation(OpacityProperty, fade);
        }

        if (panel != null && ReferenceEquals(panel, Expanded) && !Eco) { PourExpanded(old == null ? 20 : 50); }
        else if (panel != null)
        {
            panel.Visibility = Visibility.Visible;
            var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
            var begin = TimeSpan.FromMilliseconds(old == null ? 40 : 80);
            panel.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(180)) { BeginTime = begin, EasingFunction = ease });
            var st = (ScaleTransform)panel.RenderTransform;
            var scale = new DoubleAnimation(0.93, 1, TimeSpan.FromMilliseconds(300)) { BeginTime = begin, EasingFunction = new SpringEase { Damping = 0.72 } };
            st.BeginAnimation(ScaleTransform.ScaleXProperty, scale);
            st.BeginAnimation(ScaleTransform.ScaleYProperty, scale);
        }
    }

    static void Fade(UIElement el, double to, int ms) =>
        el.BeginAnimation(OpacityProperty, new DoubleAnimation(to, TimeSpan.FromMilliseconds(ms)));

    void ApplyRadius()
    {
        double r = Math.Max(0, Radius);
        double cr = _cyber ? 0 : r; // the cyber skin cuts its corners instead (see CyberShape)
        double top = _cyber ? 0 : IslandTopRadius(cr); // floating, the top corners round too (NotchWindow.Island)
        Pill.CornerRadius = new CornerRadius(top, top, cr, cr);
        Rim.CornerRadius = new CornerRadius(top, top, cr, cr);
        LookRadius(cr);
        UpdateClip();
    }

    void UpdateClip()
    {
        double w = Pill.ActualWidth, h = Pill.ActualHeight;
        if (w <= 0 || h <= 0) return;
        double r = Math.Min(Math.Max(0, Radius), Math.Min(w, h) / 2);
        if (_cyber) { CyberShape(w, h, r); return; }
        // rect extended above the top edge so only the bottom corners are rounded; reused, not reallocated every frame
        _clip ??= new RectangleGeometry();
        double above = r * (1 - Isle); // attached: only the bottom corners round; floating: all four
        _clip.Rect = new Rect(0, -above, w, h + above);
        _clip.RadiusX = _clip.RadiusY = r;
        if (Stage.Clip != _clip) Stage.Clip = _clip;
    }

    public void Expand(bool byHotkey)
    {
        if (_mode == Mode.Expanded) return;
        _osdTimer.Stop();
        _byHotkey = byHotkey;
        _entered = false;
        _leave = 0;
        _expandedAt = DateTime.UtcNow;
        var sw = FrameLog != null ? System.Diagnostics.Stopwatch.StartNew() : null;
        var marks = new List<string>();
        void Mark(string what) { if (sw != null) marks.Add($"{what} {sw.Elapsed.TotalMilliseconds:0.0}"); }
        ShowOnScreen(true);
        if (_hidden) Fade(Shell, 1, 150);
        if ((DateTime.UtcNow - _preparedAt).TotalSeconds > 1.5) SampleAmbient(); // the colour of the app you're on, before the panel covers any of it (already read while it peeked)
        Mark("start");
        Mark("window");
        if (_settings.UiSounds || _settings.FaceSounds) Services.SoundOut.Wake();
        _devices.Refresh(); // a fresh headset reading for the rings
        Mark("devices");
        RefreshExpanded();
        Mark("refresh");
        SetMode(Mode.Expanded);
        Mark("mode");
        int was = _page;
        LandOnCallsPage(); // on a call: straight to Calls, before the entrance plays (its rows cascade in, refreshed once)
        PlayEntrance();
        _tick.Start();
        Mark("entrance");
        if (_page == was) OnPageShown(_page);
        Mark("page");
        FeelWake();
        FaceHomeHint(); // back after a while: one line beside the face, if you asked for it (NotchWindow.FacePages)
        KeepOnTop();
        Mark("rest");
        if (sw != null) Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.ContextIdle, () => { Mark("first frame"); Services.AppLog.Write("open: " + string.Join(", ", marks)); });
        BusyWith("opening: first frame"); // until it's drawn; then the label clears
        Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.ContextIdle, () => BusyWith(""));
    }

    /// <summary>Dev picture runs only: the notch stays open whatever else asks it to close (the reason is logged).</summary>
    bool _devHold;

    void Collapse()
    {
        if (_mode != Mode.Expanded) return;
        if (_devHold) { Services.AppLog.Write("dev hold: kept open against " + new System.Diagnostics.StackTrace(1, false).GetFrame(0)?.GetMethod()?.Name); return; }
        ResetPageMotion();
        _lastClosedAt = DateTime.UtcNow;
        EndHint();
        FlushNote(); // a note being written is kept
        EndWorkTyping(giveBack: true);
        EndLauncher(giveBack: false);
        CloseCallSheet(instant: true);
        UpdateTypeToSearch(false);
        _tick.Stop();
        HardwareHidden();
        MusicHidden();
        MicLive(false);
        ShowDevices(false);
        CloseStrainLog(); // it opens again on the page, not on top of it
        CancelSleepConfirm();
        SongCardOnCollapse();
        ProgressSlider.Live = false;
        CloseRadioSheet(instant: true);
        var sw = FrameLog != null ? System.Diagnostics.Stopwatch.StartNew() : null;
        SetMode(BaseMode);
        if (sw != null) { double m = sw.Elapsed.TotalMilliseconds; Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.ContextIdle, () => Services.AppLog.Write($"close: mode {m:0.0}, first frame {sw.Elapsed.TotalMilliseconds:0.0}")); }
        if (_hidden) Fade(Shell, 0, 200);
    }

    // ───────────────────────────── hover / foreground tracking ─────────────────────────────

    void OnPoll(object? sender, EventArgs e)
    {
        var now = DateTime.UtcNow;
        double dt = (now - _lastPoll).TotalMilliseconds;
        _lastPoll = now;
        if (_pcLocked || _screenOff)
        {
            if (_poll.Interval.TotalMilliseconds != 1000) _poll.Interval = TimeSpan.FromSeconds(1);
            TidyMemoryWhenIdle(now, double.PositiveInfinity);
            return;
        }
        if (++_pollCount % 8 == 0) CheckForeground(); // catches maximize / F11 without a focus change
        KeepLayered();
        WheelPoll(); // the wheel reaches the notch on every PC (NotchWindow.Wheel)
        double inactive = IdleTime().TotalMilliseconds;
        if (inactive <= dt + 100 || _pollCount % 8 == 0)
        {
            CheckLockKeys();
            CheckKeyboardLayout();
        }

        if (!GetCursorPos(out var p)) return;
        if (Composed) EmptyUnderPointer(p);
        PalPointer(p); // the companion is shy
        OpenRestPoll(p); // the open notch rests its motion while nobody moves in it (NotchWindow.OpenRest)
        FacePointer(p); // the face takes a poke
        if (_look != null) LookGlint(p.X, p.Y); // the glass themes' light follows the pointer near the top
        bool button = IsButtonDown();
        UpdateDropArming(p);
        if (_gestureLive && !button && Environment.TickCount64 - _fingerMoveAt > 600) CancelTouchGesture(); // a lift Windows never reported

        // poll fast only when the cursor is close to the notch; relax elsewhere to save power
        bool here = DisplayPlacement.Contains(p.X, p.Y, _mon.Left, _mon.Top, _mon.Right, _mon.Bottom);
        double fromTop = here ? p.Y - _mon.Top : double.PositiveInfinity;
        // A stationary cursor should not keep a closed notch polling at 30 ms.
        // (any input brings the quick pace back at the next look)
        bool quiet = IsBase(_mode) && !_peek && !_touchMode && !button && !_gestureLive &&
            !_dropArmed && !_animating && inactive > 3000;
        // the pointer on the move, away from the top: looked at every 60 ms, so a quick move up to the notch is seen
        // at once (at 180 ms it could reach the edge and wait there unseen, and the opening felt late); still: 180
        bool moving = Math.Abs(p.X - _pollLastX) + Math.Abs(p.Y - _pollLastY) > 2;
        _pollLastX = p.X; _pollLastY = p.Y;
        var interval = TimeSpan.FromMilliseconds(
            Unseen ? 1000 : _mode == Mode.Expanded ? 60 : quiet && !moving ? (fromTop < 160 * _scale ? 120 : 400)
            : fromTop < 90 * _scale ? 30 : fromTop < 160 * _scale ? 60 : Eco ? 300 : moving ? 60 : 180);
        if (_poll.Interval != interval) _poll.Interval = interval;
        TidyMemoryWhenIdle(now, fromTop);

        if (_mode != Mode.Expanded)
        {
            bool atEdge = false;
            // a finger has its own gestures; locked or in a game, the notch doesn't react at all
            if (!_hidden && _settings.HoverToOpen && _mode is not (Mode.Osd or Mode.Game) && !_touchMode && !_settings.Locked && !InGame)
            {
                // over a maximized window or full screen (tabs, title bars right at the top) only the pill itself
                // counts, and only once the pointer has slowed down there: a flick to a tab never opens it
                bool busyTop = _overWindow || _fgFullscreen;
                double half = (busyTop ? Math.Max(_sw.Target / 2, 40) : Math.Max(_sw.Target / 2, 70) + 6) * _scale;
                double cx = _winLeft + _winW / 2.0;
                bool raw = here && p.Y <= _mon.Top + Math.Max(1, (int)Math.Round(_scale)) && p.X >= cx - half && p.X <= cx + half && !button;
                double moved = Math.Abs(p.X - _edgeLastX);
                _edgeLastX = p.X;
                if (!raw) _edgeSettle = 0;
                else if (!busyTop || moved < 6 * _scale) _edgeSettle += dt;
                else _edgeSettle = 0;
                atEdge = raw && (!busyTop || _edgeSettle >= 90); // (three looks at 30 ms: slowed down, not a flick to a tab)
            }
            bool wasAtEdge = _atEdge;
            _atEdge = atEdge;
            UpdateDodge(p, atEdge);
            UpdateLean(p, !_touchMode && (atEdge || _osdHover || _mode == Mode.Drop)); // the drop zone leans toward the dragged file
            if (atEdge != _peek && IsBase(_mode))
            {
                _peek = atEdge;
                if (atEdge) PrepareToOpen(); // the pointer is at the edge: get ready now, so the opening itself is light
                ApplyShape();
                IslandsPeek(atEdge);
            }
            // count only the time actually spent at the edge (not the gap since the last check)
            if (atEdge && wasAtEdge)
            {
                _dwell += dt;
                // over a busy top the pointer has already had to slow down for 90 ms (the flick guard above): 100 more
                // is enough (220 after 120 made it feel slow to open over a maximized editor, about 0.35 s in all)
                if (_dwell >= (_overWindow || _fgFullscreen ? 100 : 110)) { _dwell = 0; Expand(byHotkey: false); }
            }
            else _dwell = 0;
            return;
        }

        double ex = (OpenSize.Width / 2 + 10 + 16) * _scale;
        double cxe = _winLeft + _winW / 2.0;
        bool inside = p.X >= cxe - ex && p.X <= cxe + ex && p.Y >= _winTop && p.Y <= _winTop + ((ExpandedSize.Height + _chatExtra) * _k + 16) * _scale;
        UpdateTypeToSearch(inside); // with the pointer on the open notch, typing starts a search
        if (_launcherOpen) return;   // the search stays until Esc, Enter or a click elsewhere
        if (_workTyping && IsActive) { _leave = 0; return; } // typing in a box on the Work page: it stays while you type (a click elsewhere ends it)
        bool dragging = VolSlider.IsDragging || BriSlider.IsDragging || ExtBriSlider.IsDragging || AppVolSlider.IsDragging || ProgressSlider.IsDragging || _swiping || _dragOut;

        if (inside) { _entered = true; _leave = 0; return; }
        if (button || dragging) return;
        if (_byHotkey && !_entered)
        {
            if ((now - _expandedAt).TotalSeconds > 5) Collapse();
            return;
        }
        _leave += dt;
        if (_leave >= 300) Collapse();
    }

    double _edgeSettle;
    int _edgeLastX, _pollLastX, _pollLastY;
    DateTime _preparedAt;

    /// <summary>
    /// What the opening needs, done while the notch only peeks: the full window (growing a see-through window is the
    /// slowest thing it does) and the colour of the app under it. The opening then starts with nothing to wait for.
    /// </summary>
    void PrepareToOpen()
    {
        if (_settings.UiSounds || _settings.FaceSounds) Services.SoundOut.Wake(); // the first click's sound has nothing to wait for
        if ((DateTime.UtcNow - _preparedAt).TotalSeconds > 1.5) { _preparedAt = DateTime.UtcNow; SampleAmbient(); }
    }

    DateTime _lastBusyAt = DateTime.UtcNow;
    bool _tidied;

    /// <summary>
    /// Gives memory back while nobody is looking: once the notch has been at rest for 10 s (closed, nothing
    /// moving, cursor away from it) it releases unused previews and requests a background collection.
    /// It runs again only after the notch has been used.
    /// </summary>
    void TidyMemoryWhenIdle(DateTime now, double fromTop)
    {
        bool busy = _animating || !IsBase(_mode) || _osdQueue.Count > 0 || fromTop < 160 * _scale;
        if (busy) { _lastBusyAt = now; _tidied = false; return; }
        if (_tidied || (now - _lastBusyAt).TotalSeconds < 10) return;
        _tidied = true;
        // at most every twenty minutes: a full cleanup walks the whole memory, touching pages Windows had set aside, and
        // the next opening paid for it in page faults (every few minutes was far too often)
        if ((now - _lastTidy).TotalMinutes < 20) return;
        // Reclaim decoded previews without disturbing live controls or transfer data.
        _mediaCache.Clear();
        Favicons.Clear();
        _dlPics.Clear();
        if (_hwIcons.Count > 48) _hwIcons.Clear();
        if (_clipThumbs.Count > 12) _clipThumbs.Clear();
        if (_iconCache.Count > 64) _iconCache.Clear();
        _lastTidy = now;
        // in the background, beside the app (a forced full stop-the-app cleanup every half hour could land on a hover,
        // a pop-up or a sound, and hold all of them for up to a second on a slow laptop)
        GC.Collect(2, GCCollectionMode.Optimized, blocking: false);
    }

    DateTime _lastTidy;

    void CheckForeground()
    {
        if (_hwnd == IntPtr.Zero) return;
        var fg = GetForegroundWindow();
        FollowDisplay(fg);
        if (fg != IntPtr.Zero && fg != _hwnd && fg != _pulseWindow) { _pulseWindow = fg; CyberPulse(); } // another app in front
        bool fullscreen = false, over = false;

        bool sameDisplay = fg != IntPtr.Zero && fg != _hwnd &&
            MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) == MonitorFromWindow(_hwnd, MONITOR_DEFAULTTONEAREST);
        if (sameDisplay)
        {
            string cls = ClassName(fg);
            bool shell = cls is "Progman" or "WorkerW" or "Shell_TrayWnd" or "Shell_SecondaryTrayWnd";
            if (!shell && GetWindowRect(fg, out var r))
            {
                fullscreen = r.Left <= _mon.Left && r.Top <= _mon.Top && r.Right >= _mon.Right && r.Bottom >= _mon.Bottom;
                double half = (IdleSize.Width / 2 + 10) * _scale;
                double cx = _winLeft + _winW / 2.0;
                over = r.Top <= _mon.Top + 12 * _scale && r.Left < cx + half && r.Right > cx - half;
            }
        }
        // a D3D game in exclusive full screen. ("Presentation mode" isn't trusted: some PCs leave it on for good,
        // which would hide the notch forever; a real full-screen window is caught by the size check above.)
        if (!fullscreen && sameDisplay && D3DFullScreen) fullscreen = true;

        _fgFullscreen = fullscreen; // the companion never shows over full screen, whatever the notch does
        CheckGame(fg, fullscreen);
        SetHidden(fullscreen && _settings.HideInFullscreen && !InGame); // in a game the stats pill stays
        if (over != _overWindow)
        {
            _overWindow = over;
            RefreshBase();
        }
        if (!_hidden && Interop.Native.GetWindow(_hwnd, 3 /* GW_HWNDPREV */) != IntPtr.Zero) KeepOnTop(); // (already first: nothing to do)
    }

    // Windows' "a full-screen Direct3D app is running" (the shell's notification state), asked on a thread of its own
    // at most twice a second; the checks read the last answer. Asked on the screen's thread it could take 100 ms or more.
    static volatile bool _d3dFull;
    static long _d3dAskedAt;
    static int _d3dAsking;
    static bool D3DFullScreen
    {
        get
        {
            long now = Environment.TickCount64;
            if (now - Interlocked.Read(ref _d3dAskedAt) > 500 && Interlocked.CompareExchange(ref _d3dAsking, 1, 0) == 0)
            {
                Interlocked.Exchange(ref _d3dAskedAt, now);
                Task.Run(() =>
                {
                    try { _d3dFull = SHQueryUserNotificationState(out int qs) == 0 && qs == 3; }
                    catch { }
                    finally { Volatile.Write(ref _d3dAsking, 0); }
                });
            }
            return _d3dFull;
        }
    }

    void SetHidden(bool hidden)
    {
        if (hidden == _hidden) return;
        _hidden = hidden;
        UpdatePrivacyBubble();
        UpdateSecond();
        UpdateRain();
        UpdateAmbient();
        if (hidden) _pal?.HideNow();
        if (_mode == Mode.Expanded) return; // fades when it closes
        if (hidden && _mode == Mode.Osd) { _osdTimer.Stop(); SetMode(BaseMode); }
        if (!hidden) ShowOnScreen(true);
        var fade = new System.Windows.Media.Animation.DoubleAnimation(hidden || _styleOn ? 0 : 1, TimeSpan.FromMilliseconds(hidden ? 160 : 260));
        _styleLayer?.BeginAnimation(OpacityProperty, new System.Windows.Media.Animation.DoubleAnimation(!hidden && _styleOn ? 1 : 0, TimeSpan.FromMilliseconds(hidden ? 160 : 260)));
        if (!hidden) StyleKick();
        // hidden over a full-screen app: once faded, the window leaves the screen entirely, so nothing is drawn on
        // top of a game (an overlay, even an invisible one, makes Windows composite every frame of it)
        if (hidden) fade.Completed += (_, _) => { if (_hidden && _mode != Mode.Expanded) ShowOnScreen(false); };
        Shell.BeginAnimation(OpacityProperty, fade);
    }

    bool _offScreen, _fgFullscreen;

    void ShowOnScreen(bool on)
    {
        if (_hwnd == IntPtr.Zero || on != _offScreen) return;
        _offScreen = !on;
        ShowWindow(_hwnd, on ? 4 /* SW_SHOWNOACTIVATE */ : 0 /* SW_HIDE */);
        if (on) KeepOnTop();
        SpinDisc(); // the record rests while nobody can see it
        UpdateRain(); // so does the rain
        UpdateAmbient();
        UpdateEqualizer(); // and the music bars' meter
    }

    // ───────────────────────────── startup ─────────────────────────────

    /// <summary>
    /// Builds every page's visuals once while nobody is looking (templates, text, icons), so the first
    /// real open doesn't stall for a frame or ten.
    /// </summary>
    void PrewarmPanels()
    {
        if (_mode == Mode.Expanded) return;
        _ = _monitor.SampleAsync(); // baseline, so the System page's first numbers aren't 0
        RefreshExpanded();
        foreach (var p in new FrameworkElement[] { Expanded, Osd, CompactActivity, CompactMedia })
        {
            if (p.Visibility == Visibility.Visible) continue;
            p.Visibility = Visibility.Visible;
            p.Measure(new Size(p.Width, p.Height));
            p.Arrange(new Rect(0, 0, p.Width, p.Height));
            p.UpdateLayout();
            p.Visibility = Visibility.Collapsed;
        }
    }

    async Task InitServicesAsync()
    {
        Safe("audio", _audio.Init);
        Safe("power", _power.Init);
        Safe("focus", _focus.Init);
        Safe("brightness", _bri.Init);
        Safe("monitor brightness", () =>
        {
            _ = _extBri.RefreshAsync(MonitorInUse(), rescan: true); // the monitor may still be waking up
            _extBri.RetryUntilFound(MonitorInUse);
        });
        Safe("bluetooth", _bt.Start);
        Safe("privacy", _privacy.Start);
        Safe("files", _files.Start);
        await SafeAsync("media", _media.InitAsync);
        // the optional browser extension: every playing tab, not just the one a browser tells Windows about
        Safe("browser link", () => { _media.AttachWeb(_webLink); _webLink.Start(); });
        Safe("ai models", () => { if (_settings.AiChat) _ = OpenRouter.RefreshModelLists(); }); // the AI's usage card never waits for them
        await SafeAsync("network", _radio.InitAsync);
        _lastNetwork = _radio.NetworkName;
        Safe("media ui", OnMediaChanged);
        _alertsReady = true;
        Safe("power profile", ApplyPowerProfile);
        // the pages made ready for a fast first open: once the start is over (the PC is busiest then)
        After(5000, () => Dispatcher.InvokeAsync(() => Safe("prewarm", PrewarmPanels), DispatcherPriority.ApplicationIdle));
        Safe("welcome", Welcome);
        await SafeAsync("notifications", _notifications.InitAsync);
        Services.AppLog.Write($"notifications: {_notifications.Status} | render tier: {System.Windows.Media.RenderCapability.Tier >> 16}{(LowGraphics ? " (light motion)" : "")}, mode: {(HwndSource.FromHwnd(_hwnd)?.CompositionTarget as HwndTarget)?.RenderMode}");
    }
}
