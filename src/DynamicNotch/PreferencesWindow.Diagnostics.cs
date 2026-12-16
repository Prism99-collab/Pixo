using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using DynamicNotch.Services;

namespace DynamicNotch;

public sealed partial class PreferencesWindow
{
    void DiagnosticsView()
    {
        void Line(StackPanel list, string label, string detail, string? note = null)
        {
            if (list.Children.Count > 0) list.Children.Add(Divider(14));
            var row = new Grid { Margin = new Thickness(14,9,14,9) };
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(155) });
            row.ColumnDefinitions.Add(new ColumnDefinition());
            row.Children.Add(new TextBlock { Text = label, FontSize = 12, Foreground = Text, TextWrapping = TextWrapping.Wrap });
            var info = new StackPanel();
            info.Children.Add(new TextBlock { Text = detail, FontSize = 12, Foreground = Dim, TextWrapping = TextWrapping.Wrap });
            if (!string.IsNullOrEmpty(note)) info.Children.Add(new TextBlock { Text = note, Foreground = Dim, FontSize = 11, TextWrapping = TextWrapping.Wrap });
            Grid.SetColumn(info,1);
            row.Children.Add(info);
            list.Children.Add(row);
        }

        Label("Assistant activity");
        Note(_notch.StopKeyStatus + " · Esc in chat also stops queued steps. Completed actions stay in place.");
        var actions = new WrapPanel { Margin = new Thickness(0,0,0,8) };
        void Add(string key, string label, Action run) =>
            actions.Children.Add(PillButton(key,label,run,primary:false));
        Add("\uE72C","Refresh", () => RenderContent());
        if (_notch.AssistantWorking) Add("\uE71A","Stop now", () => { _notch.StopAssistant(); RenderContent(); });
        var activity = new StackPanel();
        foreach (var item in _notch.Activity.Latest)
            Line(activity, $"{item.At:HH:mm:ss}   {item.Title}", item.Status, item.Detail);
        if (activity.Children.Count > 0) Add("\uE74D","Clear activity", () => { _notch.Activity.Clear(); RenderContent(); });
        _content.Children.Add(actions);
        if (activity.Children.Count == 0) Note("No steps yet. The last 50 appear here until Pixo exits. Message text and file names stay out of this list.");
        else _content.Children.Add(CardOf(new ScrollViewer { Content = activity, MaxHeight = 178,
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled }));

        Label("Spending alerts");
        Note("Set a USD threshold for the providers selected in AI usage. Zero turns an alert off. Pixo checks local estimates every five minutes and alerts once per period. It doesn’t block requests.");
        var fields = new WrapPanel { VerticalAlignment = VerticalAlignment.Center };
        TextBox Limit(string name, decimal value)
        {
            fields.Children.Add(new TextBlock { Text = name, Foreground = Text, FontSize = 12, VerticalAlignment = VerticalAlignment.Center });
            var box = new TextBox { Text = value.ToString("0.##"), Width = 78, Foreground = Text, Background = Brushes.Transparent,
                BorderThickness = new Thickness(0), Padding = new Thickness(7,5,7,5), MaxLength = 10 };
            System.Windows.Automation.AutomationProperties.SetName(box, name + " alert in USD");
            fields.Children.Add(FieldHost(box,new Thickness(7,0,16,0)));
            return box;
        }
        var day = Limit("Daily",_s.AiDayBudget);
        var month = Limit("Monthly",_s.AiMonthBudget);
        var state = new TextBlock { TextWrapping = TextWrapping.Wrap, FontSize = 12, Foreground = Dim, Margin = new Thickness(4,6,4,6) };
        void Totals()
        {
            var sample = NotchWindow.SpendTotals();
            state.Text = AiLimits.Rows == null ? "Open AI usage to see your totals." :
                $"Today {sample.Day.Amount}" + (_s.AiMonthBudget > 0 ? $"   ·   This month {sample.Month.Amount}" : "");
        }
        Totals();
        var save = PillButton("\uE73E","Save", async () =>
        {
            if (!Spending.TryLimit(day.Text,out var d) || !Spending.TryLimit(month.Text,out var m))
            { state.Text = "Enter a positive amount or zero, with up to two decimal places."; return; }
            if (_s.AiDayBudget != d) _s.AiDayAlert = "";
            if (_s.AiMonthBudget != m) _s.AiMonthAlert = "";
            _s.AiDayBudget = d;
            _s.AiMonthBudget = m;
            _s.Save();
            Saved();
            _notch.ConfigureSpending();
            state.Text = "Reading local usage…";
            await AiLimits.CostAsync();
            Totals();
        },primary:true);
        fields.Children.Add(save);
        _content.Children.Add(fields);
        _content.Children.Add(state);
        Note("Monthly alerts include available records since the first of this month. Unpriced models are excluded. Your provider bill may differ.");
        Label("Device checks");
        var devices = new StackPanel();
        foreach (var (name,detail) in _notch.DeviceChecks()) Line(devices,name,detail);
        _content.Children.Add(CardOf(devices));
    }
}
