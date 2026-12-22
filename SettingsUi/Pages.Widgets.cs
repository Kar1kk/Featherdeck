using System.Globalization;
using System.Net.Http;
using System.Text.Json;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Threading;

namespace Wyspa.SettingsUi;

/// <summary>Widżety na pulpicie, pogoda i minutnik.</summary>
internal sealed partial class SettingsWindow
{
    Page WidgetsPage()
    {
        var p = new Page("Widgets", "What shows on your wallpaper, the weather and the focus timer.");
        var w = S.Widgets;
        var preview = new DeskPreview(w);
        var missing = Fl.Text("", 12, secondary: true, wrap: true);
        missing.HorizontalAlignment = HorizontalAlignment.Center;
        missing.Margin = new Thickness(0, 10, 0, 0);
        List<UIElement> rows = new();
        void Show()
        {
            preview.InvalidateMeasure(); // inny monitor ma inne proporcje
            preview.InvalidateVisual();
            var lost = preview.Lost();
            missing.Text = !w.Desktop || lost.Count == 0 ? "" : Loc.F("No room on this screen for: {0}. A smaller size may help.", string.Join(", ", lost.Select(Loc.T)));
            missing.Visibility = missing.Text == "" ? Visibility.Collapsed : Visibility.Visible;
            foreach (var r in rows) (r.IsEnabled, r.Opacity) = (w.Desktop, w.Desktop ? 1 : 0.38);
        }
        void Edited() { Show(); Changed(); }

        p.Toggle("Show anything on the wallpaper", "One click in the menu of the tray icon does the same. When it's off, nothing is drawn or measured.",
            () => w.Desktop, v => { w.Desktop = v; Edited(); });
        var stack = new StackPanel { Margin = new Thickness(0, 14, 0, 0) };
        stack.Children.Add(preview);
        stack.Children.Add(missing);
        p.Add(stack);
        int first = p.Root.Children.Count;

        p.Section("On the wallpaper");
        p.Toggle("Clock", "Large, with the date.", () => w.ShowClock, v => { w.ShowClock = v; Edited(); });
        p.Toggle("Weather", "Needs a place, chosen at the bottom of this page.", () => w.ShowWeather, v => { w.ShowWeather = v; Edited(); });
        p.Toggle("Calendar", null, () => w.ShowCalendar, v => { w.ShowCalendar = v; Edited(); });
        p.Toggle("System stats", "Load of the processor, memory and graphics card.", () => w.ShowStats, v => { w.ShowStats = v; Edited(); });
        p.Toggle("Tasks", "The open ones from the right panel.", () => w.ShowTodo, v => { w.ShowTodo = v; Edited(); });
        p.Toggle("Now playing", "Cover, title and artist. Gone when nothing is open to play.", () => w.ShowMedia, v => { w.ShowMedia = v; Edited(); });

        p.Section("Cards");
        p.Add(Tiles("cards", new[]
        {
            ("solid", "Solid", "Easiest to read", CardStage(1)),
            ("glass", "See-through", "The wallpaper shows a little", CardStage(0.72)),
            ("none", "No background", "Text straight on the wallpaper, best on a calm one", CardStage(0)),
        }, w.Cards, v => { w.Cards = v; Edited(); }));

        p.Section("Clock");
        p.Add(Tiles("clock", new[]
        {
            ("stacked", "Two lines", "Hours above minutes", ClockStage("19\n42")),
            ("line", "One line", "Lower, leaves more room for the rest", ClockStage("19:42")),
        }, w.ClockStyle, v => { w.ClockStyle = v; Edited(); }));
        p.Toggle("12-hour clock", "7:42 with AM or PM next to the date.", () => w.Hour12, v => { w.Hour12 = v; Edited(); });

        p.Section("Placement");
        p.Add(Tiles("side", new[]
        {
            ("left", "Left side", "", SideStage(HorizontalAlignment.Left)),
            ("right", "Right side", "", SideStage(HorizontalAlignment.Right)),
        }, w.Side, v => { w.Side = v; Edited(); }));
        p.Choice("Size", null, new[] { ("Small", "small"), ("Normal", "normal"), ("Large", "large") }, () => w.Size, v => { w.Size = v; Edited(); });
        var screens = Screens.All();
        if (screens.Count > 1 || w.Screen != "")
        {
            var options = new List<(string, string)> { ("Same as the island", "") };
            options.AddRange(screens.Where(s => !s.Primary || s.Device == w.Screen).Select(s => (s.Label, s.Device)));
            if (options.All(o => o.Item2 != w.Screen)) options.Add(("Not connected now", w.Screen));
            p.Choice("Screen", null, options, () => w.Screen, v => { w.Screen = v; Edited(); });
        }
        rows.AddRange(p.Root.Children.Cast<UIElement>().Skip(first));
        Show();

        p.Section("Weather");
        WeatherRows(p, Show);

        p.Section("Focus timer");
        p.Slider("Focus", null, 5, 120, 5, () => w.FocusMinutes, v => { w.FocusMinutes = v; Changed(); }, " min");
        p.Slider("Break", null, 1, 30, 1, () => w.BreakMinutes, v => { w.BreakMinutes = v; Changed(); }, " min");
        p.Toggle("Sound when time is up", null, () => w.TimerSound, v => { w.TimerSound = v; Changed(); });
        return p;
    }

