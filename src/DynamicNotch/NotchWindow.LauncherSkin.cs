using DynamicNotch.Controls;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Animation;

namespace DynamicNotch;

/// <summary>
/// The search dressed for each theme, so it always belongs to the notch around it:
///  • Original: dark glass, your accent colour, lines that ease up into place;
///  • Neon: a night-black HUD with a cyan rim, yellow type, lines that flicker on, a scan and corner brackets;
///  • Prism: smoked opal with an ice highlight and a fine spectrum edge;
///  • Crystal: amethyst, its rim split like a cut gem, a frosted-pane highlight with a glint (NotchWindow.Crystal);
///  • Coffee: dark roast lit from below, a crema rim, the brew of the hour (NotchWindow.Coffee);
///  • Abyss: the deep sea, a glow rising from below, a bioluminescent edge, lines that rise slowly like bubbles.
/// Everything here is brushes and short animations (no effects, no blur), so every theme stays light while you type.
/// </summary>
public partial class NotchWindow
{
    enum Arrival { Flicker, Ease, Drop, Glint, Rise }

    sealed record LaunchSkin(
        string Key, Brush Panel, Brush Rim, double RimWidth, Color Accent,
        Brush SelFill, Brush? SelEdge, Thickness SelEdgeWidth, double SelRadius,
        Color Lit, Color Label, Color Line, Color Prompt, Color Glyph, Color? Scan, Arrival Arrive, double RowRadius);

    LaunchSkin? _skin;
    (string Theme, Color Accent, string? Brew) _skinFor;

    /// <summary>The look for the theme in use (made once per theme and accent).</summary>
    LaunchSkin Skin
    {
        get
        {
            string key = _cyber ? "neon" : ThemeKey;
            // Called repeatedly while building rows. Avoid formatting a color
            // and allocating a new string on each cache hit.
            var brew = key == "coffee" ? _look?.Coffee ?? BrewNow(DateTime.Now) : null;
            var id = (key, _accent, brew?.Key);
            if (_skin != null && _skinFor == id) return _skin;
            _skinFor = id;
            return _skin = key switch
            {
                "neon" => new LaunchSkin(key,
                    Frozen(Color.FromArgb(0xFA, 0x03, 0x08, 0x0C)), Frozen(Color.FromArgb(0x70, CyCyan.R, CyCyan.G, CyCyan.B)), 1, CyCyan,
                    Frozen(Color.FromArgb(0x2A, CyCyan.R, CyCyan.G, CyCyan.B)), Frozen(CyYellow), new Thickness(2, 0, 0, 0), 0,
                    CyYellow, Color.FromArgb(0xC4, 0xFF, 0xFF, 0xFF), Color.FromArgb(0x90, CyCyan.R, CyCyan.G, CyCyan.B), CyYellow, CyCyan, CyCyan, Arrival.Flicker, 0),

                "liquid" => PrismSkin(),
                "crystal" => CrystalSkin(),
                "abyss" => AbyssSkin(),
                "g6" => DuskSkin(),
                "coffee" => CoffeeSkin(brew!),
                "minimal" => MinimalSkin(),
                "mono" => MonoSkin(),
                _ => OriginalSkin(),
            };
        }
    }

    LaunchSkin OriginalSkin()
    {
        var a = LaunchAccent;
        return new LaunchSkin("original",
            Frozen(Color.FromArgb(0xFA, 0x10, 0x11, 0x15)), Frozen(Color.FromArgb(0x1E, 0xFF, 0xFF, 0xFF)), 0, a,
            Frozen(Color.FromArgb(0x26, a.R, a.G, a.B)), null, new Thickness(0), 8,
            Colors.White, Color.FromArgb(0xC4, 0xFF, 0xFF, 0xFF), Color.FromArgb(0x30, 0xFF, 0xFF, 0xFF), Color.FromArgb(0xB0, 0xFF, 0xFF, 0xFF),
            Color.FromArgb(0xD0, 0xFF, 0xFF, 0xFF), null, Arrival.Ease, 8);
    }

    static LaunchSkin PrismSkin()
    {
        var panel = PrismArt.Band(.72,(A(C(30,20,46),226),0),(A(C(11,11,26),232),.45),(A(C(27,27,60),217),1));
        var selected = PrismArt.Band(.12,(A(PrismArt.Rose,47),0),(A(PrismArt.Iris,61),.55),(A(PrismArt.Ice,48),1));
        return new LaunchSkin("liquid", panel, PrismArt.Edge, 1, PrismArt.Ice, selected, PrismArt.Edge, new Thickness(1), 10,
            C(250,242,255), C(200,197,225), A(PrismArt.Iris,95), PrismArt.Ice,
            C(220,218,252), PrismArt.Rose, Arrival.Glint, 10);
    }

