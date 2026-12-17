using System.Windows;
using System.Windows.Media;

namespace DynamicNotch.Controls;

/// <summary>Two pleated faces of an opal. The ridges share cubic seams, so a zoomed
/// panel and the tiny settings sample can both be drawn at native resolution.</summary>
internal static class PrismArt
{
    public static readonly Color Ice = Rgb(0x90F5FF), Rose = Rgb(0xFF83AC), Iris = Rgb(0xA89BFF);
    static readonly Color Gold = Rgb(0xFFB066), Blue = Rgb(0x375BFF), Red = Rgb(0xFF2958);
    public static Color Rgb(int hex) => Color.FromRgb((byte)(hex >> 16), (byte)(hex >> 8), (byte)hex);
    static Color With(Color c, int alpha) => Color.FromArgb((byte)alpha, c.R, c.G, c.B);

    public static LinearGradientBrush Band(double angle, params (Color Color, double Offset)[] stops)
    {
        var b = new LinearGradientBrush { StartPoint = new Point(.5 - Math.Cos(angle) / 2, .5 - Math.Sin(angle) / 2),
            EndPoint = new Point(.5 + Math.Cos(angle) / 2, .5 + Math.Sin(angle) / 2) };
        foreach (var (c, t) in stops) b.GradientStops.Add(new GradientStop(c, t));
        b.Freeze();
        return b;
    }

    public static readonly Brush Edge = Band(.18, (Gold,0), (Rose,.16), (With(Iris,144),.35),
        (With(Ice,72),.48), (With(Iris,148),.63), (Ice,.85), (Iris,1));
    public static readonly LinearGradientBrush Spectrum = Band(0, (Gold,0), (Rose,.24), (Iris,.57), (Rgb(0x6FB6FF),.78), (Ice,1));
    // Used by the bar and dot sliders many times per draw. Stops are already
    // ordered, so avoid sorting or allocating a temporary list for every bar.
    public static Color SpectrumAt(double t)
    {
        var stops = Spectrum.GradientStops;
        for (int i = 1; i < stops.Count; ++i)
            if (t <= stops[i].Offset)
                return PillSlider.Mix(stops[i-1].Color, stops[i].Color,
                    (Math.Max(0,t) - stops[i-1].Offset) / (stops[i].Offset - stops[i-1].Offset));
        return stops[^1].Color;
    }

    public static readonly Brush Connected = Band(.74, (Rgb(0x8356E7),0), (Rgb(0x4451B8),.5), (Rgb(0x1A96C3),1));
    public static readonly Brush Standby = Band(.84, (Rgb(0x4B437E),0), (Rgb(0x2C365B),.8), (Rgb(0x32607A),1));
    public static readonly Brush Pearl = Band(.9, (Rgb(0xFFE2A9),0), (Rgb(0xFFBEDB),.28),
        (Rgb(0xE0DDFF),.52), (Ice,1));
    public static readonly Brush Tile = Band(1.43, (With(Rgb(0xCBC3FF),42),0), (With(Rgb(0x353552),180),.17),
        (With(Rgb(0x1F1F37),200),.89), (With(Iris,41),1));

    static DrawingBrush Paint(double height, Action<DrawingContext> draw)
    {
        var image = new DrawingGroup();
        using (var dc = image.Open()) draw(dc);
        var brush = new DrawingBrush(image) { ViewboxUnits = BrushMappingMode.Absolute,
            Viewbox = new Rect(0,0,440,height), Stretch = Stretch.Fill };
        brush.Freeze();
        return brush;
    }

    static void Glow(DrawingContext dc, double x, double y, double rx, double ry, Color hue, int strength)
    {
        var color = new RadialGradientBrush();
        color.GradientStops.Add(new(With(hue,strength),0));
        color.GradientStops.Add(new(With(hue,strength / 3),.52));
        color.GradientStops.Add(new(With(hue,0),1));
        dc.DrawEllipse(color, null, new Point(x,y), rx,ry);
    }

    // Each pair of curves specifies the two edges of a folded ribbon. A narrow
    // highlight, a black reflection and a wider diffuse band repeat on every rib.
    static void Fold(DrawingContext dc, Point[] inner, Point[] outer, Brush light, int count, double intensity)
    {
        StreamGeometry Path(double a, double b)
        {
            Point At(int i, double t) => inner[i] + (outer[i] - inner[i]) * t;
            var path = new StreamGeometry();
            using var g = path.Open();
            g.BeginFigure(At(0,a), true, true);
            for (int i = 1; i < inner.Length; i += 3)
                g.BezierTo(At(i,a), At(i+1,a), At(i+2,a), true, true);
            g.LineTo(At(inner.Length - 1,b), true, false);
            for (int i = inner.Length - 2; i > 0; i -= 3)
                g.BezierTo(At(i,b), At(i-1,b), At(i-2,b), true, true);
            return path;
        }
        void Stripe(double from, double to, Brush ink, double opacity)
        {
            dc.PushOpacity(Math.Clamp(opacity,0,1));
            dc.DrawGeometry(ink,null,Path(from,to));
            dc.Pop();
        }
        Stripe(0,1,light,.12*intensity);
        for (int i=0; i<count; i++)
        {
            double t = (double)i/count, w = 1d/count;
            double shine = intensity * (.14 + .62 * Math.Pow(Math.Sin((t+.14)*Math.PI), 4) + .24 * Math.Pow(Math.Cos(t*7), 6));
            Stripe(t,t+.12*w,light,shine);
            Stripe(t+.12*w,t+.47*w,light,shine*.44);
            Stripe(t+.47*w,t+.74*w,light,shine*.21);
            Stripe(t+.74*w,t+w,Brushes.Black,.18);
        }
        Stripe(0,.009,light,intensity*.88);
    }

