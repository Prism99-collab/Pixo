using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using DynamicNotch.Services;

namespace DynamicNotch;

public sealed partial class PreferencesWindow
{
    readonly CancellationTokenSource _rollbackLifetime = new();
    PixoRelease? _previous;
    string? _rollbackMessage;
    bool _rollbackBusy;

    void RollbackSection()
    {
        Label(Loc.T("Roll back an update"));
        var box = new StackPanel();
        var buttons = new WrapPanel();
        string message = Loc.T("Find the previous stable installer for this PC on GitHub.");
        if (_previous is { Installer: { } url } release)
        {
            message = Loc.T("Download the installer, then select it here to verify its SHA-256 checksum before running setup. Older versions may lack recent fixes and settings.");
            buttons.Children.Add(PillButton("\uE896", string.Format(Loc.T("Download {0}"), $"{release.Version} · {release.Architecture}"),
                () => Launch(url), primary: false));
            buttons.Children.Add(PillButton("\uE73E", Loc.T("Verify and install…"), () => _ = VerifyRollback(release), primary: false));
            buttons.Children.Add(PillButton("\uE8A7", Loc.T("Release notes"), () => Launch(release.Notes), primary: false));
        }
        else buttons.Children.Add(PillButton("\uE777", Loc.T("Find previous version"), () => _ = FindPrevious(), primary: false));
        box.Children.Add(new TextBlock { Text = _rollbackMessage ?? message, FontSize = 12.5, Foreground = Dim,
            TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 0, 0, 12) });
        buttons.IsEnabled = !_rollbackBusy;
        box.Children.Add(buttons);
        _content.Children.Add(CardOf(box, new Thickness(16)));
    }

    void RollbackStatus(string? message, bool busy)
    {
        _rollbackMessage = message;
        _rollbackBusy = busy;
        if (IsLoaded && _sec == Sec.Updates && _query.Length == 0) RenderContent(_scroll.VerticalOffset);
    }

    async Task FindPrevious()
    {
        if (_rollbackBusy) return;
        RollbackStatus(Loc.T("Checking for updates…"), true);
        try
        {
            _previous = await PixoRelease.PreviousAsync(_rollbackLifetime.Token);
            RollbackStatus(_previous == null ? Loc.T("No earlier installer with a checksum was found.") : null, false);
        }
        catch { RollbackStatus(Loc.T("Couldn't reach GitHub. Please try again."), false); }
    }

    async Task VerifyRollback(PixoRelease release)
    {
        if (_rollbackBusy) return;
        var picker = new Microsoft.Win32.OpenFileDialog
        {
            Title = Loc.T("Select the downloaded installer"), Filter = "Pixo (*.exe)|*.exe", CheckFileExists = true
        };
        if (picker.ShowDialog(this) != true) return;
        if (!string.Equals(Path.GetExtension(picker.FileName), ".exe", StringComparison.OrdinalIgnoreCase))
        {
            RollbackStatus(Loc.T("Select the downloaded installer"), false);
            return;
        }
        RollbackStatus(Loc.T("Verifying installer…"), true);
        try
        {
            // Deny writers and replacement from the start of hashing through process launch.
            using var file = new FileStream(picker.FileName, FileMode.Open, FileAccess.Read, FileShare.Read,
                65536, FileOptions.Asynchronous | FileOptions.SequentialScan);
            if (!await release.MatchesAsync(file, _rollbackLifetime.Token))
            {
                RollbackStatus(Loc.T("Checksum mismatch. Download the installer again."), false);
                return;
            }
            if (_rollbackLifetime.IsCancellationRequested || _sec != Sec.Updates || _query.Length != 0)
            {
                RollbackStatus(null, false);
                return;
            }
            var question = string.Format(Loc.T("Install Pixo {0} over {1}? Save your work first. Setup will close Pixo. Older versions may lack security fixes and update alerts."), release.Version, Version);
            if (MessageBox.Show(this, question, Loc.T("Roll back an update"), MessageBoxButton.YesNo,
                MessageBoxImage.Warning, MessageBoxResult.No) == MessageBoxResult.Yes)
            {
                Process.Start(new ProcessStartInfo(picker.FileName) { UseShellExecute = true })?.Dispose();
            }
            RollbackStatus(null, false);
        }
        catch { RollbackStatus(Loc.T("Could not verify or start the installer."), false); }
    }
}
