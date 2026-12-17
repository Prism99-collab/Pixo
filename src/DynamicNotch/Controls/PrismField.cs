using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Animation;

namespace DynamicNotch.Controls;

/// <summary>Compositor-driven optics. The artwork stays cached while it moves.
/// No frame handler or background timer, and no repeating clock on a closed pill.</summary>
internal sealed class PrismField : Grid
{
    sealed class Face : Grid
    {
        readonly TranslateTransform _tilt = new();
        readonly ScaleTransform _open = new(), _drift = new();
        readonly List<AnimationClock> _clocks = new();

        public Face(Brush art, bool right)
        {
            Children.Add(new Border { Background = art, CacheMode = new BitmapCache { RenderAtScale = 1.5 } });
            Margin = new Thickness(-11,-8,-11,-8);
            RenderTransformOrigin = right ? new Point(1,0) : new Point(0,1);
            RenderTransform = new TransformGroup { Children = { _drift, _open, _tilt } };
            void Breathe(DependencyProperty property, double amount, double seconds)
            {
                var a = new DoubleAnimation(1,1+amount,TimeSpan.FromSeconds(seconds))
                {
                    AutoReverse = true, RepeatBehavior = RepeatBehavior.Forever,
                    EasingFunction = new SineEase { EasingMode = EasingMode.EaseInOut }
                };
                Timeline.SetDesiredFrameRate(a, 30);
                var clock = a.CreateClock();
                clock.Controller!.Pause();
                _clocks.Add(clock);
                _drift.ApplyAnimationClock(property, clock);
            }
            AddReflection(right);
            Breathe(ScaleTransform.ScaleXProperty, right ? .156 : .10, right ? 4.9 : 3.8);
            Breathe(ScaleTransform.ScaleYProperty, right ? .08 : .185, right ? 3.3 : 5.3);
        }

        // Track a caustic along one of the exact curves used to draw the glass.
        // Sample once, then let WPF interpolate the small sprite on the compositor.
        void AddReflection(bool right)
        {
            var sheet = new Canvas { Width = 440, Height = 272, IsHitTestVisible = false };
            Children.Add(new Viewbox { Stretch = Stretch.Fill, Child = sheet });
            var route = PathGeometry.CreateFromGeometry(Geometry.Parse(right
                ? "M158,-42 C282,35 324,-7 390,72 C432,131 376,194 514,260"
                : "M-68,-14 C102,104 -37,137 80,208 C149,247 247,225 310,318"));
            var glint = new Grid { Width = 36, Height = 36, Opacity = 0 };
            var tint = right ? PrismArt.Ice : PrismArt.Rose;
            glint.Background = new RadialGradientBrush(new GradientStopCollection
            {
                new GradientStop(Colors.White,0), new GradientStop(Color.FromArgb(147,tint.R,tint.G,tint.B),.14),
                new GradientStop(Color.FromArgb(0,tint.R,tint.G,tint.B),1)
            });
            glint.Children.Add(new System.Windows.Shapes.Path
            {
                Fill = Brushes.White, Data = Geometry.Parse("M18,9 Q18.5,17.5 25,18 Q18.5,18.5 18,27 Q17.5,18.5 11,18 Q17.5,17.5 18,9Z")
            });
            var shift = new TranslateTransform();
            glint.RenderTransform = shift;
            sheet.Children.Add(glint);
            var x = new DoubleAnimationUsingKeyFrames();
            var y = new DoubleAnimationUsingKeyFrames();
            var fade = new DoubleAnimationUsingKeyFrames();
            double seconds = right ? 5.6 : 6.8;
            for (int i=0;i<=36;i++)
            {
                double t = i/36d;
                route.GetPointAtFractionLength(right ? t : 1-t,out var pt,out _);
                KeyTime at = KeyTime.FromTimeSpan(TimeSpan.FromSeconds(seconds*t));
                x.KeyFrames.Add(new LinearDoubleKeyFrame(pt.X-18,at));
                y.KeyFrames.Add(new LinearDoubleKeyFrame(pt.Y-18,at));
                double light = .1 + .79 * Math.Pow(Math.Sin(t*Math.PI*3),8);
                fade.KeyFrames.Add(new LinearDoubleKeyFrame(light,at));
            }
            void Loop(Animatable part, DependencyProperty property, DoubleAnimationUsingKeyFrames track)
            {
                track.RepeatBehavior = RepeatBehavior.Forever;
                Timeline.SetDesiredFrameRate(track,30);
                var clock = track.CreateClock();
                clock.Controller!.Pause();
                _clocks.Add(clock);
                part.ApplyAnimationClock(property,clock);
            }
            Loop(shift,TranslateTransform.XProperty,x);
            Loop(shift,TranslateTransform.YProperty,y);
            fade.RepeatBehavior = RepeatBehavior.Forever;
            Timeline.SetDesiredFrameRate(fade,30);
            var fadeClock = fade.CreateClock();
            fadeClock.Controller!.Pause();
            _clocks.Add(fadeClock);
            glint.ApplyAnimationClock(OpacityProperty,fadeClock);
        }

        public void Run(bool run)
        {
            foreach (var clock in _clocks)
                if (run) clock.Controller!.Resume(); else clock.Controller!.Pause();
        }