    // Construct the relatively detailed drawings only on first use.
    public static Brush Warm => Layers.Warm;
    public static Brush Cool => Layers.Cool;
    public static Brush Small => Layers.Small;
    public static Brush Sample => Layers.Sample;

    static class Layers
    {
        internal static readonly Brush Warm = Paint(272, dc =>
        {
            Glow(dc, 6,24,112,98,Rgb(0x6D36EA),95);
            Fold(dc, [new(-37,-49),new(166,104),new(-33,41),new(-24,144)],
                [new(12,-58),new(202,107),new(-46,56),new(-18,165)],
                Band(1.8,(With(Iris,0),0),(With(Iris,112),.34),(With(Rose,75),.52),(With(Rose,0),.87)),8,.69);
            Glow(dc, 4,166,151,140,Red,128);
            Glow(dc, 126,263,202,83,Rgb(0xAA2FFF),116);
            Glow(dc, 17,200,68,102,Gold,114);
            Fold(dc,
                [new(-68,-14), new(102,104), new(-37,137), new(80,208), new(149,247), new(247,225), new(310,318)],
                [new(-139,64), new(-23,118), new(-39,233), new(82,245), new(161,253), new(248,181), new(378,297)],
                Band(.96, (With(Rose,0),0), (Red,.29), (Gold,.46), (Rose,.57), (Rgb(0xA331FF),.8), (With(Blue,0),1)), 13, 1.18);
            Fold(dc,
                [new(-32,76),new(63,129),new(-21,199),new(68,228),new(124,246),new(137,269),new(142,306)],
                [new(-76,60),new(12,98),new(-34,187),new(52,232),new(124,270),new(145,250),new(213,321)],
                Band(1.4,(With(Red,0),0),(Rose,.29),(Rgb(0xFFDC9C),.51),(Red,.78),(With(Rose,0),1)),6,.94);
        });

        internal static readonly Brush Cool = Paint(272, dc =>
        {
            Glow(dc,403,73,171,147,Blue,171);
            Glow(dc,438,120,89,124,Rgb(0x00E0FF),145);
            Glow(dc,286,-7,178,92,Rgb(0x9E4EFF),131);
            Fold(dc,
                [new(158,-42),new(282,35),new(324,-7),new(390,72),new(432,131),new(376,194),new(514,260)],
                [new(219,-55),new(314,94),new(414,-10),new(428,93),new(437,160),new(380,176),new(515,228)],
                Band(.79,(With(Rose,0),0),(Rgb(0xB156FF),.25),(Iris,.4),(Ice,.59),(Rgb(0x2D72FF),.8),(With(Blue,0),1)),14,1.17);
            Fold(dc,
                [new(532,5),new(356,120),new(465,199),new(305,302)],
                [new(473,-30),new(379,105),new(469,207),new(252,290)],
                Band(1.86,(With(Blue,0),0),(Blue,.25),(Ice,.48),(Rgb(0x7240FF),.78),(With(Iris,0),1)),8,.88);
        });

        internal static readonly Brush Small = Paint(60, dc =>
        {
            Glow(dc,20,47,116,68,Red,130);
            Glow(dc,408,6,128,82,Blue,174);
            Glow(dc,257,71,183,38,Iris,88);
            Fold(dc,[new(-30,4),new(42,13),new(41,53),new(183,66)],
                [new(-30,24),new(38,19),new(24,60),new(115,71)],
                Band(.4,(Gold,0),(Rose,.43),(With(Iris,0),1)),7,.96);
            Fold(dc,[new(271,-11),new(400,12),new(361,38),new(471,50)],
                [new(323,-12),new(417,6),new(379,34),new(462,32)],
                Band(.42,(With(Iris,0),0),(Iris,.28),(Ice,.7),(Blue,1)),8,1);
        });

        internal static readonly Brush Sample = Paint(272,dc =>
        {
            dc.DrawRectangle(new SolidColorBrush(Rgb(0x0D0C1D)),null,new Rect(0,0,440,272));
            dc.DrawRectangle(Warm,null,new Rect(0,0,440,272));
            dc.DrawRectangle(Cool,null,new Rect(0,0,440,272));
            dc.DrawRectangle(new SolidColorBrush(With(Rgb(0x090914),62)),null,new Rect(0,0,440,272));
        });
    }
}
