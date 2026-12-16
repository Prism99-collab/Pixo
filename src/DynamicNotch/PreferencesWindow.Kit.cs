using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Effects;
using System.Windows.Shapes;
using DynamicNotch.Controls;
using DynamicNotch.Services;

namespace DynamicNotch;

/// <summary>
/// Settings' design kit: one palette (dark, light, or the notch theme's own colours), one radius scale, and the
/// controls built from them, so every section looks and behaves the same.
///  • surfaces: the window, the groups on it (a step lighter), and controls on a group (another step); hairlines
///    between rows, no borders around groups;
///  • text: primary, secondary, muted; the accent marks only what's on, and the one main button;
///  • a setting is a row: its name on the left, its switch, choice or button on the right;
///  • every control can be reached and used with the keyboard (Tab, Space, Enter), with a ring that shows only then.
/// </summary>
public sealed partial class PreferencesWindow
{
    // ───────────── the palette ─────────────

    /// <summary>The window's colours. Made once per build from the chosen look.</summary>
    sealed class Pal
    {
        public readonly Color Window, Group, Nav, Line, Raised, RaisedOn, Field, Menu, Ink, Soft, Faded, On, KnobOn, Off, Lead;
        public readonly bool Light;
        public readonly Brush WindowB, GroupB, NavB, LineB, LineHoverB, RaisedB, RaisedOnB, FieldB, MenuB, InkB, SoftB, FadedB, FaintB, LeadB, GroupEdgeB;

        public Pal(bool light, Color window, Color group, Color nav, Color line, Color raised, Color raisedOn, Color field, Color menu,
            Color ink, Color soft, Color faded, Color on, Color knobOn, Color off, Color lead)
        {
            (Light, Window, Group, Nav, Line, Raised, RaisedOn, Field, Menu, Ink, Soft, Faded, On, KnobOn, Off, Lead) =
                (light, window, group, nav, line, raised, raisedOn, field, menu, ink, soft, faded, on, knobOn, off, lead);
            WindowB = Frozen(window); GroupB = Frozen(group); NavB = Frozen(nav); LineB = Frozen(line); RaisedB = Frozen(raised); RaisedOnB = Frozen(raisedOn);
            FieldB = Frozen(field); MenuB = Frozen(menu); InkB = Frozen(ink); SoftB = Frozen(soft); FadedB = Frozen(faded); LeadB = Frozen(lead);
            LineHoverB = Frozen(Mix(line, ink, 0.18));
            FaintB = Frozen(Color.FromArgb(0x10, ink.R, ink.G, ink.B));
            GroupEdgeB = light ? Frozen(Color.FromArgb(0x14, 0, 0, 0)) : Brushes.Transparent;
        }

        /// <summary>Black and graphite: the dark look (the notch's Mono, as a window).</summary>
        public static Pal Dark() => new(false,
            window: Hex6("000000"), group: Hex6("0F0F0F"), nav: Hex6("1A1A1A"), line: Hex6("202020"), raised: Hex6("262626"), raisedOn: Hex6("363636"),
            field: Hex6("181818"), menu: Hex6("1C1C1C"), ink: Hex6("F5F5F5"), soft: Hex6("8A8A8A"), faded: Hex6("5C5C5C"),
            on: Hex6("30D158"), knobOn: Hex6("FFFFFF"), off: Hex6("3A3A3A"), lead: Hex6("F5F5F5"));

        /// <summary>White and light grey: the light look.</summary>
        public static Pal White() => new(true,
            window: Hex6("F2F2F4"), group: Hex6("FFFFFF"), nav: Hex6("E3E3E8"), line: Hex6("ECECEF"), raised: Hex6("EDEDF0"), raisedOn: Hex6("DCDCE2"),
            field: Hex6("F4F4F6"), menu: Hex6("FFFFFF"), ink: Hex6("111113"), soft: Hex6("6C6C74"), faded: Hex6("9C9CA4"),
            on: Hex6("34C759"), knobOn: Hex6("FFFFFF"), off: Hex6("D6D6DC"), lead: Hex6("111113"));

        /// <summary>A notch theme's colours as a window: its night for the background, its text, its accent for what's on.</summary>
        public static Pal Themed(Color bg, Color ink, Color accent)
        {
            Color Step(double f) => Mix(bg, ink, f);
            bool lightAccent = Luma(accent) > 0.55;
            return new(false,
                window: bg, group: Step(0.06), nav: Step(0.11), line: Step(0.13), raised: Step(0.16), raisedOn: Step(0.23),
                field: Step(0.09), menu: Step(0.12), ink: ink, soft: Mix(ink, bg, 0.42), faded: Mix(ink, bg, 0.62),
                on: accent, knobOn: lightAccent ? Mix(bg, Colors.Black, 0.3) : Colors.White, off: Step(0.24), lead: accent);
        }
    }

    /// <summary>The palette in use (one Settings window at a time).</summary>
    static Pal P = Pal.Dark();

    static Color Hex6(string rgb) => Color.FromRgb(System.Convert.ToByte(rgb[..2], 16), System.Convert.ToByte(rgb[2..4], 16), System.Convert.ToByte(rgb[4..], 16));
    static Color Mix(Color a, Color b, double t) => Color.FromRgb((byte)Math.Round(a.R + (b.R - a.R) * t), (byte)Math.Round(a.G + (b.G - a.G) * t), (byte)Math.Round(a.B + (b.B - a.B) * t));
    static string X(Color c) => $"#{c.R:X2}{c.G:X2}{c.B:X2}";
    static string X(Color c, byte a) => $"#{a:X2}{c.R:X2}{c.G:X2}{c.B:X2}";

    // ───────────── tokens (read from the palette) ─────────────