    /// <summary>Rząd kafli z miniaturami do wyboru jednej wartości.</summary>
    static UniformGrid Tiles(string group, (string Id, string Name, string Desc, Border Stage)[] options, string current, Action<string> set)
    {
        var grid = new UniformGrid { Rows = 1, Margin = new Thickness(-5, 0, -5, 0) };
        foreach (var (id, name, desc, stage) in options)
        {
            var stack = new StackPanel();
            stack.Children.Add(stage);
            stack.Children.Add(Fl.Text(name, 14, FontWeights.SemiBold));
            if (desc != "") stack.Children.Add(Fl.Text(desc, 12, secondary: true, wrap: true));
            var tile = new RadioButton { GroupName = group, Content = stack, IsChecked = current == id, Margin = new Thickness(5, 0, 5, 0) };
            System.Windows.Automation.AutomationProperties.SetName(tile, Loc.T(name));
            tile.SetResourceReference(StyleProperty, "M3.Tile");
            tile.Checked += (_, _) => set(id);
            grid.Children.Add(tile);
        }
        return grid;
    }

    /// <summary>Kawałek tapety: przejście barw w tonie, do którego wyspa dobiera kolor zegara.</summary>
    static Border Stage(UIElement child, double height)
    {
        var back = new Border { CornerRadius = new CornerRadius(12) };
        back.SetResourceReference(Border.BackgroundProperty, "M3.clockBack");
        var glow = new Border { CornerRadius = new CornerRadius(12), Opacity = 0.35, OpacityMask = new LinearGradientBrush(Colors.Transparent, Colors.Black, 30) };
        glow.SetResourceReference(Border.BackgroundProperty, "M3.source");
        var grid = new Grid { Height = height };
        grid.Children.Add(back);
        grid.Children.Add(glow);
        grid.Children.Add(child);
        return new Border { Child = grid, Margin = new Thickness(0, 0, 0, 12) };
    }

