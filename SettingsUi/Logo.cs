using System.Text.RegularExpressions;
using System.Windows.Media.Imaging;

namespace Wyspa.SettingsUi;

/// <summary>Logo Featherdeck w dwóch kolorach palety. Kształt pochodzi z Assets\logo*.svg, tych samych, z których rysuje wyspa (logo.rs).</summary>
internal sealed class Logo : FrameworkElement
{
    static readonly Geometry[] Large = Load("logo.svg"), Small = Load("logo-small.svg");

    static readonly DependencyProperty BackProperty = Register("Back"), CardProperty = Register("Card");
    static DependencyProperty Register(string name) => DependencyProperty.Register(name, typeof(SolidColorBrush), typeof(Logo),
        new FrameworkPropertyMetadata(Brushes.Black, FrameworkPropertyMetadataOptions.AffectsRender));

    public Logo(double size)
    {
        Width = Height = size;
        VerticalAlignment = VerticalAlignment.Center;
        UseLayoutRounding = true;
        SetResourceReference(BackProperty, "M3.logoBackground");
        SetResourceReference(CardProperty, "M3.logoCard");
    }

    public static (Color Back, Color Card) Theme => (M3.Role("logoBackground"), M3.Role("logoCard"));

    static Geometry[] Load(string name)
    {
        using var reader = new StreamReader(typeof(Logo).Assembly.GetManifestResourceStream(name)!);
        return Regex.Matches(reader.ReadToEnd(), " d=\"([^\"]+)\"").Select(m => { var g = Geometry.Parse(m.Groups[1].Value); g.Freeze(); return g; }).ToArray();
    }

    protected override void OnRender(DrawingContext dc)
        => Draw(dc, ActualWidth, ActualWidth * VisualTreeHelper.GetDpi(this).DpiScaleX, ((SolidColorBrush)GetValue(BackProperty)).Color, ((SolidColorBrush)GetValue(CardProperty)).Color);

    /// <summary>Od skali ekranu zależy, który kształt obowiązuje, a WPF sam nie rysuje wtedy od nowa.</summary>
    protected override void OnDpiChanged(DpiScale oldDpi, DpiScale newDpi) => InvalidateVisual();

    /// <param name="pixels">Prawdziwy bok w pikselach ekranu: do 24 obowiązuje uproszczony kształt.</param>
    static void Draw(DrawingContext dc, double size, double pixels, Color back, Color card)
    {
        var (shape, gap) = pixels < 24.5 ? (Small, 26) : (Large, 16);
        var bg = Ui.Brush(back);
        dc.PushTransform(new ScaleTransform(size / 512, size / 512));
        dc.DrawRoundedRectangle(bg, null, new Rect(0, 0, 512, 512), 124, 124);
        dc.DrawGeometry(Ui.Brush(Ui.Mix(card, back, 0.42)), null, shape[0]);
        dc.DrawGeometry(Ui.Brush(card), null, shape[1]);
        dc.DrawGeometry(null, new Pen(bg, gap), shape[1]);
        dc.DrawGeometry(bg, null, shape[2]);
        dc.DrawGeometry(Ui.Brush(Ui.Mix(back, card, 0.3)), null, shape[3]);
        dc.Pop();
    }

    /// <summary>Ikona okna. WPF wybiera z klatek najbliższą potrzebnej (pasek tytułu, pasek zadań), stąd TIFF: format z wieloma klatkami.</summary>
    public static ImageSource Icon((Color Back, Color Card) theme)
    {
        var frames = new TiffBitmapEncoder();
        foreach (int size in new[] { 16, 20, 24, 32, 40, 48, 64 })
        {
            var visual = new DrawingVisual();
            using (var dc = visual.RenderOpen()) Draw(dc, size, size, theme.Back, theme.Card);
            var bitmap = new RenderTargetBitmap(size, size, 96, 96, PixelFormats.Pbgra32);
            bitmap.Render(visual);
            frames.Frames.Add(BitmapFrame.Create(bitmap));
        }
        var file = new MemoryStream();
        frames.Save(file);
        return BitmapDecoder.Create(file, BitmapCreateOptions.None, BitmapCacheOption.OnLoad).Frames[0];
    }
}
