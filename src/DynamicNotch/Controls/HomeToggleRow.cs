using System.Windows;
using System.Windows.Controls.Primitives;
using System.Windows.Media;

namespace DynamicNotch.Controls;

/// <summary>Equal hit areas, with a separate themed surface inside each Home button.</summary>
public sealed class HomeToggleRow : UniformGrid
{
    // Shared with the live microphone outline. A full capsule is 36 units high.
    internal double KeyRadius { get; private set; } = 18;

    internal void Restyle(Brush? material, Brush? label, double radius)
    {
        KeyRadius = Math.Min(18, radius);
        Resources["HomeKeyRadius"] = new CornerRadius(KeyRadius);
        Resources["HomeKeyMaterial"] = material ?? Brushes.Transparent;
        Resources["HomeKeyLabel"] = label ?? Brushes.White;
    }
}