        public void Unfold(double delay)
        {
            _open.BeginAnimation(ScaleTransform.ScaleXProperty, Unfurl(.22, delay));
            _open.BeginAnimation(ScaleTransform.ScaleYProperty, Unfurl(.52, delay));
            static DoubleAnimation Unfurl(double from, double delay) =>
                new(from, 1, TimeSpan.FromMilliseconds(970 + delay))
                { FillBehavior = FillBehavior.Stop, EasingFunction = new QuarticEase { EasingMode = EasingMode.EaseOut } };
        }

        public void Tilt(double x, double y)
        {
            _tilt.BeginAnimation(TranslateTransform.XProperty, Ease(x,380));
            _tilt.BeginAnimation(TranslateTransform.YProperty, Ease(y,460));
        }

        public void Release()
        {
            foreach (var clock in _clocks) clock.Controller!.Remove();
            _clocks.Clear();
        }

        public void Rest()
        {
            Run(false);
            _tilt.BeginAnimation(TranslateTransform.XProperty,null);
            _tilt.BeginAnimation(TranslateTransform.YProperty,null);
            _open.BeginAnimation(ScaleTransform.ScaleXProperty,null);
            _open.BeginAnimation(ScaleTransform.ScaleYProperty,null);
        }
    }

    static DoubleAnimation Ease(double to, int ms) => new(to,TimeSpan.FromMilliseconds(ms))
        { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } };

    readonly Face _warm = new(PrismArt.Warm,false), _cool = new(PrismArt.Cool,true);
    readonly Border _small = new();
    readonly TranslateTransform _travel = new(), _angle = new();
    bool _approached;
    readonly Border _reflection;
    bool _expanded, _awake;
    double _x = double.NaN, _y;

    public PrismField()
    {
        IsHitTestVisible = false;
        ClipToBounds = true;
        Children.Add(_warm);
        Children.Add(_cool);
        _small.Background = PrismArt.Small;
        _small.RenderTransformOrigin = new Point(.5,.5);
        _small.RenderTransform = new TransformGroup { Children = { new ScaleTransform(1.1,1), _angle } };
        Children.Add(_small);
        var band = PrismArt.Band(.34, (Colors.Transparent,.22), (Color.FromArgb(16,255,83,87),.38),
            (Color.FromArgb(28,255,216,143),.47), (Color.FromArgb(48,255,255,255),.478),
            (Color.FromArgb(12,180,239,255),.51), (Color.FromArgb(22,77,97,251),.535), (Colors.Transparent,.68));
        var reflection = band.Clone();
        reflection.RelativeTransform = _travel;
        _reflection = new Border { Background = reflection, Opacity = 0 };
        Children.Add(_reflection);
    }

    public void State(bool expanded, bool awake, bool motion)
    {
        bool changed = expanded != _expanded;
        _expanded = expanded;
        _warm.Visibility = _cool.Visibility = expanded ? Visibility.Visible : Visibility.Collapsed;
        _small.Visibility = expanded ? Visibility.Collapsed : Visibility.Visible;
        awake &= expanded && motion;
        if (awake != _awake)
        {
            _awake = awake;
            _warm.Run(awake);
            _cool.Run(awake);
        }
        if (!motion || (changed && !expanded))
        {
            _warm.Rest(); _cool.Rest();
            _x = double.NaN;
        }
        if (!motion || changed)
        {
            _approached = false;
            _angle.BeginAnimation(TranslateTransform.XProperty,null);
        }
        if (!motion) StopFlash();
    }

    public void Pointer(double x, double y)
    {
        if (!_expanded)
        {
            // One pass when the pointer approaches the small pill. Moving elsewhere
            // on the desktop must not keep the compositor awake.
            bool near = Math.Abs(x) < 1.18 && y is > -1.6 and < 3.8;
            if (!_approached && near) Flash(reverse: x > 0);
            if (!near && !_approached) return;
            _approached = near;
            double turn = near ? Math.Clamp(x,-1,1) : 0;
            if (Math.Abs(turn-_x) < .085) return;
            _x = turn;
            _angle.BeginAnimation(TranslateTransform.XProperty, Ease(.043 * ActualWidth * turn,310));
            return;
        }
        x = Math.Clamp(x,-1,1);
        y = Math.Clamp(y,-1,1);
        if (!_awake || Math.Abs(x-_x) < .045 && Math.Abs(y-_y) < .06) return;
        _x = x; _y = y;
        _warm.Tilt(x*10,-y*7);
        _cool.Tilt(-x*8,y*6);
    }

    // A single pass of light through the folds on a page turn. Finite clocks
    // replace one another during scrubbing and return to a transparent brush.
    public void Flash(bool reverse = false, bool open = false)
    {
        if (open) { _warm.Unfold(0); _cool.Unfold(170); }
        double side = reverse ? 1 : -1;
        int ms = open ? 1060 : 680;
        var a = new DoubleAnimation(.94*side, -.94*side,TimeSpan.FromMilliseconds(ms))
        { EasingFunction = new SineEase { EasingMode = EasingMode.EaseInOut }, FillBehavior = FillBehavior.Stop };
        _travel.BeginAnimation(TranslateTransform.XProperty,a);
        _reflection.BeginAnimation(OpacityProperty,new DoubleAnimation(1,.35,TimeSpan.FromMilliseconds(ms))
            { FillBehavior = FillBehavior.Stop });
    }

    public void Release()
    {
        State(false,false,false);
        _warm.Release();
        _cool.Release();
    }

    void StopFlash()
    {
        _reflection.BeginAnimation(OpacityProperty,null);
        _travel.BeginAnimation(TranslateTransform.XProperty,null);
    }
}
