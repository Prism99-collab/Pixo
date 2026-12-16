namespace DynamicNotch.Services;

public static class DisplayPlacement
{
    public const string Follow = "active";

    // Keep the saved choice intact when its display is disconnected.
    public static string Resolve(string choice, IEnumerable<string> connected, string primary, string? active)
    {
        string? desired = choice == Follow ? active : choice;
        return connected.FirstOrDefault(name => name == desired) ?? primary;
    }

    public static int Left(int origin, int width, int window, double position)
    {
        double fraction = double.IsFinite(position) ? Math.Clamp(position, -1, 1) : 0;
        return origin + (int)Math.Round((width - window) * (width < window ? 0.5 : (1 + fraction) / 2));
    }

    public static (int Left, int Top, int Width, int Height, double Scale) Frame(
        int left, int top, int width, double windowWidth, double windowHeight, double position, uint dpi)
    {
        double scale = dpi >= 96 ? dpi / 96d : 1;
        int w = Math.Max(1,(int)Math.Round(windowWidth * scale));
        int h = Math.Max(1,(int)Math.Round(windowHeight * scale));
        return (Left(left,width,w,position),top,w,h,scale);
    }

    public static bool Contains(int x, int y, int left, int top, int right, int bottom) =>
        x >= left && x < right && y >= top && y < bottom;
}
