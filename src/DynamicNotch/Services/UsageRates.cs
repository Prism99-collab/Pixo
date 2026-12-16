using System.Text.RegularExpressions;

namespace DynamicNotch.Services;

// Standard text API prices, USD per million tokens. Keep unknown versions unpriced.
// https://developers.openai.com/api/docs/pricing/  https://ai.google.dev/gemini-api/docs/pricing
// https://platform.claude.com/docs/en/about-claude/pricing  https://console.groq.com/docs/models
internal static class UsageRates
{
    internal readonly record struct Rate(decimal Input, decimal Output, decimal Cached)
    {
        public decimal Price(long input, long output, long read, long shortWrite, long longWrite) =>
            (Input * (input + 1.25m * shortWrite + 2m * longWrite) + Output * output + Cached * read) / 1_000_000m;
    }

    public static Rate? Lookup(string source, string model, long input = 0)
    {
        var m = Regex.Replace(model.ToLowerInvariant(), @"-(?:\d{8}|\d{4}-\d{2}-\d{2})$", "");
        if (source == "claude") return m switch
        {
            "claude-fable-5-2" => new(8, 40, .20m),
            "claude-opus-5-5" => new(4, 20, .20m),
            "claude-sonnet-5-5" => new(2, 10, .10m),
            "claude-opus-5" or "claude-opus-4-8" or "claude-opus-4-7" or "claude-opus-4-6" or "claude-opus-4-5" => new(5, 25, .50m),
            "claude-3-opus" or "claude-opus-4" or "claude-opus-4-0" or "claude-opus-4-1" => new(15, 75, 1.50m),
            "claude-sonnet-5" => new(2, 10, .20m),
            "claude-sonnet-4" or "claude-sonnet-4-0" or "claude-sonnet-4-6" or "claude-sonnet-4-5" or
                "claude-3-7-sonnet" or "claude-3-5-sonnet" or "claude-3-sonnet" => new(3, 15, .30m),
            "claude-haiku-4-5" => new(1, 5, .10m),
            "claude-3-5-haiku" => new(.80m, 4, .08m),
            "claude-3-haiku" => new(.25m, 1.25m, .025m),
            _ => null
        };
        if (source == "chatgpt") return m switch
        {
            "gpt-6.3-astra" => new(8, 40, .40m),
            "gpt-6.2-sol" or "gpt-6.1-sol" => new(2, 10, .10m),
            "gpt-6.1-terra" => new(1, 5, .05m),
            "gpt-6-luna" => new(.10m, .50m, .01m),
            "gpt-6-astra" => new(10, 50, 1),
            "gpt-5.6-sol" => new(5, 30, .50m),
            "gpt-5.5" => new(5, 30, .50m),
            "gpt-5.4" => new(2.50m, 15, .25m),
            "gpt-5.4-mini" => new(.75m, 4.50m, .075m),
            "gpt-5.4-nano" => new(.20m, 1.25m, .02m),
            "gpt-5.3-codex" or "gpt-5.2-codex" or "gpt-5.2" => new(1.75m, 14, .175m),
            "gpt-5.1-codex" or "gpt-5.1-codex-max" or "gpt-5.1" or "gpt-5-codex" or "gpt-5" => new(1.25m, 10, .125m),
            "gpt-5-mini" or "gpt-5.1-codex-mini" => new(.25m, 2, .025m),
            "gpt-4o" => new(2.50m, 10, 1.25m),
            "gpt-4o-mini" => new(.15m, .6m, .075m),
            _ => null
        };
        if (source == "gemini") return m.Replace("models/", "") switch
        {
            "gemini-4-carbon" => new(4, 20, .20m),
            "gemini-3.1-pro-preview" or "gemini-3-pro-preview" => input > 200000 ? new(4, 18, .40m) : new(2, 12, .20m),
            "gemini-3.5-flash" => new(1.50m, 9, .15m),
            "gemini-3-flash-preview" => new(.50m, 3, .05m),
            "gemini-3.1-flash-lite" or "gemini-3.1-flash-lite-preview" => new(.25m, 1.50m, .025m),
            "gemini-2.5-pro" => input > 200000 ? new(2.50m, 15, .25m) : new(1.25m, 10, .125m),
            "gemini-2.5-flash" => new(.30m, 2.50m, .03m),
            "gemini-2.5-flash-lite" => new(.10m, .40m, .01m),
            _ => null
        };
        if (source == "groq") return m switch
        {
            "openai/gpt-oss-120b" => new(.33m, .71m, .33m),
            "openai/gpt-oss-20b" => new(.17m, .36m, .17m),
            _ => null
        };
        return null;
    }
}