    static Border CardStage(double opacity)
    {
        var card = new Border { CornerRadius = new CornerRadius(12), Opacity = opacity };
        card.SetResourceReference(Border.BackgroundProperty, "M3.card");
        string ink = opacity == 0 ? "M3.clock" : "M3.onCard";
        var big = new TextBlock { Text = "6°", FontSize = 22, FontWeight = FontWeights.Bold };
        var small = new TextBlock { Text = Loc.T("rain"), FontSize = 12, Margin = new Thickness(8, 5, 0, 0), VerticalAlignment = VerticalAlignment.Center };
        foreach (var t in new[] { big, small }) t.SetResourceReference(TextBlock.ForegroundProperty, ink);
        var text = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(16, 0, 0, 0) };
        text.Children.Add(big);
        text.Children.Add(small);
        var dot = new Border { Width = 26, Height = 26, CornerRadius = new CornerRadius(13), HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 0, 14, 0) };
        dot.SetResourceReference(Border.BackgroundProperty, "M3.bright");
        var grid = new Grid { Width = 168, Height = 54 };
        grid.Children.Add(card);
        grid.Children.Add(text);
        grid.Children.Add(dot);
        return Stage(grid, 96);
    }

    static Border ClockStage(string text)
    {
        var t = new TextBlock
        {
            Text = text, FontSize = 40, FontWeight = FontWeights.Black, LineHeight = 38, LineStackingStrategy = LineStackingStrategy.BlockLineHeight,
            HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center,
        };
        t.SetResourceReference(TextBlock.ForegroundProperty, "M3.clock");
        return Stage(t, 96);
    }

    static Border SideStage(HorizontalAlignment side)
    {
        var column = new StackPanel { Width = 46, HorizontalAlignment = side, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(8, 0, 8, 0) };
        foreach (var (role, height, radius) in new[] { ("card", 32, 6), ("clock", 16, 3), ("card", 14, 5) })
        {
            var b = new Border { Height = height, CornerRadius = new CornerRadius(radius), Margin = new Thickness(role == "clock" ? 8 : 0, 3, role == "clock" ? 8 : 0, 3) };
            b.SetResourceReference(Border.BackgroundProperty, "M3." + role);
            column.Children.Add(b);
        }
        return Stage(column, 96);
    }

    FileSystemWatcher? _switchWatcher;

    /// <summary>Menu ikony zmienia w pliku ustawień sam główny przełącznik widżetów. Bez przejęcia tej zmiany najbliższy zapis z okna by ją cofnął.</summary>
    void WatchDesktopSwitch()
    {
        Directory.CreateDirectory(Store.Dir);
        _switchWatcher = new FileSystemWatcher(Store.Dir, Path.GetFileName(Store.SettingsPath)) { NotifyFilter = NotifyFilters.LastWrite | NotifyFilters.FileName };
        void Poke(object? _, FileSystemEventArgs __) => Dispatcher.BeginInvoke(() =>
        {
            if (_saveTimer.IsEnabled || !File.Exists(Store.SettingsPath)) return; // zaraz i tak zapisze się to, co widać w oknie
            if (Store.DesktopSwitch() is not { } on || on == S.Widgets.Desktop) return;
            S.Widgets.Desktop = on;
            if (_page == "widgets") Rebuild();
        });
        _switchWatcher.Changed += Poke;
        _switchWatcher.Created += Poke;
        _switchWatcher.Renamed += (s, e) => Poke(s, e);
        _switchWatcher.EnableRaisingEvents = true;
        Closed += (_, _) => _switchWatcher.Dispose();
    }

    void WeatherRows(Page p, Action chosen)
    {
        var w = S.Widgets;
        var query = new TextBox { Width = 190, Text = w.WeatherCity, VerticalContentAlignment = VerticalAlignment.Center };
        var results = new ComboBox { Width = 290, IsEnabled = false };
        var search = Fl.Btn("Search", () => { });
        search.Margin = new Thickness(8, 0, 0, 0);
        var matches = new List<(string Label, double Lat, double Lon)>();

        async void Search()
        {
            string text = query.Text.Trim();
            if (text.Length < 2) return;
            search.IsEnabled = false;
            try
            {
                using var http = new HttpClient { Timeout = TimeSpan.FromSeconds(10) };
                string url = "https://geocoding-api.open-meteo.com/v1/search?count=6&language=" + Loc.Current + "&format=json&name=" + Uri.EscapeDataString(text);
                using var doc = JsonDocument.Parse(await http.GetStringAsync(url));
                matches.Clear();
                results.Items.Clear();
                if (doc.RootElement.TryGetProperty("results", out var list))
                {
                    foreach (var r in list.EnumerateArray())
                    {
                        string name = r.GetProperty("name").GetString() ?? "";
                        string region = r.TryGetProperty("admin1", out var a) ? a.GetString() ?? "" : "";
                        string country = r.TryGetProperty("country", out var c) ? c.GetString() ?? "" : "";
                        matches.Add((name, r.GetProperty("latitude").GetDouble(), r.GetProperty("longitude").GetDouble()));
                        results.Items.Add(string.Join(", ", new[] { name, region, country }.Where(x => x.Length > 0)));
                    }
                }
                results.IsEnabled = matches.Count > 0;
                if (matches.Count == 0) results.Items.Add(Loc.T("No match"));
                results.SelectedIndex = -1;
                results.IsDropDownOpen = matches.Count > 0;
            }
            catch (Exception ex)
            {
                MessageBox.Show(Loc.F("Could not search for the place: {0}", ex.Message), "Featherdeck", MessageBoxButton.OK, MessageBoxImage.Information);
            }
            finally { search.IsEnabled = true; }
        }

        search.Click += (_, _) => Search();
        query.KeyDown += (_, e) => { if (e.Key == Key.Enter) Search(); };
        Grid place = null!;
        results.SelectionChanged += (_, _) =>
        {
            int i = results.SelectedIndex;
            if (i < 0 || i >= matches.Count) return;
            (w.WeatherCity, w.WeatherLat, w.WeatherLon) = matches[i];
            query.Text = w.WeatherCity;
            Line(place, 1).Text = Now();
            chosen();
            Changed();
        };

        var searchRow = new StackPanel { Orientation = Orientation.Horizontal };
        searchRow.Children.Add(query);
        searchRow.Children.Add(search);
        string Now() => Loc.F("{0} Data from open-meteo.com; only the coordinates are sent.", w.WeatherLat != 0 || w.WeatherLon != 0
            ? string.Format(CultureInfo.InvariantCulture, Loc.T("Now: {0} ({1:0.##}°, {2:0.##}°)."), w.WeatherCity, w.WeatherLat, w.WeatherLon)
            : Loc.T("No place chosen yet."));
        place = p.Row("Place", Now(), searchRow);
        p.Row("Search results", "Pick the right place from the list.", results);
    }
}

