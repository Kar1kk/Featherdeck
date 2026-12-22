using System.Windows.Media.Animation;

namespace Wyspa.SettingsUi;

/// <summary>Ruch w oknie ustawień: te same ustawienia i sprężyny co na wyspie (featherdeck-rs/src/motion.rs), a wyłączone animacje Windows
/// zostawiają samo przenikanie.</summary>
internal static class Motion
{
    public static AppSettings S = new();
    public static bool Full => S.Animations == "full" && SystemParameters.ClientAreaAnimation;

    // Sztywność sprężyn i style jak w motion.rs; zgodności pilnuje test `podglad_ma_te_same_sprezyny`.
    public const double Fast = 1400, Default = 700, Slow = 300, Fx = 1600;

    /// <summary>Tłumienie, mnożnik sztywności ruchu i mnożnik sztywności przenikania.</summary>
    static (double Z, double Space, double Fx) Feel(string style) => style switch
    {
        "snappy" => (1, 4, 3),
        "bouncy" => (0.5, 1, 1),
        "calm" => (1, 0.45, 0.45),
        "standard" => (0.9, 1, 1),
        _ => Feel("standard"),
    };

    static double Speed => S.AnimationSpeed switch { "slow" => 0.5, "fast" => 2, _ => 1 };

    /// <summary>Sprężyna w obecnym albo podanym stylu. `way` to droga w pikselach: długa jest w stylu z odbiciem tłumiona mocniej, jak na wyspie.</summary>
    public static SpringEase Spring(double k, double way, string? style = null, bool size = false, double room = 6)
    {
        var (z, space, _) = Feel(style ?? S.AnimationStyle);
        if (z < 0.9)
        {
            double part = -Math.Log(Math.Clamp(room / Math.Max(Math.Abs(way), 1), 1e-3, 1));
            z = Math.Clamp(part / Math.Sqrt(part * part + Math.PI * Math.PI), z, 0.9);
        }
        return new SpringEase(z, k * space * Speed, size);
    }

    /// <summary>Przenikanie, które nigdy nie przestrzeliwuje.</summary>
    public static SpringEase Fade(double k, string? style = null) => new(1, k * Feel(style ?? S.AnimationStyle).Fx * Speed, false);

    /// <summary>Nowa strona pojawia się, a przy pełnych animacjach także lekko dosuwa od dołu. Klikać można od razu.</summary>
    public static void Enter(FrameworkElement page)
    {
        if (S.Animations == "off") return;
        if (!Full)
        {
            page.BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(150)) { EasingFunction = new CubicEase() });
            return;
        }
        page.BeginAnimation(UIElement.OpacityProperty, Fade(800).Go(0, 1));
        var move = new TranslateTransform();
        page.RenderTransform = move;
        move.BeginAnimation(TranslateTransform.YProperty, Spring(Default, 12).Go(12, 0));
    }

    /// <summary>Pokazuje element na niecałe dwie sekundy; bez animacji pojawia się i znika od razu.</summary>
    public static void Flash(UIElement el, Action done)
    {
        double fade = S.Animations == "off" ? 0 : 1;
        KeyTime At(double ms) => KeyTime.FromTimeSpan(TimeSpan.FromMilliseconds(ms));
        var frames = new DoubleAnimationUsingKeyFrames { Duration = TimeSpan.FromMilliseconds(1900) };
        frames.KeyFrames.Add(new LinearDoubleKeyFrame(1 - fade, At(0)));
        frames.KeyFrames.Add(new LinearDoubleKeyFrame(1, At(180 * fade)));
        frames.KeyFrames.Add(new LinearDoubleKeyFrame(1, At(1900 - 500 * fade)));
        frames.KeyFrames.Add(new LinearDoubleKeyFrame(1 - fade, At(1900)));
        frames.Completed += (_, _) => done();
        el.BeginAnimation(UIElement.OpacityProperty, frames);
    }
}

/// <summary>Sprężyna z wyspy jako krzywa animacji WPF: dokładny wzór, a czas trwania to chwila dojechania do celu.</summary>
internal sealed class SpringEase : EasingFunctionBase
{
    readonly double _z, _w;
    readonly bool _size;
    public TimeSpan Time { get; }

