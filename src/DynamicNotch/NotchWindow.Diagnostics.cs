using System.Windows.Threading;
using DynamicNotch.Services;

namespace DynamicNotch;

public partial class NotchWindow
{
    readonly DispatcherTimer _budgetTimer = new(DispatcherPriority.Background);
    bool _checkingBudget;
    internal void ConfigureSpending()
    {
        _budgetTimer.Stop();
        _budgetTimer.Tick -= BudgetTick;
        bool prune = UsageLedger.Monthly && _settings.AiMonthBudget <= 0;
        UsageLedger.Monthly = _settings.AiMonthBudget > 0;
        if (prune) _ = AiLimits.CostAsync();
        if (!UsageLedger.Monthly && _settings.AiDayBudget <= 0) return;
        _budgetTimer.Tick += BudgetTick;
        _budgetTimer.Interval = TimeSpan.FromSeconds(25);
        _budgetTimer.Start();
    }

    internal static Spending.Totals SpendTotals()
    {
        var providers = AiLimits.CostProviders.Where(p => AiLimits.Shown(p.Id)).Select(p => p.Id).ToHashSet();
        return Spending.Calculate((AiLimits.Rows ?? []).Where(r => providers.Contains(r.Provider)), DateTime.Today);
    }

    async void BudgetTick(object? sender, EventArgs args)
    {
        _budgetTimer.Interval = TimeSpan.FromMinutes(5);
        if (_checkingBudget || _screenOff || _pcLocked || InGame) return;
        _checkingBudget = true;
        try
        {
            await AiLimits.CostAsync();
            if (!_budgetTimer.IsEnabled || AiLimits.ScanFailed || _screenOff || _pcLocked || InGame) return;
            var totals = SpendTotals();
            string day = DateTime.Today.ToString("yyyy-MM-dd", System.Globalization.CultureInfo.InvariantCulture);
            string month = day[..7];
            bool daily = Spending.Due(_settings.AiDayBudget, totals.Day,day,_settings.AiDayAlert);
            bool monthly = Spending.Due(_settings.AiMonthBudget,totals.Month,month,_settings.AiMonthAlert);
            if (!daily && !monthly) return;
            var lines = new List<string>();
            if (daily) { lines.Add("Today " + totals.Day.Amount); _settings.AiDayAlert = day; }
            if (monthly) { lines.Add("Month " + totals.Month.Amount); _settings.AiMonthAlert = month; }
            _settings.Save();
            ShowOsd("ai", "\uE7F4", null, "AI usage estimate reached your alert", string.Join(" · ",lines),
                null, glyphBrush:Frozen(Warn), seconds:7, prio:Prio.High,
                onClick: () => PreferencesWindow.ShowFor(this,PreferencesWindow.DiagnosticsSection));
        }
        catch (Exception ex) { AppLog.Write("Budget check: " + ex.GetType().Name); }
        finally { _checkingBudget = false; }
    }

    internal IEnumerable<(string Name, string Detail)> DeviceChecks()
    {
        yield return ("Assistant", !_settings.AiChat ? "Disabled in AI chat" :
            !OpenRouter.HasKey ? "No provider key. Connect in AI chat." : "Key configured · " + OpenRouter.ProviderName);
        yield return ("PC actions", _settings.AiTools ? "Enabled" : "Disabled in AI chat");
        yield return ("Web search", !_settings.AiWeb ? "Disabled in AI chat" :
            WebTools.Engine == "google" && !GoogleSearch.Available ? "WebView2 unavailable. Using fallback search." : "Enabled");
        yield return ("Launcher shortcut", LauncherKeyTaken ? "In use by another app. Change it in Search." : LauncherKeyOf(_settings.SearchHotkey).Name);
        yield return ("File index", !_settings.SearchWholePc ? "Disabled in Search" :
            _fileIndex.Ready ? $"{_fileIndex.Count:N0} names" : Eco || InGame ? "Paused to conserve resources" : "Waiting for first scan");
        yield return ("Notifications", _notifications.Available ? _settings.NotificationAlerts ? "Windows access granted" : "Alerts disabled" :
            _notifications.Status == "Denied" ? "Allow notification access in Windows settings" :
            _notifications.Status == "not started" ? "Not started" : "Unavailable. Check Windows notification access.");
        yield return ("Displays", $"{System.Windows.Forms.Screen.AllScreens.Length} connected · {_scale:P0} scale");
        var found = AiLimits.CostProviders.Where(p => AiLimits.Found(p.Id)).Select(p => p.Name);
        yield return ("Usage sources", string.Join(", ",found) is { Length: > 0 } names ? names : "No supported local records detected");
        yield return ("Usage scan", AiLimits.ScanFailed ? "Failed. Refresh AI usage." : AiLimits.Rows == null ? "Not scanned yet" : "Local scan complete");
    }
}
