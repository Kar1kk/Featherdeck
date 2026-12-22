using System.Text.Json;
using System.Windows.Markup;
using System.Windows.Threading;

namespace Wyspa.SettingsUi;

/// <summary>
/// Wygląd Material 3 okna ustawień w kolorach palety wyspy. Wyspa liczy Material You i zapisuje role do
/// palette.json; tutaj trafiają one do zasobów „M3.rola” i nadpisują klucze motywu Fluent, więc także wbudowane
/// kontrolki (listy, suwaki, pola tekstowe) dostają kolory palety. Zmiana pliku przekolorowuje okno na żywo.
/// </summary>
internal static class M3
{
    static string PalettePath => Path.Combine(Store.Dir, "palette.json");

    /// <summary>Bazowa paleta M3 (fiolet 6750A4, tryb ciemny), dopóki wyspa nie zapisze własnej.</summary>
    static readonly Dictionary<string, string> Baseline = new()
    {
        ["source"] = "#6750A4", ["surface"] = "#141218", ["surfaceContainerLow"] = "#1D1B20", ["surfaceContainer"] = "#211F26",
        ["surfaceContainerHigh"] = "#2B2930", ["surfaceContainerHighest"] = "#36343B", ["onSurface"] = "#E6E0E9",
        ["onSurfaceVariant"] = "#CAC4D0", ["outline"] = "#938F99", ["outlineVariant"] = "#49454F", ["primary"] = "#D0BCFF",
        ["onPrimary"] = "#381E72", ["primaryContainer"] = "#4F378B", ["onPrimaryContainer"] = "#EADDFF", ["secondary"] = "#CCC2DC",
        ["secondaryContainer"] = "#4A4458", ["onSecondaryContainer"] = "#E8DEF8", ["tertiary"] = "#EFB8C8", ["tertiaryContainer"] = "#633B48",
        ["onTertiary"] = "#492532", ["tertiaryCard"] = "#EFB8C8", ["brightCard"] = "#D0BCFF", ["brightSurface"] = "#D0BCFF", ["clock"] = "#D0BCFF", ["windowsAccent"] = "#D0BCFF",
        ["fill"] = "#D0BCFF", ["onFill"] = "#381E72", ["card"] = "#4F378B", ["onCard"] = "#EADDFF", ["bright"] = "#D0BCFF", ["onBright"] = "#381E72",
        ["logoBackground"] = "#4F378B", ["logoCard"] = "#EADDFF",
    };

    public static Color Role(string name) => _roles.TryGetValue(name, out var c) ? c : Ui.Col(Baseline.GetValueOrDefault(name));

    /// <summary>Czy na tym kolorze czytelniejszy jest czarny tekst.</summary>
    public static bool IsLight(Color c) => 0.299 * c.R + 0.587 * c.G + 0.114 * c.B > 140;

    /// <summary>Kontrast WCAG od 1 do 21, ten sam co w palette.rs.</summary>
    public static double Contrast(Color a, Color b)
    {
        static double Part(byte v) => v / 255.0 <= 0.04045 ? v / 255.0 / 12.92 : Math.Pow((v / 255.0 + 0.055) / 1.055, 2.4);
        static double Lum(Color c) => 0.2126 * Part(c.R) + 0.7152 * Part(c.G) + 0.0722 * Part(c.B);
        double x = Lum(a), y = Lum(b);
        return (Math.Max(x, y) + 0.05) / (Math.Min(x, y) + 0.05);
    }

    /// <summary>Kolory zaproponowane przez wyspę z bieżącej tapety, od najlepszego.</summary>
    public static List<Color> Wallpaper => Enumerable.Range(0, 8).Select(i => $"wall.{i}").TakeWhile(_roles.ContainsKey).Select(k => _roles[k]).ToList();

    static Dictionary<string, Color> _roles = new();
    static FileSystemWatcher? _watcher;
    public static event Action? Changed;