/// <summary>Miejsca widżetów na ekranie: to samo co `layout` w featherdeck-rs/src/widgets/layout.rs, więc zmieniaj oba naraz.</summary>
internal static class DeskLayout
{
    public const double W = 440, G = 12, StatW = 132, StatH = 120, TodoTop = 56, TodoRow = 30;
    const double TopH = 3 * StatH + 2 * G, CalendarH = 320, MediaH = 88, ClockH = 118, DateH = 42, WeatherH = 128;
    public const string Stats = "System stats", Calendar = "Calendar", Media = "Now playing", Todo = "Tasks", Clock = "Clock", Weather = "Weather";

    /// <summary>Włączone widżety od góry; pogoda bez wybranego miejsca nie ma czego pokazać.</summary>
    public static List<string> Parts(WidgetSettings w) => new[]
    {
        (Stats, w.ShowStats), (Calendar, w.ShowCalendar), (Media, w.ShowMedia), (Todo, w.ShowTodo),
        (Clock, w.ShowClock), (Weather, w.ShowWeather && (w.WeatherLat != 0 || w.WeatherLon != 0)),
    }.Where(p => p.Item2).Select(p => p.Item1).ToList();

    public static List<(string Part, Rect At)> Place(List<string> parts, bool left, bool line, int todos, double height)
    {
        var on = parts.ToList();
        var places = new List<(string Part, Rect At)>();
        double clockH = DateH + (line ? ClockH : 2 * ClockH);
        int most = Math.Clamp(todos, 1, 6);
        foreach (string drop in new[] { "", Calendar, Stats, Media, Todo, Weather })
        {
            if (drop != "" && (on.Count == 1 || !on.Remove(drop))) continue;
            if (drop == Calendar && !line && on.Take(2).SequenceEqual(new[] { Stats, Clock })
                && (on.Contains(Weather) ? height - WeatherH - G : height) >= TopH)
            {
                (places, _) = Stack(on.Skip(1).ToList(), 0, clockH, height);
                places = places.Select(p => p.Part == Clock ? (p.Part, new Rect(0, p.At.Y, W - StatW - G, p.At.Height)) : p).ToList();
                places.Add((Stats, new Rect(W - StatW, 0, StatW, TopH)));
                break;
            }
            bool fits = false;
            for (int rows = most, least = on.Contains(Calendar) ? Math.Min(most, 3) : 1; rows >= least && !fits; rows--)
                (places, fits) = Stack(on, rows, clockH, height);
            if (fits) break;
        }
        return left ? places.Select(p => (p.Part, new Rect(W - p.At.Right, p.At.Y, p.At.Width, p.At.Height))).ToList() : places;
    }

    static (List<(string Part, Rect At)>, bool) Stack(List<string> on, int rows, double clockH, double height)
    {
        bool both = on.Contains(Stats) && on.Contains(Calendar);
        var places = new List<(string Part, Rect At)>();
        double top = 0, bottom = height + G;
        if (both) places.Add((Stats, new Rect(W - StatW, 0, StatW, TopH)));
        foreach (string p in on)
        {
            if (p is Clock or Weather || both && p == Stats) continue;
            double h = p switch { Stats => StatH, Calendar => both ? TopH : CalendarH, Media => MediaH, _ => TodoTop + rows * TodoRow + G };
            places.Add((p, new Rect(0, top, both && p == Calendar ? W - StatW - G : W, h)));
            top += h + G;
        }
        foreach (var (p, h) in new[] { (Weather, WeatherH), (Clock, clockH) })
        {
            if (!on.Contains(p)) continue;
            places.Add((p, new Rect(0, bottom - G - h, W, h)));
            bottom -= G + h;
        }
        return (places, top <= bottom && bottom >= 0);
    }
}

