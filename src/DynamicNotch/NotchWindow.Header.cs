using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Animation;

namespace DynamicNotch;

/// <summary>
/// The open notch's top line keeps its room:
///  • the quick buttons (desktop icons, theme, lock) fold into one small button on every page but Home, and fan out
///    the moment the pointer reaches them; so a page's name in the middle never runs under them;
///  • the page's name takes only the room left between the clock and the buttons, and trims itself if it must.
/// </summary>
public partial class NotchWindow
{
    StackPanel? _clusterRow;
    Controls.NotchFace? _headFace;
    readonly System.Windows.Media.TranslateTransform _headFaceAt = new();
    int _headLastPos;
    bool _clusterFolded;
    readonly Dictionary<Button, Thickness> _clusterMargins = new();
    readonly ScaleTransform _clusterPlate = new();
    readonly TranslateTransform _clusterCorner = new();

    void WireHeader()
    {
        _clusterRow = QuickCluster.Children.OfType<StackPanel>().FirstOrDefault();
        ClusterRound.RenderTransformOrigin = ClusterCut.RenderTransformOrigin = new Point(1, .5);
        ClusterRound.RenderTransform = ClusterCut.RenderTransform = _clusterPlate;
        ClusterTick.RenderTransform = _clusterCorner;
        QuickCluster.MouseEnter += (_, _) => ClusterFold(false);
        QuickCluster.MouseLeave += (_, _) => After(450, ClusterFit);
        PageTitle.TextTrimming = TextTrimming.CharacterEllipsis;
        if (PageTitle.Parent is Grid header) header.SizeChanged += (_, _) => FitTitle();
        BatteryPanel.SizeChanged += (_, _) => FitTitle();
        if (ClockText.Parent is FrameworkElement clock) clock.SizeChanged += (_, _) => FitTitle();

        // a tiny face beside the page's name: it glances the way you swipe, winks when you turn something on
        if (PageTitle.Parent is Grid head)
        {
            _headFace = new Controls.NotchFace(12) { HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center, RenderTransform = _headFaceAt, Visibility = Visibility.Collapsed };
            Grid.SetColumnSpan(_headFace, 3);
            head.Children.Add(_headFace);
            PageTitle.SizeChanged += (_, _) => HeadFaceFit();
        }
        Expanded.AddHandler(System.Windows.Controls.Primitives.ButtonBase.ClickEvent, new RoutedEventHandler((_, e) =>
        {
            if (_headFace is not { IsVisible: true } face || e.OriginalSource is not System.Windows.Controls.Primitives.ToggleButton t) return;
            FeelIt(t.IsChecked == true ? Feel.On : Feel.Off);
        }), handledEventsToo: true);
    }

    /// <summary>Folded everywhere but Home (and while the pointer isn't on them).</summary>
    void ClusterFit() => ClusterFold(_page != 0 && !QuickCluster.IsMouseOver);

    void ClusterFold(bool fold)
    {
        if (_clusterRow == null || fold == _clusterFolded) return;
        _clusterFolded = fold;
        // Keep the lock stationary. Layout changes once at the narrow end
        // of the transition, while the plate and buttons animate visually.
        double folded = LockBtn.Width + _clusterRow.Margin.Left + _clusterRow.Margin.Right;
        double full = folded;
        var buttons = _clusterRow.Children.OfType<Button>().Where(b => b != LockBtn).ToArray();
        foreach (var b in buttons)
        {
            _clusterMargins.TryAdd(b, b.Margin);
            if (b.Visibility != Visibility.Collapsed)
                full += 18 + _clusterMargins[b].Left + _clusterMargins[b].Right;
        }
        bool narrow = buttons.All(b => b.Width == 0);
        void SizeButtons(bool small)
        {
            foreach (var b in buttons)
            {
                b.Width = small ? 0 : 18;
                b.Margin = small ? new Thickness(0) : _clusterMargins[b];
            }
        }
        if (!fold) SizeButtons(false);
        foreach (var b in buttons)
        {
            b.IsHitTestVisible = !fold;
            b.BeginAnimation(OpacityProperty, new DoubleAnimation(fold ? 0 : 1, TimeSpan.FromMilliseconds(Eco ? 1 : fold ? 90 : 160)));
        }
        var span = TimeSpan.FromMilliseconds(Eco ? 1 : fold ? 170 : 210);
        var ease = new CubicEase { EasingMode = fold ? EasingMode.EaseIn : EasingMode.EaseOut };
        double delta = full - folded;
        var plate = new DoubleAnimation(narrow ? folded / full : _clusterPlate.ScaleX, fold ? folded / full : 1, span) { EasingFunction = ease };
        var tick = new DoubleAnimation(narrow ? delta : _clusterCorner.X, fold ? delta : 0, span) { EasingFunction = ease };
        plate.Completed += (_, _) =>
        {
            if (_clusterFolded != fold) return;
            if (fold) SizeButtons(true);
            _clusterPlate.BeginAnimation(ScaleTransform.ScaleXProperty, null);
            _clusterCorner.BeginAnimation(TranslateTransform.XProperty, null);
            FitTitle();
        };
        _clusterCorner.BeginAnimation(TranslateTransform.XProperty, tick);
        _clusterPlate.BeginAnimation(ScaleTransform.ScaleXProperty, plate);
    }

    /// <summary>The page's name: centred, in the room between the clock and the buttons.</summary>
    void FitTitle()
    {
        if (PageTitle.Parent is not Grid header || header.ActualWidth <= 0) return;
        double left = ClockText.Parent is FrameworkElement { IsVisible: true } l ? l.ActualWidth : 0;
        double right = BatteryPanel.IsVisible ? BatteryPanel.ActualWidth : 0;
        // Keep the title centred with the face and reserve the actual width of both sides.
        bool face = !_cyber && _headFace?.Visibility == Visibility.Visible && _page != 0;
        double extra = face ? 22 : 0;
        double room = header.ActualWidth - 2 * Math.Max(left, right) - (_cyber ? 20 : 12) - extra;
        PageTitle.Margin = new Thickness(extra, 0, 0, 0);
        PageTitle.MaxWidth = Math.Max(_cyber ? 48 : 0, room);
    }

    /// <summary>A page changed: the buttons fold or open, the name refits.</summary>
    void HeaderPage()
    {
        // Reserve the face and title together before the next measure pass.
        if (!_cyber) FitTitle();
        if (_headFace != null)
        {
            HeadFaceFit(); // in the middle on Home, beside the name elsewhere (NotchWindow.FaceFeel)
            if (_headFace.Visibility == Visibility.Visible)
            {
                _headFace.Neon = _cyber; _headFace.Accent = PalAccent(); _headFace.Eco = Eco;
                int pos = PagePos(_page), dir = Math.Sign(pos - _headLastPos);
                _headFace.LookAt(dir, 0);         // it looks the way the pages went
                _headFace.Blink();
            }
            _headLastPos = PagePos(_page);
        }
        ClusterFit();
        Dispatcher.BeginInvoke(FitTitle, System.Windows.Threading.DispatcherPriority.Loaded);
    }
}
