using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media.Animation;

namespace Wyspa.SettingsUi;

/// <summary>Przełącznik w stylu Windows 11 (WPF nie ma własnego).</summary>
internal sealed class ToggleSwitch : FrameworkElement
{
    public static readonly DependencyProperty ProgressProperty = DependencyProperty.Register(nameof(Progress), typeof(double), typeof(ToggleSwitch),
        new FrameworkPropertyMetadata(0.0, FrameworkPropertyMetadataOptions.AffectsRender));
    public static readonly DependencyProperty OnBrushProperty = BrushProp(nameof(OnBrush));
    public static readonly DependencyProperty OffBrushProperty = BrushProp(nameof(OffBrush));
    public static readonly DependencyProperty ThumbOnBrushProperty = BrushProp(nameof(ThumbOnBrush));
    public static readonly DependencyProperty TrackOffBrushProperty = BrushProp(nameof(TrackOffBrush));

    static DependencyProperty BrushProp(string name) => DependencyProperty.Register(name, typeof(Brush), typeof(ToggleSwitch),
        new FrameworkPropertyMetadata(null, FrameworkPropertyMetadataOptions.AffectsRender));

    public double Progress { get => (double)GetValue(ProgressProperty); set => SetValue(ProgressProperty, value); }
    public Brush? OnBrush { get => (Brush?)GetValue(OnBrushProperty); set => SetValue(OnBrushProperty, value); }
    public Brush? OffBrush { get => (Brush?)GetValue(OffBrushProperty); set => SetValue(OffBrushProperty, value); }
    public Brush? ThumbOnBrush { get => (Brush?)GetValue(ThumbOnBrushProperty); set => SetValue(ThumbOnBrushProperty, value); }
    public Brush? TrackOffBrush { get => (Brush?)GetValue(TrackOffBrushProperty); set => SetValue(TrackOffBrushProperty, value); }

    bool _on;
    public event Action<bool>? Toggled;

    public ToggleSwitch(bool on)
    {
        _on = on;
        Progress = on ? 1 : 0;
        Width = 52;
        Height = 32;
        Cursor = Cursors.Hand;
        Focusable = true;
        VerticalAlignment = VerticalAlignment.Center;
        Fl.Bind(this, OnBrushProperty, "AccentFillColorDefaultBrush", "#FF60CDFF", "#FF005FB8");
        Fl.Bind(this, OffBrushProperty, "M3.outline", "#C5FFFFFF", "#9E000000");
        Fl.Bind(this, TrackOffBrushProperty, "M3.surfaceContainerHighest", "#FF36343B", "#FFE6E0E9");
        Fl.Bind(this, ThumbOnBrushProperty, "M3.onFill", "#FF000000", "#FFFFFFFF");
    }

    public bool IsOn
    {
        get => _on;
        set
        {
            if (_on == value) return;
            _on = value;
            if (System.Windows.Automation.Peers.UIElementAutomationPeer.FromElement(this) is Peer peer)
                peer.RaisePropertyChangedEvent(System.Windows.Automation.TogglePatternIdentifiers.ToggleStateProperty,
                    value ? System.Windows.Automation.ToggleState.Off : System.Windows.Automation.ToggleState.On, peer.ToggleState);
            // Kciuk się przesuwa, więc przy ograniczonych animacjach przeskakuje.
            BeginAnimation(ProgressProperty, Motion.Full ? Motion.Spring(Motion.Fast, 1).Go(Progress, value ? 1 : 0) : null);
            if (!Motion.Full) Progress = value ? 1 : 0;
        }
    }

    /// <summary>Przełącznik M3: wyłączony – tor z obwódką i mały kciuk; włączony – tor fill i duży kciuk onFill.</summary>
    protected override void OnRender(DrawingContext dc)
    {
        double p = Math.Clamp(Progress, 0, 1.2);
        double a = Math.Clamp(p, 0, 1);
        dc.DrawRectangle(Brushes.Transparent, null, new Rect(0, 0, 52, 32));
        dc.PushOpacity(1 - a);
        dc.DrawRoundedRectangle(TrackOffBrush, new Pen(OffBrush, 2), new Rect(1, 1, 50, 30), 15, 15);
        dc.Pop();
        dc.PushOpacity(a);
        dc.DrawRoundedRectangle(OnBrush, null, new Rect(0, 0, 52, 32), 16, 16);
        dc.Pop();
        double r = 8 + 4 * a + (IsMouseOver ? 1 : 0);
        var center = new Point(16 + 20 * p, 16);
        dc.PushOpacity(1 - a);
        dc.DrawEllipse(OffBrush, null, center, r, r);
        dc.Pop();
        dc.PushOpacity(a);
        dc.DrawEllipse(ThumbOnBrush, null, center, r, r);
        dc.Pop();
    }