/// <summary>Ekran z widżetami w tych samych proporcjach co na prawdziwym monitorze.</summary>
internal sealed class DeskPreview : FrameworkElement
{
    const int SampleTasks = 3;
    readonly WidgetSettings _w;

    public DeskPreview(WidgetSettings w)
    {
        _w = w;
        HorizontalAlignment = HorizontalAlignment.Center;
        System.Windows.Automation.AutomationProperties.SetName(this, Loc.T("Preview of the wallpaper"));
    }

    /// <summary>Ekran, jego skala i odstęp od krawędzi w pikselach; wysokość kolumny w jednostkach układu.</summary>
    (ScreenInfo Screen, double Scale, double Gap, double Height) Measure()
    {
        var s = Screens.Pick(_w.Screen);
        double gap = Math.Floor(16 * s.DpiScale), scale = s.DpiScale * _w.Size switch { "small" => 0.8, "large" => 1.25, _ => 1 };
        return (s, scale, gap, (s.Work.Height - 2 * gap) / scale);
    }

    List<(string Part, Rect At)> Places() => DeskLayout.Place(DeskLayout.Parts(_w), _w.Side == "left", _w.ClockStyle == "line", SampleTasks, Measure().Height);

    /// <summary>Włączone widżety, na które nie ma miejsca.</summary>
    public List<string> Lost() => DeskLayout.Parts(_w).Except(Places().Select(p => p.Part)).ToList();

    protected override Size MeasureOverride(Size available)
    {
        var b = Measure().Screen.Bounds;
        double aspect = (double)b.Width / Math.Max(1, b.Height), h = Math.Min(270, 640 / aspect);
        return new Size(h * aspect, h);
    }

    protected override void OnRender(DrawingContext dc)
    {
        Brush B(string role) => (Brush)FindResource("M3." + role);
        var (screen, scale, gap, _) = Measure();
        double w = ActualWidth, h = ActualHeight, k = h / screen.Bounds.Height; // piksel ekranu na podglądzie
        dc.PushClip(new RectangleGeometry(new Rect(0, 0, w, h), 16, 16));
        dc.DrawRectangle(B("clockBack"), null, new Rect(0, 0, w, h));
        dc.PushOpacityMask(new LinearGradientBrush(Colors.Transparent, Colors.Black, 30));
        dc.PushOpacity(0.35);
        dc.DrawRectangle(B("source"), null, new Rect(0, 0, w, h));
        dc.Pop();
        dc.Pop();
        if (screen.Primary) dc.DrawRoundedRectangle(B("surface"), null, new Rect(w / 2 - 40, 5, 80, 9), 4.5, 4.5);
        if (_w.Desktop)
        {
            double u = k * scale, column = DeskLayout.W * u;
            double x = _w.Side == "left" ? (screen.Work.Left - screen.Bounds.Left + gap) * k : w - (screen.Bounds.Right - screen.Work.Right + gap) * k - column;
            dc.PushTransform(new MatrixTransform(u, 0, 0, u, x, (screen.Work.Top - screen.Bounds.Top + gap) * k));
            foreach (var (part, at) in Places()) Draw(dc, B, part, at);
            dc.Pop();
        }
        dc.Pop();
    }

