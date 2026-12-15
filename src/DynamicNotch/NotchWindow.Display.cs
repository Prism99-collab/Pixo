using System.Windows.Threading;
using DynamicNotch.Services;
using Screen = System.Windows.Forms.Screen;
using static DynamicNotch.Interop.Native;

namespace DynamicNotch;

public partial class NotchWindow
{
    Screen? _display;
    bool _repositionPending;
    internal event Action? DisplaysChanged;

    Screen? TargetDisplay => _display ?? Screen.PrimaryScreen;

    internal void SetDisplay(string key)
    {
        _settings.DisplayTarget = key;
        ResolveDisplay();
        CheckForeground();
    }

    void ResolveDisplay()
    {
        var screens = Screen.AllScreens;
        if (screens.Length == 0) return;
        var fg = GetForegroundWindow();
        var active = fg != IntPtr.Zero && fg != _hwnd ? Screen.FromHandle(fg) : TargetDisplay;
        string target = DisplayPlacement.Resolve(_settings.DisplayTarget, screens.Select(s => s.DeviceName),
            Screen.PrimaryScreen?.DeviceName ?? screens[0].DeviceName, active?.DeviceName);
        _display = screens.FirstOrDefault(s => s.DeviceName == target) ?? Screen.PrimaryScreen;
        RefitDisplay();
    }

    void FollowDisplay(IntPtr foreground)
    {
        // Don't move the target out from under a drag, open panel or clickable alert.
        if (_settings.DisplayTarget != DisplayPlacement.Follow || !IsBase(_mode) || _peek ||
            foreground == IntPtr.Zero || foreground == _hwnd || _pcLocked || _screenOff ||
            MonitorFromWindow(foreground, MONITOR_DEFAULTTONEAREST) == MonitorFromWindow(_hwnd, MONITOR_DEFAULTTONEAREST)) return;
        if (ClassName(foreground) is "Progman" or "WorkerW" or "Shell_TrayWnd" or "Shell_SecondaryTrayWnd") return;
        _display = Screen.FromHandle(foreground);
        RefitDisplay();
    }

    void RefitDisplay()
    {
        _refreshReadAt = default;
        PositionWindow();
        _edgeSettle = _dwell = 0;
        _atEdge = false;
        ScheduleDisplayFit();
    }

    void ScheduleDisplayFit()
    {
        // Let Windows apply its suggested DPI rectangle before re-centering.
        if (_repositionPending) return;
        _repositionPending = true;
        Dispatcher.InvokeAsync(() =>
        {
            _repositionPending = false;
            if (_hwnd == IntPtr.Zero || !IsLoaded) return;
            PositionWindow();
            SetPanelScale(PanelKFor(_settings.PanelSize), glide: false);
            if (_chatExtra > MaxChatExtra) { _chatExtra = MaxChatExtra; ApplyWindowSize(); }
            ApplyTextSharpness();
        }, DispatcherPriority.Loaded);
    }
}