    protected override void OnMouseEnter(MouseEventArgs e) => InvalidateVisual();
    protected override void OnMouseLeave(MouseEventArgs e) => InvalidateVisual();

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
    {
        CaptureMouse();
        e.Handled = true;
    }

    /// <summary>Tylko puszczenie po własnym naciśnięciu: samo potrafi przyjść z okna wyboru pliku zamkniętego dwuklikiem.</summary>
    protected override void OnMouseLeftButtonUp(MouseButtonEventArgs e)
    {
        if (!IsMouseCaptured) return;
        bool over = new Rect(RenderSize).Contains(e.GetPosition(this));
        ReleaseMouseCapture();
        if (over) Flip();
        e.Handled = true;
    }

    protected override System.Windows.Automation.Peers.AutomationPeer OnCreateAutomationPeer() => new Peer(this);

    /// <summary>Dla czytników ekranu: przełącznik z nazwą i stanem.</summary>
    sealed class Peer(ToggleSwitch owner) : System.Windows.Automation.Peers.FrameworkElementAutomationPeer(owner), System.Windows.Automation.Provider.IToggleProvider
    {
        public System.Windows.Automation.ToggleState ToggleState => owner._on ? System.Windows.Automation.ToggleState.On : System.Windows.Automation.ToggleState.Off;
        public void Toggle()
        {
            if (!IsEnabled()) throw new System.Windows.Automation.ElementNotEnabledException();
            owner.Flip();
        }
        protected override System.Windows.Automation.Peers.AutomationControlType GetAutomationControlTypeCore() => System.Windows.Automation.Peers.AutomationControlType.Button;
        protected override string GetClassNameCore() => nameof(ToggleSwitch);
        public override object GetPattern(System.Windows.Automation.Peers.PatternInterface pattern) =>
            pattern == System.Windows.Automation.Peers.PatternInterface.Toggle ? this : base.GetPattern(pattern);
    }

    protected override void OnKeyDown(KeyEventArgs e)
    {
        if (e.Key is not (Key.Space or Key.Enter)) return;
        Flip();
        e.Handled = true;
    }

    void Flip()
    {
        IsOn = !IsOn;
        Toggled?.Invoke(_on);
    }
}

/// <summary>Kwadrat nasycenie × jasność dla wybranego odcienia.</summary>
internal sealed class SvSquare : FrameworkElement
{
    static readonly Brush White = Freeze(new LinearGradientBrush(Colors.White, Color.FromArgb(0, 255, 255, 255), 0));
    static readonly Brush Black = Freeze(new LinearGradientBrush(Color.FromArgb(0, 0, 0, 0), Colors.Black, 90));
    static Brush Freeze(Brush b) { b.Freeze(); return b; }

    public double Hue, S, V;
    public event Action? Changed;

    public SvSquare() { Cursor = Cursors.Cross; ClipToBounds = true; }

    public void Refresh() => InvalidateVisual();

    protected override void OnRender(DrawingContext dc)
    {
        var rect = new Rect(RenderSize);
        dc.PushClip(new RectangleGeometry(rect, 6, 6));
        dc.DrawRectangle(Ui.Brush(Ui.FromHsv(Hue, 1, 1)), null, rect);
        dc.DrawRectangle(White, null, rect);
        dc.DrawRectangle(Black, null, rect);
        dc.Pop();
        var p = new Point(S * ActualWidth, (1 - V) * ActualHeight);
        dc.DrawEllipse(null, new Pen(Brushes.Black, 3), p, 6, 6);
        dc.DrawEllipse(null, new Pen(Brushes.White, 1.5), p, 6, 6);
    }

    void Pick(MouseEventArgs e)
    {
        var p = e.GetPosition(this);
        S = Math.Clamp(p.X / Math.Max(1, ActualWidth), 0, 1);
        V = 1 - Math.Clamp(p.Y / Math.Max(1, ActualHeight), 0, 1);
        InvalidateVisual();
        Changed?.Invoke();
    }

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e) { CaptureMouse(); Pick(e); e.Handled = true; }
    protected override void OnMouseMove(MouseEventArgs e) { if (IsMouseCaptured) Pick(e); }
    protected override void OnMouseLeftButtonUp(MouseButtonEventArgs e) { ReleaseMouseCapture(); e.Handled = true; }
}

