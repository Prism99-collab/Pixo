using System.Windows;
using System.Windows.Controls;
using DynamicNotch.Services;

namespace DynamicNotch;

public sealed partial class PreferencesWindow
{
    void RefreshUpdates()
    {
        RenderNav();
        if (_sec == Sec.Updates && _query.Length == 0) RenderContent(_scroll.VerticalOffset);
    }

    void UpdatesView()
    {
        var release = _notch.LatestRelease;
        bool available = _notch.UpdateAvailable;
        bool checking = _notch.CheckingUpdates;
        bool failed = _notch.UpdateCheckFailed;
        string status = checking ? Loc.T("Checking for updates…")
            : failed ? Loc.T("Couldn't reach GitHub. Please try again.")
            : available ? string.Format(Loc.T("Pixo {0} is available"), release!.Version)
            : release == null ? Loc.T("Check for a new version")
            : Loc.T("Pixo is up to date");

        Label(Loc.T("Updates"));
        var panel = new StackPanel();
        panel.Children.Add(new TextBlock
        {
            Text = status, Foreground = !checking && !failed && release != null ? Good : Text,
            FontSize = 18, FontWeight = FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap
        });
        string detail = string.Format(Loc.T("Installed version {0}"), Version);
        if (_notch.UpdateCheckedAt is { } date)
            detail += "   •   " + string.Format(Loc.T("Last checked {0}"), date.ToString("g"));
        panel.Children.Add(new TextBlock
        {
            Text = detail, FontSize = 12.5, Foreground = Dim, TextWrapping = TextWrapping.Wrap,
            Margin = new Thickness(0, 6, 0, 14)
        });
        var actions = new WrapPanel();
        if (available && release?.Installer is { } installer)
        {
            string arch = release.Architecture == "arm64" ? "ARM64" : "x64";
            actions.Children.Add(PillButton("\uE896", string.Format(Loc.T("Download {0}"), arch),
                () => Launch(installer), primary: true));
        }
        var check = PillButton("\uE895", Loc.T("Check now"), () => _ = _notch.CheckUpdatesAsync(manual: true),
            primary: !available || release?.Installer == null);
        check.IsEnabled = !checking;
        actions.Children.Add(check);
        actions.Children.Add(PillButton("\uE8A7", Loc.T("Release notes"),
            () => Launch(release?.Notes ?? PixoRelease.Releases + "/latest"), primary: false));
        foreach (Button action in actions.Children) action.Margin = new Thickness(0, 0, 8, 4);
        panel.Children.Add(actions);
        _content.Children.Add(CardOf(panel, new Thickness(20)));
        if (available)
            Note(release?.Installer == null ? Loc.T("The installer isn't ready yet. Check again later.")
                : Loc.T("Open the downloaded installer to finish updating."), 6);

        Label(Loc.T("Update alerts"));
        Card(Rows().Where(r => r.Sec == Sec.Updates));
        Note(Loc.T("Pixo checks public releases on GitHub. You choose when to download and install."), 6);
        RollbackSection();
    }
}
