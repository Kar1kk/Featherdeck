namespace Wyspa.Core;

/// <summary>Drobne pomocniki kolorów wspólne dla wyspy i okna ustawień.</summary>
public static class Ui
{
    public static readonly FontFamily IconFont = new("Segoe Fluent Icons, Segoe MDL2 Assets");

    public static Color Col(string? hex, Color? fallback = null)
    {
        try
        {
            if (!string.IsNullOrWhiteSpace(hex)) return (Color)ColorConverter.ConvertFromString(hex);
        }
        catch { /* niepoprawny zapis koloru */ }
        return fallback ?? Colors.Magenta;
    }

    public static string Hex(Color c) => $"#{c.A:X2}{c.R:X2}{c.G:X2}{c.B:X2}";

    public static SolidColorBrush Brush(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }

    public static SolidColorBrush Brush(string hex) => Brush(Col(hex));

    public static Color Alpha(Color c, double factor) => Color.FromArgb((byte)Math.Clamp(c.A * factor, 0, 255), c.R, c.G, c.B);

    public static Color Mix(Color a, Color b, double t) => Color.FromArgb(
        (byte)(a.A + (b.A - a.A) * t), (byte)(a.R + (b.R - a.R) * t), (byte)(a.G + (b.G - a.G) * t), (byte)(a.B + (b.B - a.B) * t));

    /// <summary>Gradient liniowy pod zadanym kątem (0° = w prawo, 90° = w dół).</summary>
    public static LinearGradientBrush Gradient(Color c1, Color c2, double angleDeg, double opacity = 1)
    {
        double rad = angleDeg * Math.PI / 180;
        double dx = Math.Cos(rad) / 2, dy = Math.Sin(rad) / 2;
        var b = new LinearGradientBrush(c1, c2, new Point(0.5 - dx, 0.5 - dy), new Point(0.5 + dx, 0.5 + dy)) { Opacity = opacity };
        b.Freeze();
        return b;
    }

    /// <summary>
    /// Zapisuje wygląd elementu do pliku PNG, renderując go programowo. Działa także przy wygaszonym ekranie
    /// i nigdy nie obejmuje innych okien – w przeciwieństwie do zrzutu ekranu.
    /// </summary>
    public static void SaveVisual(FrameworkElement element, string path, Color background)
    {
        element.UpdateLayout();
        int w = Math.Max(1, (int)Math.Ceiling(element.ActualWidth)), h = Math.Max(1, (int)Math.Ceiling(element.ActualHeight));
        var visual = new DrawingVisual();
        using (var dc = visual.RenderOpen())
        {
            var rect = new Rect(0, 0, w, h);
            dc.DrawRectangle(Brush(background), null, rect);
            dc.DrawRectangle(new VisualBrush(element) { Stretch = Stretch.None, AlignmentX = AlignmentX.Left, AlignmentY = AlignmentY.Top }, null, rect);
        }
        var target = new System.Windows.Media.Imaging.RenderTargetBitmap(w, h, 96, 96, PixelFormats.Pbgra32);
        target.Render(visual);
        var encoder = new System.Windows.Media.Imaging.PngBitmapEncoder();
        encoder.Frames.Add(System.Windows.Media.Imaging.BitmapFrame.Create(target));
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        using var fs = File.Create(path);
        encoder.Save(fs);
    }

    /// <summary>COLORREF (0x00BBGGRR) dla interfejsów Win32.</summary>
    public static int ColorRef(Color c) => c.R | (c.G << 8) | (c.B << 16);

    public static void Hsv(Color c, out double h, out double s, out double v)
    {
        double r = c.R / 255.0, g = c.G / 255.0, b = c.B / 255.0;
        double max = Math.Max(r, Math.Max(g, b)), min = Math.Min(r, Math.Min(g, b)), d = max - min;
        h = 0;
        if (d > 0)
        {
            if (max == r) h = 60 * (((g - b) / d) % 6);
            else if (max == g) h = 60 * ((b - r) / d + 2);
            else h = 60 * ((r - g) / d + 4);
        }
        if (h < 0) h += 360;
        s = max <= 0 ? 0 : d / max;
        v = max;
    }

    public static Color FromHsv(double h, double s, double v, byte a = 255)
    {
        h = ((h % 360) + 360) % 360;
        double c = v * s, x = c * (1 - Math.Abs(h / 60 % 2 - 1)), m = v - c;
        (double r, double g, double b) = h switch
        {
            < 60 => (c, x, 0.0),
            < 120 => (x, c, 0.0),
            < 180 => (0.0, c, x),
            < 240 => (0.0, x, c),
            < 300 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        return Color.FromArgb(a, (byte)Math.Round((r + m) * 255), (byte)Math.Round((g + m) * 255), (byte)Math.Round((b + m) * 255));
    }
}
