using System.Windows.Threading;
using DynamicNotch.Services;

namespace DynamicNotch;

public partial class NotchWindow
{
    readonly CancellationTokenSource _updateLifetime = new();
    readonly DispatcherTimer _updateClock = new(DispatcherPriority.Background);
    DateTime _updateDue;
    internal PixoRelease? LatestRelease { get; private set; }
    internal bool UpdateAvailable => LatestRelease?.NewerThan(PixoRelease.Installed) == true;
    internal bool CheckingUpdates { get; private set; }
    internal bool UpdateCheckFailed { get; private set; }
    internal DateTime? UpdateCheckedAt { get; private set; }
    internal event Action? UpdateChanged;

    internal void StartUpdateChecks()
    {
        _updateClock.Tick += (_, _) =>
        {
            _updateClock.Stop();
            if (!_settings.CheckUpdates || CheckingUpdates) return;
            if (DateTime.UtcNow >= _updateDue) _ = CheckUpdatesAsync();
            else { TryUpdateAlert(); ScheduleNextCheck(); }
        };
        SetUpdateChecks(_settings.CheckUpdates);
    }

    internal void SetUpdateChecks(bool enabled)
    {
        _settings.CheckUpdates = enabled;
        _updateClock.Stop();
        if (!enabled || Settings.DevData.Length != 0) return;
        _updateDue = DateTime.UtcNow;
        _updateClock.Interval = TimeSpan.FromSeconds(30);
        _updateClock.Start();
    }

    void ScheduleNextCheck()
    {
        if (!_settings.CheckUpdates || Settings.DevData.Length != 0 || _updateLifetime.IsCancellationRequested) return;
        bool pending = UpdateAvailable && !UpdateCheckFailed && LatestRelease?.Installer != null &&
            _settings.UpdateNotified != LatestRelease.Version.ToString();
        var delay = _updateDue - DateTime.UtcNow;
        _updateClock.Stop();
        _updateClock.Interval = pending || delay <= TimeSpan.Zero ? TimeSpan.FromSeconds(30) : delay;
        _updateClock.Start();
    }

    internal async Task CheckUpdatesAsync(bool manual = false)
    {
        if (CheckingUpdates || _updateLifetime.IsCancellationRequested) return;
        CheckingUpdates = true;
        UpdateChanged?.Invoke();
        try
        {
            LatestRelease = await PixoRelease.LatestAsync(_updateLifetime.Token);
            UpdateCheckedAt = DateTime.Now;
            UpdateCheckFailed = false;
        }
        catch (Exception ex)
        {
            if (_updateLifetime.IsCancellationRequested) return;
            UpdateCheckFailed = true;
            AppLog.Write("Update check failed: " + ex.GetType().Name);
        }
        finally { CheckingUpdates = false; }

        if (_updateLifetime.IsCancellationRequested) return;
        bool retry = UpdateCheckFailed || (UpdateAvailable && LatestRelease?.Installer == null);
        _updateDue = DateTime.UtcNow.AddHours(retry ? 1 : 12);
        UpdateChanged?.Invoke();
        if (manual && UpdateAvailable && !UpdateCheckFailed && LatestRelease?.Installer != null)
            UpdateSeen();
        else TryUpdateAlert();
        ScheduleNextCheck();
    }

    void UpdateSeen()
    {
        string version = LatestRelease!.Version.ToString();
        if (_settings.UpdateNotified == version) return;
        _settings.UpdateNotified = version;
        _settings.Save();
    }

    void TryUpdateAlert()
    {
        if (!_settings.CheckUpdates || !UpdateAvailable || UpdateCheckFailed ||
            LatestRelease is not { Installer: not null } release || _settings.UpdateNotified == release.Version.ToString()) return;
        // Retry after quiet periods without interrupting a game, presentation, or transfer.
        if (_mode is not (Mode.Slim or Mode.Idle or Mode.Media) || _hidden || Unseen || InGame ||
            _presenter || _focus.IsOn || _settings.Locked || SilencedByMeeting("update", false)) return;
        ShowOsd("update", "\uE896", null, string.Format(Loc.T("Pixo {0} is available"), release.Version),
            Loc.T("Click to view the update"), null, seconds: 8,
            onClick: () => PreferencesWindow.ShowFor(this, PreferencesWindow.UpdatesSection));
        if (_mode == Mode.Osd && _osd?.Kind == "update") UpdateSeen();
    }
}