/// <summary>Poziomy pasek z gradientem (odcień albo krycie).</summary>
internal sealed class GradientBar : FrameworkElement
{
    public Brush? Fill;
    public double Value;
    public event Action? Changed;

    public GradientBar() { Height = 14; Cursor = Cursors.Hand; }

    public void Refresh() => InvalidateVisual();

    protected override void OnRender(DrawingContext dc)
    {
        var rect = new Rect(0, 2, ActualWidth, ActualHeight - 4);
        dc.DrawRectangle(Brushes.Transparent, null, new Rect(RenderSize));
        dc.DrawRoundedRectangle(Fill, null, rect, 5, 5);
        var p = new Point(Math.Clamp(Value * ActualWidth, 5, Math.Max(5, ActualWidth - 5)), ActualHeight / 2);
        dc.DrawEllipse(Brushes.White, new Pen(Brushes.Black, 1.5), p, 6, 6);
    }

    void Pick(MouseEventArgs e)
    {
        Value = Math.Clamp(e.GetPosition(this).X / Math.Max(1, ActualWidth), 0, 1);
        InvalidateVisual();
        Changed?.Invoke();
    }

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e) { CaptureMouse(); Pick(e); e.Handled = true; }
    protected override void OnMouseMove(MouseEventArgs e) { if (IsMouseCaptured) Pick(e); }
    protected override void OnMouseLeftButtonUp(MouseButtonEventArgs e) { ReleaseMouseCapture(); e.Handled = true; }
}

/// <summary>Przycisk z próbką koloru; po kliknięciu otwiera próbnik (kwadrat SV, odcień, krycie, kod HEX, gotowe kolory).</summary>
internal sealed class ColorButton : Button
{
    static readonly string[] Presets =
    {
        "#FFFFFFFF", "#FF9AA1AD", "#FF16161C", "#FF000000", "#FF7C9CFF", "#FF5B7CFA", "#FF8A5CFF", "#FFD6369B",
        "#FFE5484D", "#FFE8A54B", "#FFF2C94C", "#FF3FB950", "#FF29D3C2", "#FF1E7FE8", "#FF0E3A5C", "#FF3A2E24",
    };

    static readonly Brush HueBrush = MakeHue();
    readonly bool _alpha;
    readonly Border _swatch = new() { Width = 22, Height = 22, CornerRadius = new CornerRadius(11), BorderThickness = new Thickness(1), BorderBrush = Ui.Brush("#40808080") };
    readonly TextBlock _label = new() { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(8, 0, 0, 0) };
    static readonly FontFamily Mono = new("Cascadia Mono, Consolas");
    Color _color;
    Popup? _popup;
    string? _caption;
    public event Action<string>? ColorChanged;

    public ColorButton(string hex, bool alpha = true)
    {
        _alpha = alpha;
        _color = Ui.Col(hex, Colors.Gray);
        if (!alpha) _color.A = 255;
        SetResourceReference(StyleProperty, typeof(Button)); // styl Fluent nie obejmuje sam klas pochodnych
        Padding = new Thickness(6, 5, 10, 5);
        MinWidth = 128;
        HorizontalContentAlignment = HorizontalAlignment.Left;
        var row = new StackPanel { Orientation = Orientation.Horizontal };
        row.Children.Add(_swatch);
        row.Children.Add(_label);
        Content = row;
        Show();
        Click += (_, _) => Open();
    }

    /// <summary>Kolor ustawiony z zewnątrz (np. klik w próbkę) – bez zgłaszania zmiany. `caption` zastępuje kod koloru.</summary>
    public void Set(Color c, string? caption = null)
    {
        _color = c;
        _caption = caption;
        _popup = null;
        Show();
    }

    string Hex => _alpha ? Ui.Hex(_color) : $"#{_color.R:X2}{_color.G:X2}{_color.B:X2}";

    void Show()
    {
        _swatch.Background = Ui.Brush(_color);
        _label.Text = _caption ?? Hex;
        _label.FontSize = _caption == null ? 12 : 14;
        if (_caption == null) _label.FontFamily = Mono;
        else _label.ClearValue(TextBlock.FontFamilyProperty);
    }

