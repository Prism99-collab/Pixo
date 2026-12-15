using System.Windows;
using System.Windows.Controls;
using DynamicNotch.Services;

namespace DynamicNotch;

public sealed partial class PreferencesWindow
{
    void RecoverySection()
    {
        Label(Loc.T("Crash recovery"));
        var history = RecoveryHistory.Local.Read();
        if (history.Length == 0)
        {
            Note(Loc.T("No recent errors recorded on this PC."));
            return;
        }
        var panel = new StackPanel();
        foreach (var entry in history)
        {
            string kind = entry.Failure switch
            {
                RecoveryHistory.Kind.Startup => Loc.T("Startup failed"),
                RecoveryHistory.Kind.Fatal => Loc.T("Unexpected exit"),
                _ => Loc.T("Error handled")
            };
            string detail = $"Pixo {entry.Build}  ·  {entry.Error}  ·  {TimeSpan.FromSeconds(Math.Clamp(entry.UptimeSeconds, 0, int.MaxValue)):g}";
            if (entry.RestartPaused) detail += "  ·  " + Loc.T("Restart paused after repeated crashes");
            if (entry.Reopened is { } at) detail += "  ·  " + string.Format(Loc.T("Reopened {0}"), at.LocalDateTime.ToString("g"));
            panel.Children.Add(new TextBlock { Text = $"{entry.At.LocalDateTime:g}   {kind}", Foreground = Text,
                FontSize = 13, FontWeight = FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap });
            panel.Children.Add(new TextBlock { Text = detail, Foreground = Dim, FontSize = 12,
                TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 3, 0, 12) });
        }
        panel.Children.Add(PillButton("\uE74D", Loc.T("Clear recovery history"), () =>
        {
            if (RecoveryHistory.Local.Clear()) RenderContent(_scroll.VerticalOffset);
            else MessageBox.Show(this, Loc.T("Could not clear recovery history."));
        }, primary: false));
        _content.Children.Add(CardOf(panel, new Thickness(16)));
        Note(Loc.T("Last 10 events on this PC. Times show how long Pixo ran before each error."), 5);
    }
}