    /// <param name="size">Malejący rozmiar odbija się od celu, zamiast zejść poniżej.</param>
    public SpringEase(double z, double k, bool size)
    {
        (_z, _w, _size) = (z, Math.Sqrt(k), size);
        Time = TimeSpan.FromSeconds((z < 1 ? 5.3 / z : 7.4) / _w); // do celu zostaje 0,5% drogi
        EasingMode = EasingMode.EaseIn; // krzywa bez odwracania
    }

    public DoubleAnimation Go(double from, double to) => new(from, to, Time) { EasingFunction = this };

    protected override double EaseInCore(double part)
    {
        if (part >= 1) return 1;
        double t = part * Time.TotalSeconds, a = _z * _w, left;
        if (_z < 1)
        {
            double w = _w * Math.Sqrt(1 - _z * _z);
            left = Math.Exp(-a * t) * (Math.Cos(w * t) + a / w * Math.Sin(w * t));
        }
        else left = Math.Exp(-a * t) * (1 + a * t);
        return 1 - (_size ? Math.Abs(left) : left);
    }

    protected override Freezable CreateInstanceCore() => new SpringEase(_z, _w * _w, _size);
}

/// <summary>Podgląd na kaflu wyboru, który rusza się raz po `Play`.</summary>
internal interface IPreview { void Play(); }

/// <summary>Pasek utworu na kaflu, tym samym wzorem co `Canvas::progress` w featherdeck-rs/src/ui.rs.</summary>
internal sealed class ProgressPreview : FrameworkElement, IPreview
{
    static readonly DependencyProperty TimeProperty = DependencyProperty.Register("Time", typeof(double), typeof(ProgressPreview),
        new FrameworkPropertyMetadata(0.0, FrameworkPropertyMetadataOptions.AffectsRender));

    readonly string _style;

    public ProgressPreview(string style)
    {
        _style = style;
        Height = 56;
        Margin = new Thickness(0, 0, 0, 12);
    }

    public void Play()
    {
        if (Motion.Full && _style != "line") BeginAnimation(TimeProperty, new DoubleAnimation(0, 4, TimeSpan.FromSeconds(4)));
    }

    protected override void OnRender(DrawingContext dc)
    {
        Brush Ink(string key) => (Brush)FindResource("M3." + key);
        double t = (double)GetValue(TimeProperty), x = 12, y = ActualHeight / 2, right = ActualWidth - 12, w = Math.Max(0, (right - x) * 0.68);
        dc.DrawRoundedRectangle(Ink("card"), null, new Rect(RenderSize), 12, 12);
        var c = Ink("brightCard");
        void Pill(double left, double end, double h, double a, Brush? b = null)
        {
            if (end <= left) return;
            dc.PushOpacity(a);
            dc.DrawRoundedRectangle(b ?? c, null, new Rect(left, y - h / 2, end - left, h), h / 2, h / 2);
            dc.Pop();
        }
        Pill(x + w + 6, right, 4, 0.24, Ink("onCard"));
        switch (_style)
        {
            case "bars":
                for (int i = 0; i < (int)(w / 6); i++)
                {
                    double h = 4 + 10 * Math.Abs(Math.Sin(i * 0.9 + t * 5) * Math.Cos(i * 0.37 - t * 3.1)), at = x + (i + 0.5) * 6;
                    dc.DrawRoundedRectangle(c, null, new Rect(at - 1.5, y - h / 2, 3, h), 1.5, 1.5);
                }
                break;
            case "dots":
                for (int i = 0; i < (int)(w / 9); i++)
                {
                    double r = 2.4 + 1.4 * Math.Sin(i * 0.8 - t * 4);
                    dc.DrawEllipse(c, null, new Point(x + (i + 0.5) * 9, y), r, r);
                }
                break;
            case "glow":
                Pill(x, x + w, 4, 0.45);
                // W spoczynku światło stoi w środku, żeby kafel różnił się od zwykłej linii.
                double spot = t is 0 or 4 ? x + w / 2 : x - 36 + t / 4 % 1 * (w + 72);
                for (int i = 1; i <= 6; i++) Pill(Math.Max(x, spot - 6 * i), Math.Min(x + w, spot + 6 * i), 4, 0.25);
                break;
            case "line":
                Pill(x, x + w, 4, 1);
                break;
            default:
                var wave = new StreamGeometry();
                using (var g = wave.Open())
                {
                    g.BeginFigure(new Point(x, y), false, false);
                    for (double d = 2; d <= w; d += 2)
                        g.LineTo(new Point(x + d, y + 3 * Math.Clamp(Math.Min(d, w - d) / 8, 0, 1) * Math.Sin(d / 36 * Math.Tau - t * 4)), true, true);
                }
                dc.DrawGeometry(null, new Pen(c, 4) { StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round, LineJoin = PenLineJoin.Round }, wave);
                break;
        }
    }
}