    void Open()
    {
        if (_popup != null) { _popup.IsOpen = true; return; }

        Ui.Hsv(_color, out double h, out double s, out double v);
        var square = new SvSquare { Width = 236, Height = 150, Hue = h, S = s, V = v };
        var hue = new GradientBar { Fill = HueBrush, Value = h / 360, Margin = new Thickness(0, 10, 0, 0) };
        var alpha = new GradientBar { Value = _color.A / 255.0, Margin = new Thickness(0, 8, 0, 0) };
        var hex = new TextBox { Text = Hex, Width = 110, FontFamily = Mono, FontSize = 12, Margin = new Thickness(0, 10, 0, 0), HorizontalAlignment = HorizontalAlignment.Left };

        void Commit(bool fromHex, bool notify = true)
        {
            if (notify) _caption = null;
            if (!fromHex) _color = Ui.FromHsv(square.Hue, square.S, square.V, _alpha ? (byte)Math.Round(alpha.Value * 255) : (byte)255);
            var opaque = Color.FromRgb(_color.R, _color.G, _color.B);
            alpha.Fill = new LinearGradientBrush(Color.FromArgb(0, opaque.R, opaque.G, opaque.B), opaque, 0);
            alpha.Refresh();
            Show();
            // Zawsze aktualne: inaczej zamknięcie okienka (LostFocus pola) przywracało kolor sprzed wyboru myszą.
            hex.Text = Hex;
            if (notify) ColorChanged?.Invoke(Ui.Hex(_color));
        }

        void SetColor(Color c)
        {
            _color = _alpha ? c : Color.FromRgb(c.R, c.G, c.B);
            Ui.Hsv(_color, out double nh, out double ns, out double nv);
            square.Hue = nh; square.S = ns; square.V = nv;
            hue.Value = nh / 360;
            alpha.Value = _color.A / 255.0;
            square.Refresh();
            hue.Refresh();
            Commit(true);
        }

        square.Changed += () => Commit(false);
        hue.Changed += () =>
        {
            square.Hue = hue.Value * 360;
            square.Refresh();
            Commit(false);
        };
        alpha.Changed += () => Commit(false);
        hex.KeyDown += (_, e) =>
        {
            if (e.Key != Key.Enter) return;
            SetColor(Ui.Col(hex.Text.Trim(), _color));
            hex.Text = Hex;
            e.Handled = true;
        };
        hex.LostFocus += (_, _) => { if (hex.Text.Trim() != Hex) SetColor(Ui.Col(hex.Text.Trim(), _color)); };

        var presets = new WrapPanel { Margin = new Thickness(-2, 8, -2, 0), Width = 240 };
        foreach (string preset in Presets)
        {
            var chip = new Border
            {
                Width = 24, Height = 24, Margin = new Thickness(3), CornerRadius = new CornerRadius(12), Cursor = Cursors.Hand,
                Background = Ui.Brush(preset), BorderThickness = new Thickness(1), BorderBrush = Ui.Brush("#40808080"),
            };
            chip.MouseLeftButtonUp += (_, _) => SetColor(Ui.Col(preset));
            presets.Children.Add(chip);
        }

        var stack = new StackPanel();
        stack.Children.Add(square);
        stack.Children.Add(hue);
        if (_alpha) stack.Children.Add(alpha);
        stack.Children.Add(hex);
        stack.Children.Add(presets);

        var panel = new Border
        {
            Child = stack, Padding = new Thickness(12), CornerRadius = new CornerRadius(20), Margin = new Thickness(10),
            Effect = new System.Windows.Media.Effects.DropShadowEffect { BlurRadius = 14, ShadowDepth = 3, Opacity = 0.35, Direction = 270 },
        };
        panel.SetResourceReference(Border.BackgroundProperty, "M3.surfaceContainerHighest");
        _popup = new Popup { Child = panel, PlacementTarget = this, Placement = PlacementMode.Bottom, StaysOpen = false, AllowsTransparency = true, HorizontalOffset = -10 };
        // Okienko jest poza oknem, więc Tab do niego nie wchodzi: z klawiatury kolor wpisuje się kodem.
        _popup.Opened += (_, _) => Dispatcher.BeginInvoke(() => { hex.Focus(); hex.SelectAll(); });
        panel.PreviewKeyDown += (_, e) =>
        {
            if (e.Key != Key.Escape) return;
            hex.Text = Hex; // niedokończony kod nie zmienia koloru
            _popup!.IsOpen = false;
            Focus();
            e.Handled = true;
        };
        Commit(true, notify: false); // samo otwarcie niczego nie zmienia
        _popup.IsOpen = true;
    }

    static Brush MakeHue()
    {
        var b = new LinearGradientBrush { StartPoint = new Point(0, 0), EndPoint = new Point(1, 0) };
        for (int i = 0; i <= 6; i++) b.GradientStops.Add(new GradientStop(Ui.FromHsv(i * 60, 1, 1), i / 6.0));
        b.Freeze();
        return b;
    }
}