    static Brush Text => P.InkB;
    static Brush Dim => P.SoftB;
    static Brush Muted => P.FadedB;
    static Brush Faint => P.FaintB;
    static Brush Edge => P.LineB;
    static Brush EdgeHover => P.LineHoverB;
    static Brush Raised => P.RaisedB;
    static Brush Good => P.Light ? Frozen(Color.FromRgb(0x1F, 0x9D, 0x55)) : Frozen(Color.FromRgb(0x4C, 0xC3, 0x8A));
    static Brush Warn => P.Light ? Frozen(Color.FromRgb(0xB2, 0x6B, 0x00)) : Frozen(Color.FromRgb(0xF0, 0xB2, 0x4A));
    static Brush Danger => P.Light ? Frozen(Color.FromRgb(0xD0, 0x3A, 0x32)) : Frozen(Color.FromRgb(0xF0, 0x6A, 0x63));
    static readonly FontFamily IconFont = new("Segoe Fluent Icons, Segoe MDL2 Assets");
    static readonly FontFamily DisplayFont = new("Segoe UI Variable Display, Segoe UI");

    Brush CardBrush => P.GroupB;
    Brush SideBrush => P.WindowB;
    Brush WindowBrush => P.WindowB;
    /// <summary>The window's accent: white in the dark look, black in the light one, the theme's own colour otherwise.</summary>
    Color UiAccent => P.Lead;
    Brush Accent => P.LeadB;
    /// <summary>The accent, faintly: the background of what's picked.</summary>
    Brush AccentWash => Frozen(Color.FromArgb(0x26, UiAccent.R, UiAccent.G, UiAccent.B));
    /// <summary>Text on the accent: black on a light accent, white on a dark one.</summary>
    Brush AccentInk => Frozen(Luma(UiAccent) > 0.5 ? Color.FromRgb(0x0B, 0x0B, 0x0C) : Colors.White);
    static double Luma(Color c) => (0.2126 * c.R + 0.7152 * c.G + 0.0722 * c.B) / 255;
    string AccentHex => X(UiAccent);

    // ───────────── styles (made again with each build: they follow the palette) ─────────────

    Style _btn = null!, _btnPrimary = null!, _ghost = null!, _bare = null!, _switch = null!;
    readonly Dictionary<double, Style> _rings = new();

