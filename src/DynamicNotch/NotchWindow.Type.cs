using System.Runtime.CompilerServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Documents;
using System.Windows.Media;

namespace DynamicNotch;

/// <summary>
/// The notch's type (Preferences → Appearance → Text):
///  • the font of its text: the system's Segoe UI by default, or another one found on every Windows PC (and Nunito,
///    which Pixo carries). Icons keep their icon font, numbers set in a monospace keep it, and the themes that bring
///    their own type (Neon, Coffee) keep theirs;
///  • how sharp the text is drawn: Soft (smoothed, no snapping to pixels), Standard, Sharp (each letter snapped to the
///    screen's pixels) or Crisp (no smoothing at all: hard pixel edges).
/// A change applies at once: the texts on screen take the new font, the ones made later are made in it.
/// </summary>
public partial class NotchWindow
{
    static FontFamily? _userFont;
    static readonly FontFamily UiTextDefault = new("Segoe UI Variable Text, Segoe UI");
    static readonly FontFamily DisplayDefault = new("Segoe UI Variable Display, Segoe UI");
    /// <summary>The notch's text font: yours, else Segoe UI Variable.</summary>
    static FontFamily UiText => _userFont ?? UiTextDefault;
    /// <summary>The larger titles' font (Segoe's display cut by default; yours when you chose one).</summary>
    static FontFamily DisplayText => _userFont ?? DisplayDefault;

    // each text whose font was swapped, with the one it had (so "Default" gives each its own back, display cut included)
    static readonly ConditionalWeakTable<DependencyObject, FontFamily> _fontOwn = new();

    /// <summary>The fonts offered: a few that every Windows PC has (only those found on this one), and Nunito, which Pixo carries.</summary>
    internal static (string Key, string Name)[] FontChoices()
    {
        string[] wanted =
        {
            "Segoe UI", "Bahnschrift", "Calibri", "Candara", "Corbel", "Trebuchet MS", "Verdana", "Tahoma", "Arial",
            "Georgia", "Cambria", "Sitka Text", "Constantia", "Ink Free", "Segoe Print", "Comic Sans MS",
        };
        var have = new HashSet<string>(Fonts.SystemFontFamilies.Select(f => f.Source), StringComparer.OrdinalIgnoreCase);
        var list = new List<(string, string)> { ("", "Segoe UI Variable") };
        list.AddRange(wanted.Where(have.Contains).Select(n => (n, n)));
        list.Add(("nunito", "Nunito"));
        return list.ToArray();
    }

    static FontFamily? FontFor(string key) => key switch
    {
        "" or null => null,
        "nunito" => CoffeeBody,
        _ => new FontFamily(key + ", Segoe UI"),
    };

    /// <summary>Your font, on the window and on every text made with the notch's own font (at start, on a change, after a theme).</summary>
    void ApplyUserFont()
    {
        var before = _userFont;
        _userFont = FontFor(_settings.NotchFont);
        if (before == null && _userFont == null) return; // (nothing chosen, nothing to undo)
        if (_themeFont == null) FontFamily = UiText; // (a theme with its own type dresses the window itself)
        RetypeUser(this, before);
    }

    static bool IsNotchFont(FontFamily f, FontFamily? before) =>
        f.Source.StartsWith("Segoe UI Variable", StringComparison.OrdinalIgnoreCase) || before != null && f.Source == before.Source;

    void RetypeUser(DependencyObject node, FontFamily? before)
    {
        if (node is TextBlock or Control && node.ReadLocalValue(TextElement.FontFamilyProperty) is FontFamily set && IsNotchFont(set, before))
        {
            if (!_fontOwn.TryGetValue(node, out _)) _fontOwn.Add(node, set);
            var own = _fontOwn.TryGetValue(node, out var o) ? o : set;
            node.SetValue(TextElement.FontFamilyProperty, _userFont ?? own);
        }
        int n = node is Visual or System.Windows.Media.Media3D.Visual3D ? VisualTreeHelper.GetChildrenCount(node) : 0;
        for (int i = 0; i < n; i++) RetypeUser(VisualTreeHelper.GetChild(node, i), before);
    }

    /// <summary>How sharp the notch's text is drawn.</summary>
    void ApplyTextSharpness()
    {
        // Standard: letters fitted to the screen's pixels where pixels are big (100–125 %, where free-floating letters
        // look soft), and laid out freely where they're small enough not to show it (150 % and up)
        double dpi = VisualTreeHelper.GetDpi(this).DpiScaleX;
        var standard = dpi < 1.4 ? TextFormattingMode.Display : TextFormattingMode.Ideal;
        var (mode, render, hint) = _settings.TextSharpness switch
        {
            "soft" => (TextFormattingMode.Ideal, TextRenderingMode.Grayscale, TextHintingMode.Animated),
            "sharp" => (TextFormattingMode.Display, TextRenderingMode.Grayscale, TextHintingMode.Fixed),
            "crisp" => (TextFormattingMode.Display, TextRenderingMode.Aliased, TextHintingMode.Fixed),
            _ => (standard, TextRenderingMode.Grayscale, TextHintingMode.Fixed),
        };
        TextOptions.SetTextFormattingMode(this, mode);
        TextOptions.SetTextRenderingMode(this, render);
        TextOptions.SetTextHintingMode(this, hint);
        TextOptions.SetTextHintingMode(Expanded, hint);
    }

    // Preferences
    internal void PrefSetFont(string key)
    {
        _settings.NotchFont = key;
        _settings.Save();
        ApplyUserFont();
    }

    internal void PrefSetSharpness(string key)
    {
        _settings.TextSharpness = key;
        _settings.Save();
        ApplyTextSharpness();
    }
}