    void Draw(DrawingContext dc, Func<string, Brush> b, string part, Rect r)
    {
        bool bare = _w.Cards == "none", left = _w.Side == "left";
        Brush ink = b(bare ? "clock" : "onCard"), bright = b("bright");
        void Card(Rect at, string role = "card")
        {
            dc.PushOpacity(_w.Cards switch { "none" => 0, "glass" => 0.72, _ => 1 });
            dc.DrawRoundedRectangle(b(role), null, at, 30, 30);
            dc.Pop();
        }
        void Bar(double x, double y, double width, double height, Brush brush, double opacity = 1)
        {
            dc.PushOpacity(opacity);
            dc.DrawRoundedRectangle(brush, null, new Rect(x, y, width, height), height / 2, height / 2);
            dc.Pop();
        }
        switch (part)
        {
            case DeskLayout.Stats:
                bool column = r.Width == DeskLayout.StatW;
                double w = column ? r.Width : (r.Width - 2 * DeskLayout.G) / 3;
                string[] roles = { "card", "secondaryContainer", "tertiaryContainer" };
                for (int i = 0; i < 3; i++)
                {
                    var at = new Rect(r.X + (column ? 0 : i * (w + DeskLayout.G)), r.Y + (column ? i * (DeskLayout.StatH + DeskLayout.G) : 0), w, DeskLayout.StatH);
                    Card(at, roles[i]);
                    dc.DrawEllipse(i == 2 ? b("tertiary") : bright, null, new Point(at.Right - 28, at.Y + 28), 17, 17);
                    Bar(at.X + 16, at.Bottom - 52, 54, 20, ink);
                    Bar(at.X + 16, at.Bottom - 26, 34, 10, ink, 0.6);
                }
                break;
            case DeskLayout.Calendar:
                Card(r);
                Bar(r.X + 16, r.Y + 16, 124, 32, bright);
                double cw = (r.Width - 24) / 7, rh = (r.Height - 68) / 7;
                for (int i = 0; i < 31; i++)
                {
                    var c = new Point(r.X + 12 + (i % 7 + 0.5) * cw, r.Y + 58 + (i / 7 + 1.5) * rh);
                    if (i == 16) dc.DrawEllipse(bright, null, c, 16, 16);
                    else Bar(c.X - 7, c.Y - 5, 14, 10, ink, 0.7);
                }
                break;
            case DeskLayout.Media:
                Card(r);
                dc.DrawRoundedRectangle(b("tertiary"), null, new Rect(r.X + 12, r.Y + 12, 64, 64), 18, 18);
                Bar(r.X + 90, r.Y + 26, 190, 14, ink);
                Bar(r.X + 90, r.Y + 50, 120, 10, ink, 0.6);
                dc.DrawEllipse(bright, null, new Point(r.Right - 38, r.Y + 44), 21, 21);
                break;
            case DeskLayout.Todo:
                Card(r);
                Bar(r.X + 16, r.Y + 16, 80, 32, bright);
                for (int i = 0; i < (r.Height - DeskLayout.TodoTop - DeskLayout.G) / DeskLayout.TodoRow; i++)
                {
                    double y = r.Y + DeskLayout.TodoTop + (i + 0.5) * DeskLayout.TodoRow;
                    dc.DrawEllipse(null, new Pen(ink, 3), new Point(r.X + 30, y), 7, 7);
                    Bar(r.X + 52, y - 5, new[] { 260, 150, 210, 120, 180, 230 }[i % 6], 10, ink, 0.8);
                }
                break;
            case DeskLayout.Clock:
                // Kolumna obok wskaźników jest wąska, a cyfry i tak trzymają się krawędzi.
                string hour = _w.Hour12 ? "7" : "19";
                string[] lines = _w.ClockStyle == "line" ? new[] { hour + ":42" } : new[] { hour, "42" };
                for (int i = 0; i < lines.Length; i++)
                {
                    var t = new FormattedText(lines[i], System.Globalization.CultureInfo.InvariantCulture, FlowDirection.LeftToRight,
                        new Typeface(new FontFamily("Segoe UI Variable Display"), FontStyles.Normal, FontWeights.Black, FontStretches.Normal), 132, b("clock"), 1);
                    dc.DrawText(t, new Point(left ? r.X + 4 : r.Right - 4 - t.Width, r.Y + i * 112 + 59 - t.Height / 2));
                }
                double date = r.Bottom - 44;
                if (!bare) { dc.PushOpacity(_w.Cards == "glass" ? 0.72 : 1); Bar(left ? r.X : r.Right - 190, date, 190, 32, b("card")); dc.Pop(); }
                Bar(left ? r.X + 16 : r.Right - 174, date + 11, 158, 10, ink, 0.8);
                break;
            case DeskLayout.Weather:
                Card(r);
                Bar(r.X + 20, r.Y + 18, 52, 26, ink);
                Bar(r.X + 86, r.Y + 26, 70, 12, ink, 0.6);
                dc.DrawEllipse(bright, null, new Point(r.Right - 40, r.Y + 34), 23, 23);
                for (int i = 0; i < 6; i++) Bar(r.X + 20 + i * 66, r.Y + 90, 40, 14, ink, 0.7);
                break;
        }
    }
}