/// <summary>Mała wyspa (i prawy panel) na kaflu: po `Play` raz się otwiera i zamyka, dokładnie sprężynami z wyspy.</summary>
internal sealed class MotionPreview : Border, IPreview
{
    const double PillW = 56, PillH = 12, CardW = 118, CardH = 48, PanelW = 34;
    const double Gap = 8;
    const double Axis = 0.45; // tyle sekund ruchu pokazuje wykres
    static readonly TimeSpan Hold = TimeSpan.FromMilliseconds(500);

    readonly string? _style;
    readonly string _entrance;
    readonly Border _pill = Shape("M3.card", PillW, PillH, PillH / 2), _card = Shape("M3.card", CardW, CardH, 11), _panel = Shape("M3.brightSurface", PanelW, 80, 9);
    readonly StackPanel _lines = new() { Margin = new Thickness(12, 13, 12, 0) };
    readonly System.Windows.Shapes.Polyline _curve = Curve();
    readonly TranslateTransform _cardAt = new(), _panelAt = new();

    /// <param name="style">Styl kafla; null = wybrany w ustawieniach.</param>
    /// <param name="entrance">Wejście, które pokazać.</param>
    public MotionPreview(string? style, string entrance)
    {
        (_style, _entrance) = (style, entrance);
        bool panel = style == null;
        Height = 96;
        CornerRadius = new CornerRadius(12);
        ClipToBounds = true;
        Margin = new Thickness(0, 0, 0, 12);
        SetResourceReference(BackgroundProperty, "M3.surface");
        foreach (double w in new[] { 62.0, 40.0 })
        {
            var line = Shape("M3.onCard", w, 5, 2.5);
            line.HorizontalAlignment = HorizontalAlignment.Left;
            line.Margin = new Thickness(0, 0, 0, 7);
            _lines.Children.Add(line);
        }
        _card.Child = _lines;
        _card.ClipToBounds = true;
        _card.RenderTransform = _cardAt;
        _panel.RenderTransform = _panelAt;
        var stage = new Grid { ClipToBounds = true };
        // W spoczynku kafel też coś mówi: styl pokazuje przebieg swojego ruchu w czasie, a wejście miejsca, które zajmie wyspa i panel.
        if (panel)
        {
            stage.Children.Add(Ghost(CardW, CardH, 11, HorizontalAlignment.Center, VerticalAlignment.Top, new Thickness(0, Gap, PanelW, 0)));
            stage.Children.Add(Ghost(PanelW, 80, 9, HorizontalAlignment.Right, VerticalAlignment.Center, new Thickness(0, 0, 6, 0)));
        }
        else stage.Children.Add(_curve);
        foreach (var b in new[] { _pill, _card })
        {
            b.HorizontalAlignment = HorizontalAlignment.Center;
            b.VerticalAlignment = VerticalAlignment.Top;
            b.Margin = new Thickness(0, Gap, panel ? PanelW : 0, 0);
            stage.Children.Add(b);
        }
        if (panel)
        {
            _panel.HorizontalAlignment = HorizontalAlignment.Right;
            _panel.Margin = new Thickness(0, 0, 6, 0);
            stage.Children.Add(_panel);
        }
        Child = stage;
        Rest();
    }