    static LaunchSkin AbyssSkin()
    {
        Color teal = Color.FromRgb(0x2E, 0xE6, 0xD6);
        // the deep, lit from below
        var panel = new RadialGradientBrush { Center = new Point(0.5, 1.15), GradientOrigin = new Point(0.5, 1.15), RadiusX = 0.9, RadiusY = 0.9 };
        panel.GradientStops.Add(new GradientStop(Color.FromArgb(0xFC, 0x06, 0x2A, 0x2E), 0));
        panel.GradientStops.Add(new GradientStop(Color.FromArgb(0xFC, 0x04, 0x12, 0x18), 0.55));
        panel.GradientStops.Add(new GradientStop(Color.FromArgb(0xFC, 0x02, 0x07, 0x0C), 1));
        var sel = new LinearGradientBrush(Color.FromArgb(0x38, teal.R, teal.G, teal.B), Color.FromArgb(0x06, teal.R, teal.G, teal.B), 0);
        return new LaunchSkin("abyss", Frozen(panel), Frozen(Color.FromArgb(0x48, teal.R, teal.G, teal.B)), 1, teal,
            Frozen(sel), Frozen(Color.FromArgb(0xC0, teal.R, teal.G, teal.B)), new Thickness(2, 0, 0, 0), 6,
            Color.FromRgb(0x6C, 0xF6, 0xEA), Color.FromArgb(0xD4, teal.R, teal.G, teal.B), Color.FromArgb(0x58, teal.R, teal.G, teal.B), teal,
            Color.FromArgb(0xD8, 0x9C, 0xF3, 0xEA), null, Arrival.Rise, 6);
    }

    /// <summary>
    /// The panel as tinted glass: the theme's own backdrop (Dusk's sky and palms, Abyss's glow, Neon's grid…) shows
    /// through it, held still while you type, so the search and the chat look like part of the notch, not a window on it.
    /// </summary>
    Brush SeeThrough(Brush panel)
    {
        var b = panel.CloneCurrentValue();
        b.Opacity = _cyber ? 0.9 : ThemeKey is "g6" or "coffee" ? 0.55 : 0.62; // light enough to see the theme, dark enough to read on
        b.Freeze();
        return b;
    }

    /// <summary>How a new line comes in, in this theme's manner.</summary>
    void ArriveRow(UIElement el, TranslateTransform tt, int order)
    {
        var arrive = Skin.Arrive;
        int step = arrive == Arrival.Rise ? 20 : 14;
        var delay = TimeSpan.FromMilliseconds(Math.Min(order, 8) * step);
        tt.BeginAnimation(TranslateTransform.YProperty, null);
        tt.BeginAnimation(TranslateTransform.XProperty, null);
        tt.X = tt.Y = 0;
        el.Opacity = 0;
        switch (arrive)
        {
            case Arrival.Flicker: // a HUD switching on
                var flicker = new DoubleAnimationUsingKeyFrames { BeginTime = delay, Duration = TimeSpan.FromMilliseconds(150) };
                flicker.KeyFrames.Add(new DiscreteDoubleKeyFrame(0, KeyTime.FromTimeSpan(TimeSpan.Zero)));
                flicker.KeyFrames.Add(new DiscreteDoubleKeyFrame(0.85, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(30))));
                flicker.KeyFrames.Add(new DiscreteDoubleKeyFrame(0.3, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(65))));
                flicker.KeyFrames.Add(new LinearDoubleKeyFrame(1, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(150))));
                el.BeginAnimation(OpacityProperty, flicker);
                tt.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(-12, 0, TimeSpan.FromMilliseconds(170)) { BeginTime = delay, EasingFunction = Out });
                break;
            case Arrival.Drop: // a drop of glass settling, with the slightest give
                el.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(170)) { BeginTime = delay });
                tt.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(-9, 0, TimeSpan.FromMilliseconds(300)) { BeginTime = delay, EasingFunction = Settle });
                break;
            case Arrival.Glint: // light catching an edge
                el.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(150)) { BeginTime = delay });
                tt.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(9, 0, TimeSpan.FromMilliseconds(200)) { BeginTime = delay, EasingFunction = Out });
                break;
            case Arrival.Rise: // slow, like something floating up from the deep
                el.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(240)) { BeginTime = delay });
                tt.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(12, 0, TimeSpan.FromMilliseconds(320)) { BeginTime = delay, EasingFunction = Float });
                break;
            default:
                el.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(130)) { BeginTime = delay });
                tt.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(5, 0, TimeSpan.FromMilliseconds(170)) { BeginTime = delay, EasingFunction = Out });
                break;
        }
    }

    static readonly IEasingFunction Settle = new BackEase { EasingMode = EasingMode.EaseOut, Amplitude = 0.17 };
    static readonly IEasingFunction Float = new QuadraticEase { EasingMode = EasingMode.EaseOut };

    /// <summary>The panel, the prompt, the box and the underline in this theme's colours.</summary>
    void StyleLauncher()
    {
        if (_launch == null || _launchBox == null || _launchPrompt == null) return;
        var s = Skin;
        _launch.Background = SeeThrough(s.Panel);
        _launch.BorderBrush = s.Rim;
        _launch.BorderThickness = new Thickness(s.RimWidth);
        _launchPrompt.Text = _cyber ? "›" : "";
        _launchPrompt.FontFamily = _cyber ? CyFont : (FontFamily)FindResource("IconFont");
        _launchPrompt.FontSize = _cyber ? 22 : 14;
        _launchPrompt.Foreground = Frozen(s.Prompt);
        _launchBox.FontFamily = _cyber ? CyFont : DisplayText;
        _launchBox.Foreground = _cyber ? Frozen(CyYellow) : Brushes.White;
        _launchBox.CaretBrush = Frozen(s.Accent);
        _launchBox.SelectionBrush = Frozen(s.Accent);
        if (_launchLine != null) _launchLine.Background = s.Key == "liquid"
            ? PrismArt.Edge
            : Frozen(s.Line);
        if (_selScan != null && s.Scan is { } scan) _selScan.Fill = Frozen(scan);
        if (_scrollThumb != null) _scrollThumb.Background = Frozen(Color.FromArgb(0x70, s.Accent.R, s.Accent.G, s.Accent.B));
        StylePane();
        PaintMic();
        _keysShown = null;
    }
}