    void Kit()
    {
        _rings.Clear();
        string a = AccentHex, ink = Luma(UiAccent) > 0.5 ? "#0B0B0C" : "#FFFFFF";
        string text = X(P.Ink), raised = X(P.Raised), hover = X(P.Ink, 0x12), press = X(P.Ink, 0x0A), field = X(P.Field), line = X(P.Line), lineHover = X(Mix(P.Line, P.Ink, 0.18)), menu = X(P.Menu);
        const string ns = "xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'";
        Style Parse(string xaml) => (Style)System.Windows.Markup.XamlReader.Parse(xaml);

        // buttons are pills on the group, a step lighter than it
        _btn = Parse($@"
<Style TargetType='Button' {ns}>
  <Setter Property='Background' Value='{raised}' />
  <Setter Property='BorderBrush' Value='Transparent' />
  <Setter Property='Foreground' Value='{text}' />
  <Setter Property='Height' Value='30' />
  <Setter Property='Padding' Value='14,0' />
  <Setter Property='FontSize' Value='12.5' />
  <Setter Property='FontWeight' Value='SemiBold' />
  <Setter Property='Cursor' Value='Hand' />
  <Setter Property='HorizontalContentAlignment' Value='Center' />
  <Setter Property='Template'><Setter.Value>
    <ControlTemplate TargetType='Button'>
      <Grid x:Name='Root' SnapsToDevicePixels='True'>
        <Border CornerRadius='15' Background='{{TemplateBinding Background}}' BorderBrush='{{TemplateBinding BorderBrush}}' BorderThickness='1' />
        <Border x:Name='Hover' CornerRadius='15' Background='{hover}' Opacity='0' />
        <ContentPresenter Margin='{{TemplateBinding Padding}}' HorizontalAlignment='{{TemplateBinding HorizontalContentAlignment}}' VerticalAlignment='Center' />
      </Grid>
      <ControlTemplate.Triggers>
        <Trigger Property='IsMouseOver' Value='True'><Setter TargetName='Hover' Property='Opacity' Value='1' /></Trigger>
        <Trigger Property='IsPressed' Value='True'><Setter TargetName='Hover' Property='Opacity' Value='0.45' /></Trigger>
        <Trigger Property='IsEnabled' Value='False'><Setter TargetName='Root' Property='Opacity' Value='0.4' /></Trigger>
      </ControlTemplate.Triggers>
    </ControlTemplate>
  </Setter.Value></Setter>
</Style>");
        _btnPrimary = Parse($@"
<Style TargetType='Button' {ns}>
  <Setter Property='Background' Value='{a}' />
  <Setter Property='Foreground' Value='{ink}' />
  <Setter Property='Height' Value='30' />
  <Setter Property='Padding' Value='14,0' />
  <Setter Property='FontSize' Value='12.5' />
  <Setter Property='FontWeight' Value='SemiBold' />
  <Setter Property='Cursor' Value='Hand' />
  <Setter Property='Template'><Setter.Value>
    <ControlTemplate TargetType='Button'>
      <Border x:Name='Bd' CornerRadius='15' Background='{{TemplateBinding Background}}' Padding='{{TemplateBinding Padding}}' SnapsToDevicePixels='True'>
        <ContentPresenter HorizontalAlignment='{{TemplateBinding HorizontalContentAlignment}}' VerticalAlignment='Center' />
      </Border>
      <ControlTemplate.Triggers>
        <Trigger Property='IsMouseOver' Value='True'><Setter TargetName='Bd' Property='Opacity' Value='0.88' /></Trigger>
        <Trigger Property='IsPressed' Value='True'><Setter TargetName='Bd' Property='Opacity' Value='0.74' /></Trigger>
        <Trigger Property='IsEnabled' Value='False'><Setter TargetName='Bd' Property='Opacity' Value='0.4' /></Trigger>
      </ControlTemplate.Triggers>
    </ControlTemplate>
  </Setter.Value></Setter>
</Style>");
        // a quiet button: nothing until the pointer comes (icons, the sidebar, menus)
        _ghost = Parse($@"
<Style TargetType='Button' {ns}>
  <Setter Property='Background' Value='Transparent' />
  <Setter Property='Foreground' Value='{text}' />
  <Setter Property='Cursor' Value='Hand' />
  <Setter Property='HorizontalContentAlignment' Value='Center' />
  <Setter Property='Template'><Setter.Value>
    <ControlTemplate TargetType='Button'>
      <Border x:Name='Bd' CornerRadius='8' Background='{{TemplateBinding Background}}' Padding='{{TemplateBinding Padding}}' SnapsToDevicePixels='True'>
        <ContentPresenter HorizontalAlignment='{{TemplateBinding HorizontalContentAlignment}}' VerticalAlignment='Center' />
      </Border>
      <ControlTemplate.Triggers>
        <Trigger Property='IsMouseOver' Value='True'><Setter TargetName='Bd' Property='Background' Value='{hover}' /></Trigger>
        <Trigger Property='IsPressed' Value='True'><Setter TargetName='Bd' Property='Background' Value='{press}' /></Trigger>
        <Trigger Property='IsEnabled' Value='False'><Setter TargetName='Bd' Property='Opacity' Value='0.3' /></Trigger>
      </ControlTemplate.Triggers>
    </ControlTemplate>
  </Setter.Value></Setter>
</Style>");
        // a picture that's a button (theme, style and size cards): it draws itself
        _bare = Parse($@"
<Style TargetType='Button' {ns}>
  <Setter Property='Cursor' Value='Hand' />
  <Setter Property='Template'><Setter.Value>
    <ControlTemplate TargetType='Button'><ContentPresenter /></ControlTemplate>
  </Setter.Value></Setter>
</Style>");
        // a switch: a small track, the knob slides; on, the track takes the look's colour
        string off = X(P.Off), offHover = X(Mix(P.Off, P.Ink, 0.08)), on = X(P.On), knobOn = X(P.KnobOn);
        _switch = Parse($@"
<Style TargetType='ToggleButton' {ns}>
  <Setter Property='Cursor' Value='Hand' />
  <Setter Property='Template'><Setter.Value>
    <ControlTemplate TargetType='ToggleButton'>
      <Grid Width='36' Height='20' Background='Transparent'>
        <Border x:Name='Off' CornerRadius='10' Background='{off}' />
        <Border x:Name='OnTrack' CornerRadius='10' Background='{on}' Opacity='0' />
        <Ellipse x:Name='Knob' Width='16' Height='16' HorizontalAlignment='Left' Margin='2,0,0,0'>
          <Ellipse.Fill><SolidColorBrush Color='#FFFFFF' /></Ellipse.Fill>
          <Ellipse.RenderTransform><TranslateTransform /></Ellipse.RenderTransform>
        </Ellipse>
      </Grid>
      <ControlTemplate.Triggers>
        <Trigger Property='IsMouseOver' Value='True'><Setter TargetName='Off' Property='Background' Value='{offHover}' /></Trigger>
        <Trigger Property='IsEnabled' Value='False'><Setter Property='Opacity' Value='0.4' /></Trigger>
        <Trigger Property='IsChecked' Value='True'>
          <Trigger.EnterActions><BeginStoryboard><Storyboard>
            <DoubleAnimation Storyboard.TargetName='Knob' Storyboard.TargetProperty='(UIElement.RenderTransform).(TranslateTransform.X)' To='16' Duration='0:0:0.2'><DoubleAnimation.EasingFunction><CubicEase EasingMode='EaseOut' /></DoubleAnimation.EasingFunction></DoubleAnimation>
            <DoubleAnimation Storyboard.TargetName='OnTrack' Storyboard.TargetProperty='Opacity' To='1' Duration='0:0:0.15' />
            <ColorAnimation Storyboard.TargetName='Knob' Storyboard.TargetProperty='(Shape.Fill).(SolidColorBrush.Color)' To='{knobOn}' Duration='0:0:0.15' />
          </Storyboard></BeginStoryboard></Trigger.EnterActions>
          <Trigger.ExitActions><BeginStoryboard><Storyboard>
            <DoubleAnimation Storyboard.TargetName='Knob' Storyboard.TargetProperty='(UIElement.RenderTransform).(TranslateTransform.X)' To='0' Duration='0:0:0.2'><DoubleAnimation.EasingFunction><CubicEase EasingMode='EaseOut' /></DoubleAnimation.EasingFunction></DoubleAnimation>
            <DoubleAnimation Storyboard.TargetName='OnTrack' Storyboard.TargetProperty='Opacity' To='0' Duration='0:0:0.15' />
            <ColorAnimation Storyboard.TargetName='Knob' Storyboard.TargetProperty='(Shape.Fill).(SolidColorBrush.Color)' To='#FFFFFF' Duration='0:0:0.15' />
          </Storyboard></BeginStoryboard></Trigger.ExitActions>
        </Trigger>
      </ControlTemplate.Triggers>
    </ControlTemplate>
  </Setter.Value></Setter>
</Style>");
        _switch.Setters.Add(new Setter(FocusVisualStyleProperty, Ring(10)));

        // text boxes, password boxes and tooltips: in the palette, rounded, the accent while you type
        string fieldStyle(string type) => $@"
<Style TargetType='{type}' {ns}>
  <Setter Property='Foreground' Value='{text}' />
  <Setter Property='Background' Value='{field}' />
  <Setter Property='BorderBrush' Value='{line}' />
  <Setter Property='BorderThickness' Value='1' />
  <Setter Property='CaretBrush' Value='{text}' />
  <Setter Property='SelectionBrush' Value='{a}' />
  <Setter Property='Padding' Value='10,7' />
  <Setter Property='FontSize' Value='13' />
  <Setter Property='FocusVisualStyle' Value='{{x:Null}}' />
  <Setter Property='Template'><Setter.Value>
    <ControlTemplate TargetType='{type}'>
      <Border x:Name='Bd' CornerRadius='8' Background='{{TemplateBinding Background}}' BorderBrush='{{TemplateBinding BorderBrush}}' BorderThickness='{{TemplateBinding BorderThickness}}' SnapsToDevicePixels='True'>
        <ScrollViewer x:Name='PART_ContentHost' Focusable='False' Margin='{{TemplateBinding Padding}}' VerticalAlignment='{{TemplateBinding VerticalContentAlignment}}' HorizontalScrollBarVisibility='Hidden' VerticalScrollBarVisibility='{{TemplateBinding ScrollViewer.VerticalScrollBarVisibility}}' />
      </Border>
      <ControlTemplate.Triggers>
        <Trigger Property='IsMouseOver' Value='True'><Setter TargetName='Bd' Property='BorderBrush' Value='{lineHover}' /></Trigger>
        <Trigger Property='IsKeyboardFocused' Value='True'><Setter TargetName='Bd' Property='BorderBrush' Value='{a}' /></Trigger>
        <Trigger Property='IsEnabled' Value='False'><Setter TargetName='Bd' Property='Opacity' Value='0.5' /></Trigger>
      </ControlTemplate.Triggers>
    </ControlTemplate>
  </Setter.Value></Setter>
</Style>";
        Resources[typeof(TextBox)] = Parse(fieldStyle("TextBox"));
        Resources[typeof(PasswordBox)] = Parse(fieldStyle("PasswordBox"));
        Resources[typeof(ToolTip)] = Parse($@"
<Style TargetType='ToolTip' {ns}>
  <Setter Property='Foreground' Value='{text}' />
  <Setter Property='FontSize' Value='12' />
  <Setter Property='HasDropShadow' Value='False' />
  <Setter Property='Template'><Setter.Value>
    <ControlTemplate TargetType='ToolTip'>
      <Border Background='{menu}' BorderBrush='{lineHover}' BorderThickness='1' CornerRadius='7' Padding='9,5' Margin='0,2' MaxWidth='320'>
        <ContentPresenter><ContentPresenter.Resources><Style TargetType='TextBlock'><Setter Property='TextWrapping' Value='Wrap' /></Style></ContentPresenter.Resources></ContentPresenter>
      </Border>
    </ControlTemplate>
  </Setter.Value></Setter>
</Style>");
        Resources[typeof(ScrollBar)] = ScrollStyle();
    }

    /// <summary>The keyboard's ring (shown only when you move with the keyboard), for a shape of this radius.</summary>
    Style Ring(double radius)
    {
        if (_rings.TryGetValue(radius, out var s)) return s;
        var t = new ControlTemplate();
        var bd = new FrameworkElementFactory(typeof(Border));
        bd.SetValue(Border.CornerRadiusProperty, new CornerRadius(radius + 3));
        bd.SetValue(Border.BorderBrushProperty, Accent);
        bd.SetValue(Border.BorderThicknessProperty, new Thickness(2));
        bd.SetValue(MarginProperty, new Thickness(-3));
        bd.SetValue(SnapsToDevicePixelsProperty, true);
        t.VisualTree = bd;
        s = new Style { Setters = { new Setter(Control.TemplateProperty, t) } };
        return _rings[radius] = s;
    }

    // ───────────── pieces ─────────────

    static TextBlock Glyph(string glyph, double size, Brush brush) => new()
    {
        Text = glyph, FontFamily = IconFont, FontSize = size, Foreground = brush,
        HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, FlowDirection = FlowDirection.LeftToRight,
    };

    /// <summary>A button: a quiet one, or the accent one (one per place at most).</summary>
    Button PillButton(string? glyph, string text, Action act, bool primary)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        if (!string.IsNullOrEmpty(glyph)) row.Children.Add(new TextBlock { Text = glyph, FontFamily = IconFont, FontSize = 12, FontWeight = FontWeights.Normal, Margin = new Thickness(0, 1, text.Length > 0 ? 8 : 0, 0), VerticalAlignment = VerticalAlignment.Center });
        if (text.Length > 0) row.Children.Add(new TextBlock { Text = text, VerticalAlignment = VerticalAlignment.Center });
        var b = new Button { Content = row, Style = primary ? _btnPrimary : _btn, FocusVisualStyle = Ring(15) };
        if (text.Length == 0) { b.Width = 30; b.Padding = new Thickness(0); }
        b.Click += (_, _) => act();
        return b;
    }

    /// <summary>A chip in a row of picks: picked, it steps up a shade and its text brightens.</summary>
    void SetPill(Button b, bool on)
    {
        b.Background = on ? P.RaisedOnB : Raised;
        b.BorderBrush = on ? EdgeHover : Brushes.Transparent;
        b.Foreground = on ? Text : Dim;
    }

    /// <summary>A small icon-only button (move up and down, delete, play).</summary>
    Button IconButton(string glyph, string tip, Action act, bool enabled = true)
    {
        var b = new Button
        {
            Content = Glyph(glyph, 12, enabled ? Dim : Muted), Width = 30, Height = 30, Style = _ghost, FocusVisualStyle = Ring(8),
            ToolTip = Loc.T(tip), IsEnabled = enabled,
        };
        AutomationName(b, Loc.T(tip));
        b.MouseEnter += (_, _) => { if (b.Content is TextBlock g) g.Foreground = Text; };
        b.MouseLeave += (_, _) => { if (b.Content is TextBlock g) g.Foreground = b.IsEnabled ? Dim : Muted; };
        b.Click += (_, _) => act();
        return b;
    }

    /// <summary>
    /// A picture to pick (a theme, a size, a language): a tile a step lighter than its group, the picture inset in it
    /// and the name under it; the picked one is a shade lighter still, its name in full ink.
    /// </summary>
    Button PickCard(UIElement picture, string name, bool on, Action pick, string? sub = null)
    {
        var body = new StackPanel { Margin = new Thickness(7, 7, 7, 0) };
        body.Children.Add(picture);
        var words = new StackPanel { Margin = new Thickness(4, 8, 4, 9), HorizontalAlignment = sub == null ? HorizontalAlignment.Center : HorizontalAlignment.Left };
        var title = new TextBlock { Text = name, FontSize = 12.5, FontWeight = FontWeights.Medium, Foreground = on ? Text : Dim, TextTrimming = TextTrimming.CharacterEllipsis };
        words.Children.Add(title);
        if (sub != null) words.Children.Add(new TextBlock { Text = sub, FontSize = 11.5, Foreground = on ? Dim : Muted, Margin = new Thickness(0, 1, 0, 0), TextTrimming = TextTrimming.CharacterEllipsis });
        body.Children.Add(words);
        var card = new Border
        {
            Child = body, CornerRadius = new CornerRadius(10), Background = on ? P.RaisedOnB : Raised,
            BorderBrush = on ? EdgeHover : Brushes.Transparent, BorderThickness = new Thickness(1), // (the same thickness picked or not: nothing shifts)
        };
        var b = new Button { Content = card, Style = _bare, Margin = new Thickness(0, 0, 8, 8), FocusVisualStyle = Ring(10) };
        AutomationName(b, name);
        var rest = card.Background;
        var lit = Frozen(Mix(on ? P.RaisedOn : P.Raised, P.Ink, 0.05));
        b.MouseEnter += (_, _) => { card.Background = lit; if (!on) title.Foreground = Text; };
        b.MouseLeave += (_, _) => { card.Background = rest; if (!on) title.Foreground = Dim; };
        b.Click += (_, _) => { if (!on) pick(); };
        return b;
    }

    /// <summary>The picture of a pick card: a stage of its own height, its corners rounded inside the tile.</summary>
    static Border Stage(Grid stage)
    {
        stage.SizeChanged += (_, e) => stage.Clip = new RectangleGeometry(new Rect(0, 0, e.NewSize.Width, e.NewSize.Height), 6, 6);
        return new Border { Child = stage };
    }

    /// <summary>A grid of pick cards, sitting in a group like the rows do.</summary>
    void Tiles(System.Windows.Controls.Primitives.UniformGrid grid)
    {
        grid.Margin = new Thickness(0);
        _content.Children.Add(CardOf(grid, new Thickness(8, 8, 0, 0)));
    }

    static void AutomationName(DependencyObject d, string name) => System.Windows.Automation.AutomationProperties.SetName(d, name);

    /// <summary>Name the active section even when the selected navigation row is scrolled out of view.</summary>
    void Header(string title, string sub)
    {
        var header = new StackPanel { Tag = title, Margin = new Thickness(2, 0, 4, 18) };
        header.Children.Add(new TextBlock { Text = title, FontFamily = DisplayFont, FontSize = 25, FontWeight = FontWeights.SemiBold, Foreground = Text, TextWrapping = TextWrapping.Wrap });
        header.Children.Add(new TextBlock { Text = sub, Foreground = Dim, FontSize = 13, Margin = new Thickness(0, 3, 0, 0), TextWrapping = TextWrapping.Wrap });
        _content.Children.Add(header);
    }

    void Label(string text)
    {
        if (_content.Children.Count == 1 && _content.Children[0] is StackPanel { Tag: string title } && text == title) return;
        bool first = _content.Children.Count <= 1;
        _content.Children.Add(new TextBlock
        {
            Text = text, Tag = text, FontSize = 14, FontWeight = FontWeights.SemiBold, Foreground = Text, TextWrapping = TextWrapping.Wrap,
            Margin = new Thickness(4, first ? 0 : 16, 0, 9),
        });
    }

    /// <summary>A short line under a group, in the secondary colour.</summary>
    void Note(string text, double top = 0) => _content.Children.Add(new TextBlock
    {
        Text = text, FontSize = 12, Foreground = Dim, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(4, top + 2, 4, 8), LineHeight = 17,
    });

    void Card(IEnumerable<Row> rows)
    {
        var list = rows.ToList();
        if (list.Count == 0) return;
        var stack = new StackPanel();
        for (int i = 0; i < list.Count; i++)
        {
            if (i > 0) stack.Children.Add(Divider(44));
            stack.Children.Add(RowView(list[i]));
        }
        _content.Children.Add(CardOf(stack));
    }

    /// <summary>A hairline between rows, across the whole group (the inset some callers ask for is kept for their layout, not drawn).</summary>
    static Border Divider(double inset = 0) => new() { Height = 1, Background = Edge, Margin = new Thickness(inset, 0, inset > 0 ? 14 : 0, 0) };

    Border CardOf(UIElement child, Thickness? padding = null) => new()
    {
        CornerRadius = new CornerRadius(10), Background = CardBrush, BorderBrush = P.GroupEdgeB, BorderThickness = new Thickness(1),
        Padding = padding ?? new Thickness(0), Margin = new Thickness(0, 0, 0, 8), Child = child, ClipToBounds = false,
    };

    /// <summary>A setting with a switch: a small icon, its name and what it does; the whole row is the switch's label.</summary>
    FrameworkElement RowView(Row r)
    {
        var g = new Grid { MinHeight = 44, Background = Brushes.Transparent, Cursor = Cursors.Hand };
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(44) });
        g.ColumnDefinitions.Add(new ColumnDefinition());
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        var icon = Glyph(r.Glyph, 15, Dim);
        g.MouseEnter += (_, _) => { g.Background = Faint; icon.Foreground = Text; };
        g.MouseLeave += (_, _) => { g.Background = Brushes.Transparent; icon.Foreground = Dim; };
        icon.Margin = new Thickness(2, 0, 0, 0);
        g.Children.Add(icon);
        var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 10, 16, 10) };
        text.Children.Add(new TextBlock { Text = Loc.T(r.Title), FontSize = 13.5, FontWeight = FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap });
        if (r.Desc.Length > 0) text.Children.Add(new TextBlock { Text = Loc.T(r.Desc), FontSize = 12.5, Foreground = Dim, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 2, 0, 0), LineHeight = 16 });
        Grid.SetColumn(text, 1);
        g.Children.Add(text);
        var sw = new ToggleButton { Style = _switch, IsChecked = r.Get(), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 14, 0) };
        AutomationName(sw, Loc.T(r.Title));
        sw.Click += (_, _) =>
        {
            r.Set(sw.IsChecked == true);
            _notch.PrefChanged();
            sw.IsChecked = r.Get(); // some switches ask Windows first (FPS): show what really happened
            Saved();
        };
        Grid.SetColumn(sw, 2);
        g.Children.Add(sw);
        g.MouseLeftButtonUp += (_, e) =>
        {
            if (e.OriginalSource is DependencyObject d && FindUp<ToggleButton>(d)) return; // (the switch handles its own click)
            sw.IsChecked = !(sw.IsChecked == true);
            sw.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
        };
        return g;
    }

    // ───────────── choices ─────────────

    StackPanel? _choiceRows;

    /// <summary>
    /// One of a few. Short options sit on the setting's own row, on the right: a segmented strip when they fit, a menu
    /// when there are many. Sentences get a list with radio marks under the setting's name. Choices one after another
    /// share one group. Picking saves at once.
    /// </summary>
    void Choice(string title, (string Key, string Name)[] options, Func<string> get, Action<string> set, string? desc = null)
    {
        string now = get();
        if (!options.Any(o => o.Key == now) && options.Length > 0) now = options[0].Key;
        void Pick(string k)
        {
            set(k);
            _notch.PrefChanged();
            Saved();
        }
        bool sentences = options.Length <= 6 && options.Any(o => o.Name.Length > 26);
        if (sentences)
        {
            // right under a group's own label ("When one is done"), a second label ("Then") is one header too many
            bool underLabel = _content.Children.Count > 0 && _content.Children[^1] is TextBlock { FontWeight: var fw } last && fw == FontWeights.SemiBold && Equals(last.Tag, last.Text);
            if (!underLabel) Label(title);
            if (desc != null) Note(desc, top: -4);
            _content.Children.Add(RadioList(options, now, Pick));
            return;
        }
        bool fits = options.Length <= 5 && options.Sum(o => o.Name.Length) <= 34;
        FrameworkElement control = fits ? Segmented(options, now, Pick) : Dropdown(options, now, Pick);
        control.Margin = new Thickness(12, 0, 0, 0);
        control.VerticalAlignment = VerticalAlignment.Center;

        var row = new Grid { MinHeight = 44, Tag = title };
        row.ColumnDefinitions.Add(new ColumnDefinition());
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        var words = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(16, 10, 0, 10) };
        words.Children.Add(new TextBlock { Text = title, FontSize = 13, FontWeight = FontWeights.Medium, TextWrapping = TextWrapping.Wrap });
        if (desc != null) words.Children.Add(new TextBlock { Text = desc, FontSize = 11.5, Foreground = Dim, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 2, 0, 0), LineHeight = 16 });
        row.Children.Add(words);
        var right = new Border { Child = control, Margin = new Thickness(0, 0, 10, 0), VerticalAlignment = VerticalAlignment.Center };
        Grid.SetColumn(right, 1);
        row.Children.Add(right);
        // long options (a language, a narrow window) would squeeze the title to a letter a line: they go under it
        row.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        row.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        bool under = false;
        row.SizeChanged += (_, e) =>
        {
            if (e.NewSize.Width <= 0) return;
            control.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            bool want = e.NewSize.Width - control.DesiredSize.Width - 26 < 200;
            if (want == under) return;
            under = want;
            Grid.SetRow(right, want ? 1 : 0);
            Grid.SetColumn(right, want ? 0 : 1);
            Grid.SetColumnSpan(right, want ? 2 : 1);
            right.Margin = want ? new Thickness(16, 0, 12, 12) : new Thickness(0, 0, 10, 0);
            control.Margin = want ? new Thickness(0) : new Thickness(12, 0, 0, 0);
            control.HorizontalAlignment = want ? HorizontalAlignment.Left : HorizontalAlignment.Right;
            words.Margin = want ? new Thickness(16, 10, 16, 8) : new Thickness(16, 10, 0, 10);
        };

        // right after another choice's group: the same group, a hairline between
        if (_choiceRows != null && _content.Children.Count > 0 && ReferenceEquals((_content.Children[^1] as Border)?.Child, _choiceRows))
        {
            _choiceRows.Children.Add(Divider());
            _choiceRows.Children.Add(row);
            return;
        }
        _choiceRows = new StackPanel { Children = { row } };
        _content.Children.Add(CardOf(_choiceRows));
    }

    FrameworkElement Segmented((string Key, string Name)[] options, string now, Action<string> pick)
    {
        var strip = new StackPanel { Orientation = Orientation.Horizontal };
        var host = new Border
        {
            Background = P.FieldB, CornerRadius = new CornerRadius(9), Padding = new Thickness(2), HorizontalAlignment = HorizontalAlignment.Right, Child = strip,
        };
        var segs = new List<(Button B, TextBlock T, string Key)>();
        void Paint(string picked)
        {
            foreach (var (b, t, k) in segs)
            {
                bool on = k == picked;
                b.Background = on ? P.RaisedOnB : Brushes.Transparent;
                t.Foreground = on ? Text : Dim;
                t.FontWeight = on ? FontWeights.SemiBold : FontWeights.Normal;
            }
        }
        foreach (var (key, name) in options)
        {
            var t = new TextBlock { Text = name, FontSize = 12 };
            var b = new Button { Content = t, Style = _ghost, Height = 26, Padding = new Thickness(11, 0, 11, 0), FocusVisualStyle = Ring(7), BorderThickness = new Thickness(0) };
            b.Template = SegTemplate();
            string k = key;
            b.Click += (_, _) => { Paint(k); pick(k); };
            segs.Add((b, t, k));
            strip.Children.Add(b);
        }
        Paint(now);
        return host;
    }

    static ControlTemplate? _segTemplate;
    static ControlTemplate SegTemplate()
    {
        if (_segTemplate != null) return _segTemplate;
        var t = new ControlTemplate(typeof(Button));
        var bd = new FrameworkElementFactory(typeof(Border), "Bd");
        bd.SetValue(Border.CornerRadiusProperty, new CornerRadius(7));
        bd.SetValue(Border.BackgroundProperty, new TemplateBindingExtension(BackgroundProperty));
        bd.SetValue(Border.PaddingProperty, new TemplateBindingExtension(PaddingProperty));
        bd.SetValue(SnapsToDevicePixelsProperty, true);
        var cp = new FrameworkElementFactory(typeof(ContentPresenter));
        cp.SetValue(VerticalAlignmentProperty, VerticalAlignment.Center);
        cp.SetValue(HorizontalAlignmentProperty, HorizontalAlignment.Center);
        bd.AppendChild(cp);
        t.VisualTree = bd;
        var hover = new Trigger { Property = IsMouseOverProperty, Value = true };
        hover.Setters.Add(new Setter(OpacityProperty, 0.85, "Bd"));
        t.Triggers.Add(hover);
        t.Seal();
        return _segTemplate = t;
    }

    FrameworkElement RadioList((string Key, string Name)[] options, string now, Action<string> pick)
    {
        var stack = new StackPanel();
        var marks = new List<(Ellipse Ring, Ellipse Dot, TextBlock T, string Key)>();
        void Paint(string picked)
        {
            foreach (var (ring, dot, t, k) in marks)
            {
                bool on = k == picked;
                ring.Stroke = on ? Frozen(P.On) : Muted;
                dot.Opacity = on ? 1 : 0;
                t.Foreground = on ? Text : Dim;
            }
        }
        for (int i = 0; i < options.Length; i++)
        {
            var (key, name) = options[i];
            if (i > 0) stack.Children.Add(Divider());
            var g = new Grid { MinHeight = 42 };
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(44) });
            g.ColumnDefinitions.Add(new ColumnDefinition());
            var ring = new Ellipse { Width = 16, Height = 16, StrokeThickness = 1.5 };
            var dot = new Ellipse { Width = 8, Height = 8, Fill = Frozen(P.On) };
            var mark = new Grid { HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, Children = { ring, dot } };
            g.Children.Add(mark);
            var t = new TextBlock { Text = name, FontSize = 13, TextWrapping = TextWrapping.Wrap, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 10, 16, 10) };
            Grid.SetColumn(t, 1);
            g.Children.Add(t);
            var b = new Button { Content = g, Style = _ghost, HorizontalContentAlignment = HorizontalAlignment.Stretch, FocusVisualStyle = Ring(8) };
            AutomationName(b, name);
            string k = key;
            b.Click += (_, _) => { Paint(k); pick(k); };
            marks.Add((ring, dot, t, k));
            stack.Children.Add(b);
        }
        Paint(now);
        return CardOf(stack);
    }

    FrameworkElement Dropdown((string Key, string Name)[] options, string now, Action<string> pick)
    {
        string NameOf(string k) => options.FirstOrDefault(o => o.Key == k).Name ?? "";
        var shown = new TextBlock { Text = NameOf(now), FontSize = 12.5, TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center };
        var face = new Grid();
        face.ColumnDefinitions.Add(new ColumnDefinition());
        face.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        face.Children.Add(shown);
        var chevron = Glyph("", 9, Dim);
        chevron.Margin = new Thickness(10, 1, 0, 0);
        Grid.SetColumn(chevron, 1);
        face.Children.Add(chevron);
        var button = new Button { Content = face, Style = _btn, MinWidth = 150, MaxWidth = 300, HorizontalAlignment = HorizontalAlignment.Right, HorizontalContentAlignment = HorizontalAlignment.Stretch, FocusVisualStyle = Ring(15), FontWeight = FontWeights.Normal };
        AutomationName(button, NameOf(now));

        var list = new StackPanel();
        var menu = new Border
        {
            Background = P.MenuB, BorderBrush = EdgeHover, BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(10), Padding = new Thickness(4),
            Effect = new DropShadowEffect { BlurRadius = 24, ShadowDepth = 6, Direction = 270, Opacity = P.Light ? 0.16 : 0.45, Color = Colors.Black },
            Margin = new Thickness(12, 0, 12, 18), // (room for the shadow)
            Child = new ScrollViewer { MaxHeight = 320, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, Content = list },
        };
        var popup = new Popup
        {
            PlacementTarget = button, Placement = PlacementMode.Bottom, VerticalOffset = 4, HorizontalOffset = -12, StaysOpen = false, AllowsTransparency = true,
            PopupAnimation = PopupAnimation.Fade, Child = menu, FlowDirection = FlowDirection,
        };
        menu.PreviewKeyDown += (_, e) => { if (e.Key == Key.Escape) { popup.IsOpen = false; button.Focus(); e.Handled = true; } };
        void Fill()
        {
            list.Children.Clear();
            foreach (var (key, name) in options)
            {
                bool on = key == now;
                var row = new Grid();
                row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(26) });
                row.ColumnDefinitions.Add(new ColumnDefinition());
                if (on) row.Children.Add(Glyph("", 11, Text));
                var t = new TextBlock { Text = name, FontSize = 13, Foreground = on ? Text : Dim, TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center };
                Grid.SetColumn(t, 1);
                row.Children.Add(t);
                var item = new Button { Content = row, Style = _ghost, Height = 32, Padding = new Thickness(4, 0, 12, 0), HorizontalContentAlignment = HorizontalAlignment.Stretch, FocusVisualStyle = Ring(8) };
                string k = key;
                item.Click += (_, _) =>
                {
                    popup.IsOpen = false;
                    if (k == now) return;
                    now = k;
                    shown.Text = NameOf(k);
                    AutomationName(button, shown.Text);
                    pick(k);
                };
                list.Children.Add(item);
            }
        }
        button.Click += (_, _) =>
        {
            Fill();
            menu.MinWidth = Math.Max(button.ActualWidth, 200);
            popup.IsOpen = true;
            // the picked one in view, and the keyboard on it
            if (list.Children.OfType<Button>().ElementAtOrDefault(Array.FindIndex(options, o => o.Key == now)) is { } picked)
                Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.Loaded, () => { picked.BringIntoView(); picked.Focus(); });
        };
        chevron.RenderTransformOrigin = new Point(0.5, 0.5);
        chevron.RenderTransform = new RotateTransform();
        popup.Opened += (_, _) => ((RotateTransform)chevron.RenderTransform).BeginAnimation(RotateTransform.AngleProperty, new DoubleAnimation(180, TimeSpan.FromMilliseconds(160)));
        popup.Closed += (_, _) => ((RotateTransform)chevron.RenderTransform).BeginAnimation(RotateTransform.AngleProperty, new DoubleAnimation(0, TimeSpan.FromMilliseconds(160)));
        var host = new Grid { HorizontalAlignment = HorizontalAlignment.Right };
        host.Children.Add(button);
        host.Children.Add(popup);
        return host;
    }

    // ───────────── fields ─────────────

    /// <summary>A rounded field around a box (a password, a model id, your instructions): the accent edge while you type in it.</summary>
    Border FieldHost(UIElement box, Thickness margin)
    {
        var host = new Border { CornerRadius = new CornerRadius(8), Background = P.FieldB, BorderBrush = Edge, BorderThickness = new Thickness(1), Child = box, Margin = margin, SnapsToDevicePixels = true };
        host.IsKeyboardFocusWithinChanged += (_, _) => host.BorderBrush = host.IsKeyboardFocusWithin ? Accent : Edge;
        host.MouseEnter += (_, _) => { if (!host.IsKeyboardFocusWithin) host.BorderBrush = EdgeHover; };
        host.MouseLeave += (_, _) => { if (!host.IsKeyboardFocusWithin) host.BorderBrush = Edge; };
        return host;
    }

    // ───────────── "Saved" ─────────────

    Border _toast = null!;
    readonly TranslateTransform _toastShift = new();

    FrameworkElement Toast()
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal };
        row.Children.Add(Glyph("", 11, Good));
        row.Children.Add(new TextBlock { Text = Loc.T("Saved"), FontSize = 12.5, Margin = new Thickness(8, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center });
        _toast = new Border
        {
            Child = row, Background = P.MenuB, BorderBrush = EdgeHover, BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(16),
            Padding = new Thickness(14, 7, 16, 7), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(0, 0, 0, 20),
            Opacity = 0, IsHitTestVisible = false, RenderTransform = _toastShift,
            Effect = new DropShadowEffect { BlurRadius = 18, ShadowDepth = 4, Direction = 270, Opacity = P.Light ? 0.14 : 0.4, Color = Colors.Black },
        };
        return _toast;
    }

    /// <summary>"Saved" rises in at the bottom, stays a moment, and goes.</summary>
    void Saved()
    {
        if (_toast == null) return;
        var a = new DoubleAnimationUsingKeyFrames { Duration = TimeSpan.FromMilliseconds(1700) };
        a.KeyFrames.Add(new EasingDoubleKeyFrame(1, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(160))));
        a.KeyFrames.Add(new EasingDoubleKeyFrame(1, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(1250))));
        a.KeyFrames.Add(new EasingDoubleKeyFrame(0, KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(1700))));
        _toast.BeginAnimation(OpacityProperty, a);
        _toastShift.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(8, 0, TimeSpan.FromMilliseconds(220)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
    }

    static Brush Frozen(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }
}