    public static void Install(Application app)
    {
        Load();
        Apply(app);
        foreach (var (key, xaml) in Styles) app.Resources[key] = XamlReader.Parse(xaml);
        app.Resources["ControlCornerRadius"] = new CornerRadius(12);
        app.Resources["OverlayCornerRadius"] = new CornerRadius(16);

        Directory.CreateDirectory(Store.Dir);
        _watcher = new FileSystemWatcher(Store.Dir, "palette.json") { NotifyFilter = NotifyFilters.LastWrite | NotifyFilters.FileName | NotifyFilters.Size };
        // Wyspa zapisuje plik jednym ruchem, ale zdarzenia przychodzą seriami – czekamy, aż ucichną.
        var debounce = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(60) };
        debounce.Tick += (_, _) =>
        {
            debounce.Stop();
            Load();
            Apply(app);
            Changed?.Invoke();
        };
        void Poke(object? _, FileSystemEventArgs __) => app.Dispatcher.BeginInvoke(() => { debounce.Stop(); debounce.Start(); });
        _watcher.Changed += Poke;
        _watcher.Created += Poke;
        _watcher.Renamed += (s, e) => Poke(s, e);
        _watcher.EnableRaisingEvents = true;
    }

    static void Load()
    {
        var roles = Baseline.ToDictionary(kv => kv.Key, kv => Ui.Col(kv.Value));
        try
        {
            if (File.Exists(PalettePath))
            {
                using var doc = JsonDocument.Parse(File.ReadAllText(PalettePath));
                foreach (var p in doc.RootElement.EnumerateObject())
                    if (p.Value.ValueKind == JsonValueKind.String) roles[p.Name] = Ui.Col(p.Value.GetString(), roles.GetValueOrDefault(p.Name));
            }
        }
        catch (Exception ex) when (ex is IOException or JsonException) { /* plik w trakcie zapisu – zostaje poprzednia paleta */ return; }
        _roles = roles;
    }

    static SolidColorBrush B(string role, double alpha = 1)
    {
        var c = Role(role);
        var b = new SolidColorBrush(Color.FromArgb((byte)Math.Round(255 * alpha), c.R, c.G, c.B));
        b.Freeze();
        return b;
    }

    static void Apply(Application app)
    {
        // Części kontrolek, których nie nadpisujemy (paski przewijania, listy), bierze motyw Fluent.
        var mode = IsLight(Role("onSurface")) ? ThemeMode.Dark : ThemeMode.Light;
        if (app.ThemeMode != mode) app.ThemeMode = mode;
        var r = app.Resources;
        foreach (var name in Baseline.Keys.Union(_roles.Keys)) r["M3." + name] = B(name);
        r["M3.hover"] = B("onSurface", 0.08);
        // Podgląd zegara: tapeta w przeciwnym tonie, bo do takiej wyspa dobiera jego kolor.
        r["M3.clockBack"] = Ui.Brush(IsLight(Role("clock")) ? "#FF1B1D22" : "#FFE4E6EA");

        // Klucze motywu Fluent → role M3.
        (string Key, string Role, double Alpha)[] map =
        {
            ("TextFillColorPrimaryBrush", "onSurface", 1), ("TextFillColorSecondaryBrush", "onSurfaceVariant", 1),
            ("TextFillColorTertiaryBrush", "outline", 1), ("TextFillColorDisabledBrush", "onSurface", 0.38),
            ("AccentFillColorDefaultBrush", "fill", 1), ("AccentFillColorSecondaryBrush", "fill", 0.9),
            ("AccentFillColorTertiaryBrush", "fill", 0.8), ("AccentFillColorDisabledBrush", "onSurface", 0.12),
            ("AccentTextFillColorPrimaryBrush", "brightSurface", 1), ("AccentTextFillColorSecondaryBrush", "brightSurface", 1),
            ("AccentTextFillColorTertiaryBrush", "brightSurface", 0.8), ("TextOnAccentFillColorPrimaryBrush", "onFill", 1),
            ("TextOnAccentFillColorSecondaryBrush", "onFill", 0.8), ("TextOnAccentFillColorDisabledBrush", "onSurface", 0.38),
            ("CardBackgroundFillColorDefaultBrush", "surfaceContainer", 1), ("CardBackgroundFillColorSecondaryBrush", "surfaceContainerLow", 1),
            ("CardStrokeColorDefaultBrush", "surfaceContainer", 0), ("ControlFillColorDefaultBrush", "surfaceContainerHigh", 1),
            ("ControlFillColorSecondaryBrush", "surfaceContainerHighest", 1), ("ControlFillColorTertiaryBrush", "surfaceContainerHigh", 1),
            ("ControlFillColorInputActiveBrush", "surfaceContainerHighest", 1), ("ControlFillColorDisabledBrush", "onSurface", 0.06),
            ("ControlStrokeColorDefaultBrush", "outlineVariant", 1), ("ControlStrokeColorSecondaryBrush", "outlineVariant", 1),
            ("ControlElevationBorderBrush", "outlineVariant", 1), ("TextControlElevationBorderBrush", "outline", 1),
            ("TextControlElevationBorderFocusedBrush", "brightSurface", 1), ("ControlStrongStrokeColorDefaultBrush", "outline", 1),
            ("ControlStrongFillColorDefaultBrush", "outline", 1), ("SubtleFillColorSecondaryBrush", "onSurface", 0.08),
            ("SubtleFillColorTertiaryBrush", "onSurface", 0.12), ("DividerStrokeColorDefaultBrush", "outlineVariant", 0.6),
            ("SolidBackgroundFillColorBaseBrush", "surface", 1), ("SolidBackgroundFillColorSecondaryBrush", "surfaceContainerLow", 1),
            ("SolidBackgroundFillColorTertiaryBrush", "surfaceContainer", 1), ("SolidBackgroundFillColorQuarternaryBrush", "surfaceContainerHigh", 1),
            ("ApplicationBackgroundBrush", "surface", 1), ("LayerFillColorDefaultBrush", "surfaceContainerLow", 1),
            ("TextControlBackground", "surfaceContainerHigh", 1), ("TextControlBackgroundPointerOver", "surfaceContainerHighest", 1),
            ("TextControlBackgroundFocused", "surfaceContainerHighest", 1), ("ComboBoxDropDownBackground", "surfaceContainerHigh", 1),
            ("ComboBoxItemPillFillBrush", "brightSurface", 1), ("ToolTipBackgroundBrush", "surfaceContainerHighest", 1), ("ToolTipForegroundBrush", "onSurface", 1),
            ("SliderThumbBackground", "brightSurface", 1), ("SliderThumbBackgroundPointerOver", "brightSurface", 0.9),
            ("SliderOuterThumbBackground", "surfaceContainerHighest", 1), ("SliderTrackFill", "outline", 1), ("SliderTrackFillPointerOver", "outline", 1),
            ("AcrylicBackgroundFillColorDefaultBrush", "surfaceContainerHigh", 1), ("FlyoutBackground", "surfaceContainerHigh", 1),
        };
        foreach (var (key, role, alpha) in map) r[key] = B(role, alpha);
        var fill = Role("fill");
        foreach (var key in new[] { "SystemAccentColor", "SystemAccentColorLight1", "SystemAccentColorLight2", "SystemAccentColorLight3",
                                    "SystemAccentColorDark1", "SystemAccentColorDark2", "SystemAccentColorDark3" })
            r[key] = fill;
    }

    /// <summary>Pasek tytułu w kolorze tła okna (Windows 11: DWMWA_CAPTION_COLOR / TEXT_COLOR / BORDER_COLOR).</summary>
    public static void TitleBar(Window w)
    {
        nint hwnd = new System.Windows.Interop.WindowInteropHelper(w).Handle;
        if (hwnd == 0) return;
        static int Ref(Color c) => c.R | c.G << 8 | c.B << 16;
        int dark = IsLight(Role("onSurface")) ? 1 : 0, caption = Ref(Role("surfaceContainerLow")), text = Ref(Role("onSurface")), border = Ref(Role("surfaceContainerLow"));
        Native.DwmSetWindowAttribute(hwnd, 20, ref dark, 4);
        Native.DwmSetWindowAttribute(hwnd, 35, ref caption, 4);
        Native.DwmSetWindowAttribute(hwnd, 36, ref text, 4);
        Native.DwmSetWindowAttribute(hwnd, 34, ref border, 4);
    }

    const string Ns = "xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\" xmlns:x=\"http://schemas.microsoft.com/winfx/2006/xaml\"";

    static string ButtonStyle(string bg, string fg) => $$"""
        <Style {{Ns}} TargetType="Button">
          <Setter Property="Background" Value="{DynamicResource M3.{{bg}}}"/>
          <Setter Property="Foreground" Value="{DynamicResource M3.{{fg}}}"/>
          <Setter Property="Padding" Value="20,8,20,9"/>
          <Setter Property="MinHeight" Value="38"/>
          <Setter Property="FontWeight" Value="SemiBold"/>
          <Setter Property="Cursor" Value="Hand"/>
          <Setter Property="FocusVisualStyle" Value="{x:Null}"/>
          <Setter Property="Template"><Setter.Value>
            <ControlTemplate TargetType="Button">
              <Grid>
                <Border CornerRadius="19" Background="{TemplateBinding Background}"/>
                <Border x:Name="state" CornerRadius="19" Background="{TemplateBinding Foreground}" Opacity="0"/>
                <ContentPresenter Margin="{TemplateBinding Padding}" HorizontalAlignment="Center" VerticalAlignment="Center" TextElement.Foreground="{TemplateBinding Foreground}"/>
              </Grid>
              <ControlTemplate.Triggers>
                <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="state" Property="Opacity" Value="0.08"/></Trigger>
                <Trigger Property="IsKeyboardFocused" Value="True"><Setter TargetName="state" Property="Opacity" Value="0.12"/></Trigger>
                <Trigger Property="IsPressed" Value="True"><Setter TargetName="state" Property="Opacity" Value="0.14"/></Trigger>
                <Trigger Property="IsEnabled" Value="False"><Setter Property="Opacity" Value="0.38"/></Trigger>
              </ControlTemplate.Triggers>
            </ControlTemplate>
          </Setter.Value></Setter>
        </Style>
        """;

    /// <summary>Szuflada nawigacji M3: element w kształcie pigułki, wybrany na secondaryContainer.</summary>
    const string NavItem = $$"""
        <Style {{Ns}} TargetType="ListBoxItem">
          <Setter Property="FocusVisualStyle" Value="{x:Null}"/>
          <Setter Property="Cursor" Value="Hand"/>
          <Setter Property="Foreground" Value="{DynamicResource M3.onSurface}"/>
          <Setter Property="Template"><Setter.Value>
            <ControlTemplate TargetType="ListBoxItem">
              <Border x:Name="pill" CornerRadius="24" Background="Transparent" Padding="{TemplateBinding Padding}" Margin="{TemplateBinding Margin}">
                <ContentPresenter VerticalAlignment="Center"/>
              </Border>
              <ControlTemplate.Triggers>
                <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="pill" Property="Background" Value="{DynamicResource M3.hover}"/></Trigger>
                <Trigger Property="IsSelected" Value="True"><Setter TargetName="pill" Property="Background" Value="{DynamicResource M3.secondaryContainer}"/><Setter Property="Foreground" Value="{DynamicResource M3.onSecondaryContainer}"/></Trigger>
              </ControlTemplate.Triggers>
            </ControlTemplate>
          </Setter.Value></Setter>
        </Style>
        """;

    /// <summary>Próbka koloru: kółko z pierścieniem i znacznikiem, gdy jest wybrana. RadioButton daje klawiaturę i czytnik ekranu.</summary>
    const string Swatch = $$"""
        <Style {{Ns}} TargetType="RadioButton">
          <Setter Property="FocusVisualStyle" Value="{x:Null}"/>
          <Setter Property="Cursor" Value="Hand"/>
          <Setter Property="Template"><Setter.Value>
            <ControlTemplate TargetType="RadioButton">
              <Grid Width="48" Height="48" Background="Transparent">
                <Ellipse x:Name="ring" Margin="1" StrokeThickness="2.5" Stroke="{DynamicResource M3.onSurface}" Opacity="0"/>
                <Ellipse x:Name="dot" Margin="6" Fill="{TemplateBinding Background}" Stroke="{DynamicResource M3.outlineVariant}" StrokeThickness="1"/>
                <ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center"/>
              </Grid>
              <ControlTemplate.Triggers>
                <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="dot" Property="Margin" Value="4"/></Trigger>
                <Trigger Property="IsKeyboardFocused" Value="True"><Setter TargetName="ring" Property="Opacity" Value="0.5"/></Trigger>
                <Trigger Property="IsChecked" Value="True"><Setter TargetName="ring" Property="Opacity" Value="1"/></Trigger>
              </ControlTemplate.Triggers>
            </ControlTemplate>
          </Setter.Value></Setter>
        </Style>
        """;

    /// <summary>Kafel wyboru z podglądem.</summary>
    const string Tile = $$"""
        <Style {{Ns}} TargetType="RadioButton">
          <Setter Property="FocusVisualStyle" Value="{x:Null}"/>
          <Setter Property="Cursor" Value="Hand"/>
          <Setter Property="Template"><Setter.Value>
            <ControlTemplate TargetType="RadioButton">
              <Border x:Name="b" CornerRadius="20" Padding="14" BorderThickness="2" Background="{DynamicResource M3.surfaceContainer}" BorderBrush="{DynamicResource M3.surfaceContainer}">
                <ContentPresenter/>
              </Border>
              <ControlTemplate.Triggers>
                <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="b" Property="Background" Value="{DynamicResource M3.surfaceContainerHigh}"/></Trigger>
                <Trigger Property="IsKeyboardFocused" Value="True"><Setter TargetName="b" Property="BorderBrush" Value="{DynamicResource M3.outline}"/></Trigger>
                <Trigger Property="IsChecked" Value="True"><Setter TargetName="b" Property="BorderBrush" Value="{DynamicResource M3.brightSurface}"/></Trigger>
              </ControlTemplate.Triggers>
            </ControlTemplate>
          </Setter.Value></Setter>
        </Style>
        """;

    /// <summary>Zwijana część strony: karta z nagłówkiem i strzałką, treść pod nią.</summary>
    const string Fold = $$"""
        <Style {{Ns}} TargetType="Expander">
          <Setter Property="Focusable" Value="False"/>
          <Setter Property="Template"><Setter.Value>
            <ControlTemplate TargetType="Expander">
              <StackPanel>
                <ToggleButton HorizontalAlignment="Stretch" Content="{TemplateBinding Header}" IsChecked="{Binding IsExpanded, RelativeSource={RelativeSource TemplatedParent}, Mode=TwoWay}"
                              AutomationProperties.Name="{TemplateBinding AutomationProperties.Name}" Cursor="Hand" FocusVisualStyle="{x:Null}">
                  <ToggleButton.Template>
                    <ControlTemplate TargetType="ToggleButton">
                      <Border x:Name="b" CornerRadius="20" Padding="18,13,18,14" BorderThickness="2" Background="{DynamicResource M3.surfaceContainer}" BorderBrush="{DynamicResource M3.surfaceContainer}">
                        <DockPanel>
                          <TextBlock x:Name="arrow" DockPanel.Dock="Right" Text="&#xE70D;" FontFamily="Segoe Fluent Icons, Segoe MDL2 Assets" FontSize="14" VerticalAlignment="Center" Margin="18,0,4,0" Foreground="{DynamicResource M3.onSurface}"/>
                          <ContentPresenter/>
                        </DockPanel>
                      </Border>
                      <ControlTemplate.Triggers>
                        <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="b" Property="Background" Value="{DynamicResource M3.surfaceContainerHigh}"/></Trigger>
                        <Trigger Property="IsKeyboardFocused" Value="True"><Setter TargetName="b" Property="BorderBrush" Value="{DynamicResource M3.outline}"/></Trigger>
                        <Trigger Property="IsChecked" Value="True"><Setter TargetName="arrow" Property="Text" Value="&#xE70E;"/></Trigger>
                      </ControlTemplate.Triggers>
                    </ControlTemplate>
                  </ToggleButton.Template>
                </ToggleButton>
                <ContentPresenter x:Name="inside" ContentSource="Content" Visibility="Collapsed"/>
              </StackPanel>
              <ControlTemplate.Triggers>
                <Trigger Property="IsExpanded" Value="True"><Setter TargetName="inside" Property="Visibility" Value="Visible"/></Trigger>
              </ControlTemplate.Triggers>
            </ControlTemplate>
          </Setter.Value></Setter>
        </Style>
        """;

    /// <summary>Pole wyszukiwania: pigułka z lupą, a podpowiedź (Tag) znika przy pierwszej literze.</summary>
    const string Search = $$"""
        <Style {{Ns}} TargetType="TextBox">
          <Setter Property="Foreground" Value="{DynamicResource M3.onSurface}"/>
          <Setter Property="CaretBrush" Value="{DynamicResource M3.onSurface}"/>
          <Setter Property="SelectionBrush" Value="{DynamicResource M3.brightSurface}"/>
          <Setter Property="FontSize" Value="14"/>
          <Setter Property="FocusVisualStyle" Value="{x:Null}"/>
          <Setter Property="Template"><Setter.Value>
            <ControlTemplate TargetType="TextBox">
              <Border x:Name="b" Height="40" CornerRadius="20" BorderThickness="2" Background="{DynamicResource M3.surfaceContainerHigh}" BorderBrush="{DynamicResource M3.surfaceContainerHigh}">
                <Grid Margin="12,0,36,0">
                  <Grid.ColumnDefinitions><ColumnDefinition Width="24"/><ColumnDefinition/></Grid.ColumnDefinitions>
                  <TextBlock Text="&#xE721;" FontFamily="Segoe Fluent Icons, Segoe MDL2 Assets" FontSize="14" VerticalAlignment="Center" Foreground="{DynamicResource M3.onSurfaceVariant}"/>
                  <TextBlock x:Name="hint" Grid.Column="1" Margin="4,0,0,1" Visibility="Collapsed" VerticalAlignment="Center" Text="{TemplateBinding Tag}" Foreground="{DynamicResource M3.onSurfaceVariant}"/>
                  <ScrollViewer x:Name="PART_ContentHost" Grid.Column="1" Margin="2,0,0,1" VerticalAlignment="Center" Focusable="False" HorizontalScrollBarVisibility="Hidden" VerticalScrollBarVisibility="Hidden"/>
                </Grid>
              </Border>
              <ControlTemplate.Triggers>
                <Trigger Property="Text" Value=""><Setter TargetName="hint" Property="Visibility" Value="Visible"/></Trigger>
                <Trigger Property="IsKeyboardFocused" Value="True"><Setter TargetName="b" Property="BorderBrush" Value="{DynamicResource M3.brightSurface}"/></Trigger>
              </ControlTemplate.Triggers>
            </ControlTemplate>
          </Setter.Value></Setter>
        </Style>
        """;

    static readonly (object Key, string Xaml)[] Styles =
    {
        (typeof(Button), ButtonStyle("secondaryContainer", "onSecondaryContainer")),
        ("AccentButtonStyle", ButtonStyle("fill", "onFill")),
        ("M3.NavItem", NavItem),
        ("M3.Swatch", Swatch),
        ("M3.Tile", Tile),
        ("M3.Fold", Fold),
        ("M3.Search", Search),
    };
}
