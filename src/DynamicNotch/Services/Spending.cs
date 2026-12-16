using System.Globalization;

namespace DynamicNotch.Services;

internal static class Spending
{
    public static bool TryLimit(string input, out decimal amount)
    {
        input = input.Trim().Replace(',', '.');
        if (input.Length == 0) { amount = 0; return true; }
        return decimal.TryParse(input, NumberStyles.AllowDecimalPoint, CultureInfo.InvariantCulture,out amount) &&
            amount is >= 0 and <= 1_000_000 && decimal.Round(amount,2) == amount;
    }

    public static DateTime Start(DateTime today, bool month)
    {
        var week = today.Date.AddDays(-6);
        var first = new DateTime(today.Year,today.Month,1);
        return month && first < week ? first : week;
    }

    internal record Totals(UsageLedger.Summary Day, UsageLedger.Summary Month);
    public static Totals Calculate(IEnumerable<UsageLedger.Entry> rows, DateTime today)
    {
        var month = rows.Where(r => r.Day >= new DateTime(today.Year,today.Month,1) && r.Day <= today.Date).ToList();
        return new(UsageLedger.Sum(month.Where(r => r.Day == today.Date)),UsageLedger.Sum(month));
    }

    public static bool Due(decimal limit, UsageLedger.Summary total, string stamp, string previous) =>
        limit > 0 && total.HasPrice && total.Usd >= limit && stamp != previous;
}
