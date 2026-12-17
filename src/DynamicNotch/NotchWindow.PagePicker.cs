using DynamicNotch.Services;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;

namespace DynamicNotch;

public partial class NotchWindow
{
    Border? _pagePicker, _browsePages;
    readonly HashSet<int> _barPins = new();

    string PageLabel(int i) => Loc.T(i == 0 ? "Home" : PageNames[i]);

    void LayoutPageBar()
    {
        if (_pageHits.Length == 0) return;
        _barPins.Clear();
        // Mirror the visible selection when editing the full bar. Keep the saved
        // subset intact until the user actually changes an icon.
        IEnumerable<int> pins = _settings.ShowAllPageIcons || _settings.PinnedPages == null
            ? PageOrder : _settings.PinnedPages;
        foreach (var i in pins)
            if (i > 0 && i < PageNames.Length) _barPins.Add(i);

        int count = 0;
        foreach (int page in PageOrder)
        {
            bool visible = !PageHidden(page) && (_cyber || page == 0 || _barPins.Contains(page));
            _pageHits[page].Visibility = visible ? Visibility.Visible : Visibility.Collapsed;
            if (visible) count++;
        }
        _dotW = Math.Clamp(Math.Floor(376.0 / Math.Max(1, count + (_cyber ? 0 : 1))), 20, _cyber ? 28 : 42);
        if (_cyber)
        {
            if (_browsePages != null) Dots.Children.Remove(_browsePages);
            ClosePagePicker();
            return;
        }
        if (_browsePages == null)
        {
            var more = Glyph("\uE712", 14, Brushes.White);
            more.VerticalAlignment = VerticalAlignment.Center;
            _browsePages = new Border { Background = Brushes.Transparent, Height = 21, Child = more,
                Cursor = Cursors.Hand };
            _browsePages.MouseLeftButtonUp += (_, e) =>
            {
                e.Handled = true;
                if (_pagePicker == null) ShowPagePicker(false);
                else ClosePagePicker();
            };
            _browsePages.MouseRightButtonUp += (_, e) => { e.Handled = true; ShowPagePicker(true); };
            _browsePages.MouseEnter += (_, _) => _browsePages.Opacity = 1;
            _browsePages.MouseLeave += (_, _) => _browsePages.Opacity = _pageHits[_page].IsVisible ? .76 : 1;
        }
        if (!Dots.Children.Contains(_browsePages)) Dots.Children.Add(_browsePages);
        _browsePages.ToolTip = Loc.T("All pages") + " · " + Loc.T("Customize bar");
        AutomationProperties.SetName(_browsePages, Loc.T("All pages"));
        _browsePages.Width = _dotW;
        _browsePages.Opacity = _pageHits[_page].Visibility == Visibility.Visible ? .76 : 1;
        if (_pagePicker != null) ClosePagePicker();
    }

    void ClosePagePicker()
    {
        if (_pagePicker == null) return;
        Expanded.Children.Remove(_pagePicker);
        _pagePicker = null;
    }

    void ChangePin(int page)
    {
        if (page == 0 || _cyber || PageHidden(page)) return;
        if (!_barPins.Remove(page)) _barPins.Add(page);
        _settings.PinnedPages = PageOrder.Where(_barPins.Contains).ToList();
        _settings.ShowAllPageIcons = false;
        _settings.Save();
        UpdateDots(animate:false);
        ShowPagePicker(true, animate:false);
    }