    static Border Ghost(double w, double h, double radius, HorizontalAlignment across, VerticalAlignment down, Thickness margin)
    {
        var b = new Border { Width = w, Height = h, CornerRadius = new CornerRadius(radius), HorizontalAlignment = across, VerticalAlignment = down, Margin = margin, BorderThickness = new Thickness(1), Opacity = 0.35 };
        b.SetResourceReference(BorderBrushProperty, "M3.outline");
        return b;
    }

    static System.Windows.Shapes.Polyline Curve()
    {
        var line = new System.Windows.Shapes.Polyline { StrokeThickness = 2, Opacity = 0.7, StrokeLineJoin = PenLineJoin.Round, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(0, 0, 0, 14) };
        line.SetResourceReference(System.Windows.Shapes.Shape.StrokeProperty, "M3.outline");
        return line;
    }

    /// <summary>Rysuje wykres od nowa: tempo też go zmienia.</summary>
    public void Draw()
    {
        var ease = Motion.Spring(Motion.Slow, 1, _style);
        _curve.Points = new PointCollection(Enumerable.Range(0, 61).Select(i => new Point(i * 1.9, 34 - 34 * ease.Ease(Math.Min(1, i / 60.0 * Axis / ease.Time.TotalSeconds)))));
    }

    static Border Shape(string role, double w, double h, double radius)
    {
        var b = new Border { Width = w, Height = h, CornerRadius = new CornerRadius(radius), VerticalAlignment = VerticalAlignment.Center };
        b.SetResourceReference(BackgroundProperty, role);
        return b;
    }

    /// <summary>Stan spoczynku: sama pigułka.</summary>
    void Rest()
    {
        Draw();
        (_card.Opacity, _lines.Opacity) = (0, 0);
        _panelAt.X = PanelW + 8;
    }

    /// <summary>Tam, chwila przerwy i z powrotem; jeden zegar, który sam się kończy.</summary>
    static DoubleAnimationUsingKeyFrames There(double from, double to, SpringEase open, SpringEase close, TimeSpan back)
    {
        var a = new DoubleAnimationUsingKeyFrames();
        a.KeyFrames.Add(new DiscreteDoubleKeyFrame(from, TimeSpan.Zero));
        a.KeyFrames.Add(new EasingDoubleKeyFrame(to, open.Time, open));
        a.KeyFrames.Add(new DiscreteDoubleKeyFrame(to, back));
        a.KeyFrames.Add(new EasingDoubleKeyFrame(from, back + close.Time, close));
        return a;
    }

    public void Play()
    {
        if (!Motion.Full) return;
        SpringEase Slow(double way, double room = 12) => Motion.Spring(Motion.Slow, way, _style, false, room);
        SpringEase Quick(double way, bool size = false, double room = 12) => Motion.Spring(Motion.Default, way, _style, size, room);
        var (fxIn, fxOut) = (Motion.Fade(Motion.Fx / 2, _style), Motion.Fade(Motion.Fx, _style));
        var back = Slow(CardW).Time + Hold;
        bool grow = _entrance == "grow", fade = _entrance == "fade";

        _card.BeginAnimation(WidthProperty, grow ? There(PillW, CardW, Slow(CardW - PillW), Quick(CardW - PillW, true), back) : null);
        _card.BeginAnimation(HeightProperty, grow ? There(PillH, CardH, Slow(CardH - PillH), Quick(CardH - PillH, true), back) : null);
        _lines.BeginAnimation(OpacityProperty, grow ? There(0, 1, fxIn, fxOut, back) : There(1, 1, fxIn, fxOut, back));
        _card.BeginAnimation(OpacityProperty, fade ? There(0, 1, fxIn, fxOut, back) : There(1, 1, fxIn, Quick(CardH), back));
        double far = -(CardH + Gap);
        _cardAt.BeginAnimation(TranslateTransform.YProperty, _entrance == "slide" ? There(far, 0, Slow(far, room: 4), Quick(far, room: 0), back) : null);
        _panel.BeginAnimation(OpacityProperty, fade ? There(0, 1, fxOut, fxOut, back) : null);
        _panelAt.BeginAnimation(TranslateTransform.XProperty, fade ? There(0, 0, fxOut, fxOut, back) : There(PanelW + 8, 0, Quick(PanelW, room: 5), Quick(PanelW, room: 0), back));
    }
}
