using DynamicNotch.Services;
using static DynamicNotch.Interop.Native;

namespace DynamicNotch;

public partial class NotchWindow
{
    const int StopAiKey = 0x4E09;
    bool _stopRegistered;
    int _stopGeneration;
    internal readonly ActionJournal Activity = new();
    internal bool AssistantWorking => _chatBusy;
    internal string StopKeyStatus => !_chatBusy ? "Ctrl+Alt+Backspace while working" :
        _stopRegistered ? "Ctrl+Alt+Backspace" : "Shortcut busy. Use Esc in chat.";

    void SyncStopKey()
    {
        if (_hwnd == IntPtr.Zero) return;
        if (!_chatBusy && _stopRegistered)
        {
            UnregisterHotKey(_hwnd, StopAiKey);
            _stopRegistered = false;
        }
        else if (_chatBusy && !_stopRegistered)
            _stopRegistered = RegisterHotKey(_hwnd, StopAiKey, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 0x08);
    }

    internal void StopAssistant()
    {
        ++_stopGeneration;
        _pendingMessage = null;
        _chatQueue.Clear();
        _actionStopped = true;
        _confirm?.TrySetResult(false);
        _choice?.TrySetResult("\0skip");
        _chatCancel?.Cancel();
        VoiceOut.Stop();
    }

    void ContinueQueue()
    {
        if (_chatCancel?.IsCancellationRequested == true || _actionStopped) { _chatQueue.Clear(); return; }
        if (_chatQueue.Count == 0) return;
        int generation = _stopGeneration;
        string next = _chatQueue.Dequeue();
        _ = Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.Background, () =>
        {
            if (generation == _stopGeneration) SendChat(next);
        });
    }

    void AssistantActivity()
    {
        CloseLauncher(giveBack: false);
        PreferencesWindow.ShowFor(this, PreferencesWindow.DiagnosticsSection);
    }
}