    void ShowPagePicker(bool edit, bool animate = true)
    {
        if (_cyber || _mode != Mode.Expanded || _launcherOpen) return;
        HideTip();
        HideLiveMenu();
        PageBarHover(-1, false);
        ClosePagePicker();
        var tint = Lighten(BarAccent(), .25);
        var body = new Grid { Margin = new Thickness(22, 4, 22, 4),
            FlowDirection = Loc.Rtl ? FlowDirection.RightToLeft : FlowDirection.LeftToRight };
        body.RowDefinitions.Add(new RowDefinition { Height = new GridLength(36) });
        body.RowDefinitions.Add(new RowDefinition());
        var header = new DockPanel();
        body.Children.Add(header);
        var actions = new StackPanel { Orientation = Orientation.Horizontal };
        DockPanel.SetDock(actions, Dock.Right);
        header.Children.Add(actions);
        var title = new TextBlock { Text = Loc.T(edit ? "Page bar" : "All pages"),
            FontFamily = ThemeText, Foreground = Brushes.White, FontSize = 14, FontWeight = FontWeights.SemiBold,
            VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis };
        header.Children.Add(title);
        Border Clickable(UIElement child, string name, Action action, bool selected = false)
        {
            var normal = Frozen(selected ? A(tint, 0x38) : A(Colors.White, 0x0C));
            var tile = new Border { Child = child, Margin = new Thickness(2), Background = normal, CornerRadius = new CornerRadius(8),
                Cursor = Cursors.Hand, BorderBrush = selected ? Frozen(A(tint,0x70)) : Brushes.Transparent, BorderThickness = new Thickness(1) };
            AutomationProperties.SetName(tile, name);
            tile.MouseEnter += (_, _) => tile.Background = Frozen(A(tint, 0x45));
            tile.MouseLeave += (_, _) => tile.Background = normal;
            tile.MouseLeftButtonUp += (_, e) => { e.Handled = true; action(); };
            return tile;
        }
        void Command(string text, Action action)
        {
            text = Loc.T(text);
            var tile = Clickable(new TextBlock { Text = text, Margin = new Thickness(6,0,6,0), VerticalAlignment = VerticalAlignment.Center,
                FontSize = 11, Foreground = Brushes.White, FontFamily = ThemeText }, text, action);
            tile.Height = 25;
            actions.Children.Add(tile);
        }
        // Switching to the full row is reversible. A page disabled in Settings
        // remains disabled in both modes.
        if (_settings.PinnedPages is { } saved && PageOrder.Any(p => p != 0 && !PageHidden(p) && !saved.Contains(p)))
            Command(_settings.ShowAllPageIcons ? "Restore custom" : "Show all icons", () =>
            {
                _settings.ShowAllPageIcons = !_settings.ShowAllPageIcons;
                _settings.Save();
                ClosePagePicker();
                UpdateDots(false);
                if (edit) ShowPagePicker(true, false);
            });
        if (!edit) Command("Customize bar", () => ShowPagePicker(true, false));
        Command(edit ? "Done" : "Close", ClosePagePicker);
        var grid = new UniformGrid { Rows = 6, Columns = 3 };
        Grid.SetRow(grid,1);
        body.Children.Add(grid);
        foreach (int p in PageOrder.Where(i => !PageHidden(i)))
        {
            bool pinned = p == 0 || _barPins.Contains(p);
            bool active = edit ? pinned : p == _page;
            var label = PageLabel(p);
            var shortLabel = Loc.T("Picker." + PageNames[p], label);
            var line = new DockPanel { Margin = new Thickness(7,0,6,0), VerticalAlignment = VerticalAlignment.Center };
            var icon = Glyph(PageGlyphs[p], 12, active ? Frozen(tint) : Brushes.White);
            icon.Width = 15;
            line.Children.Add(icon);
            if (edit)
            {
                var pin = Glyph(p == 0 ? "\uE72E" : pinned ? "\uE73E" : "\uE710", 10, pinned ? Frozen(tint) : DimBrush);
                DockPanel.SetDock(pin, Dock.Right);
                line.Children.Add(pin);
            }
            line.Children.Add(new Viewbox { StretchDirection = StretchDirection.DownOnly, HorizontalAlignment = HorizontalAlignment.Left,
                Margin = new Thickness(5,0,2,0), Child = new TextBlock { Text = shortLabel, FontSize = 11.5,
                    FontFamily = ThemeText, Foreground = Brushes.White } });
            var item = Clickable(line, label, () =>
            {
                if (edit) ChangePin(p);
                else { ClosePagePicker(); GoToPage(p); }
            }, active);
            item.ToolTip = label;
            if (edit && p == 0) { item.IsHitTestVisible = false; item.Opacity = .70; }
            grid.Children.Add(item);
        }
        _pagePicker = new Border { Child = body, Background = _opal != null ? Controls.PrismArt.Sample : Frozen(Color.FromRgb(15,16,19)), RenderTransform = new TranslateTransform() };
        Grid.SetRowSpan(_pagePicker, 2);
        Panel.SetZIndex(_pagePicker, 120);
        Expanded.Children.Add(_pagePicker);
        if (animate && !ReduceMotion)
            _pagePicker.RenderTransform.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(7,0,TimeSpan.FromMilliseconds(170))
                { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
    }
}
