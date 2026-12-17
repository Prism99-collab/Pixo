using System.Windows;
using System.Windows.Controls.Primitives;
using System.Windows.Media;

namespace DynamicNotch.Controls;

/// <summary>One surface behind the Home buttons. Keep the whole cell clickable,
/// including the label and the space between adjacent controls.</summary>
public sealed class HomeToggleRow : UniformGrid
{
    static readonly Brush Base = new SolidColorBrush(Color.FromArgb(214, 17, 18, 21));
    static readonly Pen Divider = new(new SolidColorBrush(Color.FromArgb(29, 255, 255, 255)), 1);
    static readonly Brush Highlight = new LinearGradientBrush(
        Color.FromArgb(16, 255, 255, 255), Colors.Transparent, 90);
    double _radius = 15;
    Brush? _material;
    bool _neon;
    int _visible;

    internal double KeyRadius => Math.Max(4, _radius - 3);

    internal void Restyle(bool neon, Brush? material, Brush? label, double radius)
    {
        _neon = neon;
        _material = material;
        _radius = radius;
        Resources["HomeKeyRadius"] = new CornerRadius(KeyRadius);
        Resources["HomeKeyLabel"] = label ?? Brushes.White;
        InvalidateVisual();
    }

    protected override Size ArrangeOverride(Size size)
    {
        var result = base.ArrangeOverride(size);
        // A missing radio or microphone changes the number of columns, even
        // when the strip itself keeps exactly the same size.
        int count = 0;
        foreach (UIElement child in InternalChildren)
            if (child.Visibility != Visibility.Collapsed) count++;
        if (count != _visible)
        {
            _visible = count;
            InvalidateVisual();
        }
        return result;
    }

    protected override void OnRender(DrawingContext dc)
    {
        if (_neon || ActualWidth < 2 || ActualHeight < 2) return;
        var rect = new Rect(.5, .5, ActualWidth - 1, ActualHeight - 1);
        dc.DrawRoundedRectangle(Base, null, rect, _radius, _radius);
        if (_material != null)
        {
            dc.PushOpacity(.43);
            dc.DrawRoundedRectangle(_material, null, rect, _radius, _radius);
            dc.Pop();
        }
        dc.DrawRoundedRectangle(Highlight, Divider, rect, _radius, _radius);
        for (int i = 1; i < _visible; i++)
        {
            double x = ActualWidth * i / _visible;
            dc.DrawLine(Divider, new Point(x, 16), new Point(x, ActualHeight - 16));
        }
    }
}
