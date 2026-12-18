using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Animation;

namespace DynamicNotch.Controls;

/// <summary>Button shared by Home switches and Tools actions. Templates live in App.xaml.</summary>
public sealed class QuickToggle : Button
{
    public static readonly DependencyProperty GlyphProperty =
        DependencyProperty.Register(nameof(Glyph), typeof(string), typeof(QuickToggle), new PropertyMetadata(""));

    public static readonly DependencyProperty LabelProperty =
        DependencyProperty.Register(nameof(Label), typeof(string), typeof(QuickToggle), new PropertyMetadata(""));

    public static readonly DependencyProperty IsOnProperty =
        DependencyProperty.Register(nameof(IsOn), typeof(bool), typeof(QuickToggle), new PropertyMetadata(false,
            (d, e) => ((QuickToggle)d).FadeState((bool)e.NewValue)));

    // Animate the tint only. Feedback from the icon and the label is immediate.
    void FadeState(bool on)
    {
        if (!IsVisible || Parent is not HomeToggleRow || Window.GetWindow(this) is not NotchWindow { ReduceMotion: false } ||
            GetTemplateChild("State") is not Grid fill) return;
        fill.BeginAnimation(OpacityProperty, new DoubleAnimation(on ? 0 : 1, on ? 1 : 0, TimeSpan.FromMilliseconds(135))
        {
            EasingFunction = new QuadraticEase { EasingMode = EasingMode.EaseOut },
            FillBehavior = FillBehavior.Stop
        });
    }

    protected override void OnIsPressedChanged(DependencyPropertyChangedEventArgs e)
    {
        base.OnIsPressedChanged(e);
        // Animate only the visible surface. The caption and hit target stay still.
        if (Parent is not HomeToggleRow || GetTemplateChild("State") is not Grid ||
            GetTemplateChild("Disc") is not Grid disc) return;
        // Templates can share frozen transforms. Never animate a template resource.
        var scale = disc.RenderTransform as ScaleTransform;
        if (!IsVisible || Window.GetWindow(this) is not NotchWindow { ReduceMotion: false })
        {
            if (scale is { IsFrozen: false, HasAnimatedProperties: true })
            {
                scale.BeginAnimation(ScaleTransform.ScaleXProperty, null);
                scale.BeginAnimation(ScaleTransform.ScaleYProperty, null);
            }
            return;
        }
        if (scale == null || scale.IsFrozen) disc.RenderTransform = scale = new ScaleTransform();
        var motion = new DoubleAnimation(IsPressed ? .93 : 1, TimeSpan.FromMilliseconds(IsPressed ? 65 : 155))
        {
            EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut },
            FillBehavior = IsPressed ? FillBehavior.HoldEnd : FillBehavior.Stop
        };
        scale.BeginAnimation(ScaleTransform.ScaleXProperty, motion);
        scale.BeginAnimation(ScaleTransform.ScaleYProperty, motion);
    }

    public static readonly DependencyProperty OnBrushProperty =
        DependencyProperty.Register(nameof(OnBrush), typeof(Brush), typeof(QuickToggle),
            new PropertyMetadata(new SolidColorBrush(Color.FromRgb(0x0A, 0x84, 0xFF))));

    /// <summary>Action tiles: the tool's own colour (icon + a soft tint behind it).</summary>
    public static readonly DependencyProperty TintBrushProperty =
        DependencyProperty.Register(nameof(TintBrush), typeof(Brush), typeof(QuickToggle), new PropertyMetadata(Brushes.White));

    public Brush TintBrush { get => (Brush)GetValue(TintBrushProperty); set => SetValue(TintBrushProperty, value); }

    /// <summary>Action tiles: the tool's keyboard shortcut ("Win+V"), shown in place of the label under the pointer.</summary>
    public static readonly DependencyProperty KeysProperty =
        DependencyProperty.Register(nameof(Keys), typeof(string), typeof(QuickToggle),
            new PropertyMetadata("", (d, e) => d.SetValue(HasKeysKey, !string.IsNullOrEmpty(e.NewValue as string))));

    static readonly DependencyPropertyKey HasKeysKey =
        DependencyProperty.RegisterReadOnly(nameof(HasKeys), typeof(bool), typeof(QuickToggle), new PropertyMetadata(false));
    public static readonly DependencyProperty HasKeysProperty = HasKeysKey.DependencyProperty;

    public string Keys { get => (string)GetValue(KeysProperty); set => SetValue(KeysProperty, value); }
    public bool HasKeys => (bool)GetValue(HasKeysProperty);

    public string Glyph { get => (string)GetValue(GlyphProperty); set => SetValue(GlyphProperty, value); }
    public string Label { get => (string)GetValue(LabelProperty); set => SetValue(LabelProperty, value); }
    public bool IsOn { get => (bool)GetValue(IsOnProperty); set => SetValue(IsOnProperty, value); }
    public Brush OnBrush { get => (Brush)GetValue(OnBrushProperty); set => SetValue(OnBrushProperty, value); }
}
