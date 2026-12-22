using System.Globalization;
using System.Net.Http;
using System.Text.Json;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Threading;

namespace Wyspa.SettingsUi;

/// <summary>Kolory: paleta, gotowe zestawy, role i logo.</summary>
internal sealed partial class SettingsWindow
{
    static readonly (string Name, string Hex)[] Presets =
    {
        ("Crimson", "#9B1436"), ("Red", "#E5484D"), ("Orange", "#E8793A"), ("Yellow", "#E8B93A"), ("Green", "#3FB950"), ("Teal", "#1FB5A6"),
        ("Blue", "#1E7FE8"), ("Indigo", "#5B5BF0"), ("Violet", "#8A5CFF"), ("Magenta", "#D6369B"), ("Gray", "#8A8F98"),
    };

    /// <summary>Gotowe zestawy: kolor główny i wszystkie role oprócz zegara, który dalej dobiera się do tapety, i logo, które idzie za kartami.</summary>
    static readonly (string Name, string Color, string Card, string Highlight, string Background, string SecondAccent)[] Sets =
    {
        ("Wine", "#FF9B1436", "#FF8E1B34", "#FFF6E3DC", "#FF190F11", "#FFF0B24A"),
        ("Ember", "#FFE8793A", "#FF7A2E12", "#FFFFC48A", "#FF17100C", "#FF7FD1C2"),
        ("Forest", "#FF3FA66B", "#FF1F5239", "#FFCDEBC9", "#FF0E1612", "#FFF2B84B"),
        ("Midnight", "#FF4C7DF0", "#FF1F3A7D", "#FFDCE6FF", "#FF0B1020", "#FFFFB454"),
        ("Dusk", "#FF9A7CF0", "#FF443B63", "#FFF0C6A4", "#FF17141F", "#FF9CCFD8"),
        ("Graphite", "#FF8AB4F8", "#FF363A42", "#FFF1F3F5", "#FF111315", "#FF8AB4F8"),
        ("Arcade", "#FFD81E78", "#FFA31460", "#FF6FF3FF", "#FF0A0714", "#FFFFE14A"),
        ("Reef", "#FFFF8A70", "#FF0F5C5C", "#FFFFB09C", "#FF061C1E", "#FFFFD166"),
        ("Noir", "#FFE5383B", "#FFF1F1F1", "#FFC1121F", "#FF050505", "#FFC1121F"),
        ("Honey", "#FFFFC53D", "#FFFFC53D", "#FF3B2600", "#FF16120A", "#FF8A2B0A"),
        ("Paper", "#FFB4541A", "#FFE4D8C4", "#FF3A342B", "#FFF7F2E9", "#FFB4541A"),
        ("Glacier", "#FF1F6F8B", "#FF1F6F8B", "#FFBFE3EC", "#FFEFF5F7", "#FFD9791C"),
        ("Sakura", "#FFC2476B", "#FFF6C6D2", "#FF7D2643", "#FFFFF5F7", "#FF2A7563"),
        ("Matcha", "#FF5C7F34", "#FFCBDDB0", "#FF2F4A1E", "#FFF5F8EC", "#FFA8441F"),
        ("Lilac", "#FF6B4BC4", "#FFDACDF6", "#FF43288C", "#FFF6F2FD", "#FFB0531A"),
        ("Sunny", "#FFFFD60A", "#FF1D1D1F", "#FFFFD60A", "#FFF4F4F1", "#FFFF9F0A"),
    };

    List<Color> _wallShown = new();
    /// <summary>Odświeża na stronie kolorów wiersze ról automatycznych, gdy wyspa przeliczy paletę.</summary>
    Action? _showRoles;
    /// <summary>Kolory sprzed wybrania gotowego zestawu: powrót do innego źródła je oddaje. Do zamknięcia okna.</summary>
    PaletteSettings? _own;
    /// <summary>Czy „Fine-tune” było otwarte, gdy strona budowała się od nowa.</summary>
    bool _fine;

    Page PalettePage()
    {
        var c = S.Palette;
        var (preview, outline, mark) = PalettePreview();
        var p = new Page("Colors", "Pick a color. The island, desktop widgets and this window follow it right away. Windows follows only if you turn it on below.") { Pinned = preview };

        var custom = new ColorButton(c.Color, alpha: false);
        var ownDot = Dot(c.Color, 36);
        var swatches = new List<RadioButton>();
        var sets = new List<RadioButton>();
        StackPanel? hint = null;
        // Własny kolor akcentu Windows leży osobno, w „Apply to Windows”.
        bool Tuned() => c.Card + c.Highlight + c.Background + c.SecondAccent + c.Clock + c.LogoBackground + c.LogoCard != "" || c.BackgroundLight != 0 || c.BackgroundTint != 0;
        void Automatic()
        {
            c.Card = c.Highlight = c.Background = c.SecondAccent = c.Clock = c.WindowsAccentColor = c.LogoBackground = c.LogoCard = "";
            c.BackgroundLight = c.BackgroundTint = 0;
        }
        bool IsSet(int i) => (c.Source, c.Variant, c.Color, c.Card, c.Highlight, c.Background, c.SecondAccent, c.Clock + c.WindowsAccentColor + c.LogoBackground + c.LogoCard, c.BackgroundLight, c.BackgroundTint)
            == ("custom", "exact", Sets[i].Color, Sets[i].Card, Sets[i].Highlight, Sets[i].Background, Sets[i].SecondAccent, "", 0, 0);
        bool OnSet() => Enumerable.Range(0, Sets.Length).Any(IsSet);
        void Show()
        {
            ownDot.Background = Ui.Brush((OnSet() && _own != null ? _own : c).Color);
            for (int i = 0; i < sets.Count; i++) if (!IsSet(i)) sets[i].IsChecked = false;
            var show = !OnSet() && (Tuned() || c.WindowsAccentColor != "") ? Visibility.Visible : Visibility.Collapsed;
            if (hint!.Visibility == show) return;
            double height = _scroll.ExtentHeight;
            hint.Visibility = show;
            if (_scroll.Content != p.Root) return; // strona dopiero powstaje
            // Pojawia się nad suwakiem, który właśnie jest ciągnięty; bez tego uciekłby spod kursora.
            _scroll.UpdateLayout();
            _scroll.ScrollToVerticalOffset(_scroll.VerticalOffset + _scroll.ExtentHeight - height);
        }
        void Edited() { Show(); Changed(); }
        // Gotowy zestaw ma własne kolory części i zasłoniłby nowy kolor główny, więc przy jego zmianie ustępuje w całości.
        void LeaveSet()
        {
            if (!sets.Any(s => s.IsChecked == true)) return;
            Automatic();
            _showRoles?.Invoke();
        }
        // Przebudowa strony zabiera fokus klawiatury z klikniętego kafla.
        void Again(string tile)
        {
            Changed();
            Rebuild();
            Dispatcher.BeginInvoke(() => _shown.Entries().FirstOrDefault(e => e.Title == Loc.T(tile))?.Element.Focus(), DispatcherPriority.Input);
        }
        void Pick(Color color)
        {
            LeaveSet();
            c.Source = "custom";
            c.Color = Ui.Hex(color);
            custom.Set(color);
            Edited();
        }
        RadioButton Swatch(string name, Color color, bool on)
        {
            var b = new RadioButton { GroupName = "color", Background = Ui.Brush(color), IsChecked = on, ToolTip = Loc.T(name) };
            System.Windows.Automation.AutomationProperties.SetName(b, Loc.T(name));
            b.SetResourceReference(StyleProperty, "M3.Swatch");
            b.Checked += (_, _) => Pick(color);
            swatches.Add(b);
            return b;
        }
        bool taken = c.Source != "custom";
        // Zaznaczona jest najwyżej jedna próbka, nawet gdy kolor powtarza się w obu rzędach.
        bool Is(Color v)
        {
            bool hit = !taken && (v.R, v.G, v.B) == (Ui.Col(c.Color).R, Ui.Col(c.Color).G, Ui.Col(c.Color).B);
            taken |= hit;
            return hit;
        }

        p.Section("Where the color comes from");
        _wallShown = M3.Wallpaper;
        var parts = new Dictionary<string, StackPanel>();
        string view = "";
        var sources = new Dictionary<string, RadioButton>();
        // Sam widok: źródło zmienia dopiero kliknięcie kafla, bo wyszukiwarka też tu trafia.
        void View(string id)
        {
            view = id;
            sources[id].IsChecked = true;
            foreach (var (key, part) in parts) part.Visibility = key == id ? Visibility.Visible : Visibility.Collapsed;
        }
        void Source(string id)
        {
            if (view == id) return;
            View(id);
            if (id == "sets") return; // nic się nie zmienia, dopóki nie wybierze zestawu
            if (OnSet() && _own != null)
            {
                // Przełączniki Windows mogły się zmienić już przy zestawie.
                (_own.WindowsAccent, _own.WindowBorders) = (c.WindowsAccent, c.WindowBorders);
                S.Palette = c = _own;
            }
            else LeaveSet();
            c.Source = id;
            Again(id == "custom" ? "Your own color" : "Wallpaper");
        }
        p.Add(SourceTiles(ownDot, _wallShown, sources, Source));
        // Kafel mogła zaznaczyć sama wyszukiwarka; kliknięty zmienia źródło także wtedy.
        foreach (var (id, tile) in sources) tile.Click += (_, _) => { if (id != "sets" && (c.Source != id || OnSet())) { view = ""; Source(id); } };
        parts["wallpaper"] = p.Group(() => p.Note("The colors change together with the wallpaper. To keep one of its shades for good, pick it under “Your own color”."), () => View("wallpaper"));
        parts["custom"] = p.Group(() =>
        {
            if (_wallShown.Count > 0)
            {
                var row = new StackPanel { Orientation = Orientation.Horizontal };
                foreach (var w in _wallShown) row.Children.Add(Swatch(Ui.Hex(w).Remove(1, 2), w, Is(w)));
                p.Row("From your wallpaper", "Stays the same when the wallpaper changes.", row);
            }
            var more = new StackPanel { Orientation = Orientation.Horizontal };
            foreach (var (name, hex) in Presets) more.Children.Add(Swatch(name, Ui.Col(hex), Is(Ui.Col(hex))));
            p.Row("Presets", null, more);
            custom.ColorChanged += v =>
            {
                foreach (var b in swatches) b.IsChecked = false;
                LeaveSet();
                c.Source = "custom";
                c.Color = v;
                Edited();
            };
            p.Row("Any color", "Use the picker or paste a hex code.", custom);
        }, () => View("custom"));
        parts["sets"] = p.Group(() => p.Add(SetTiles(sets, IsSet, i =>
        {
            if (!OnSet()) _own = Store.Clone(c);
            Automatic();
            (_, c.Color, c.Card, c.Highlight, c.Background, c.SecondAccent) = Sets[i];
            (c.Source, c.Variant) = ("custom", "exact");
            Again(Sets[i].Name);
        })), () => View("sets"));
        void Reset() { Automatic(); Changed(); Rebuild(); }
        hint = p.Group(() => p.Row("Some parts have their own colors", "They do not follow the color above.", Fl.Btn("Back to automatic", Reset)), () => { });

        p.Section("Style");
        p.Add(StyleTiles(c, () => { LeaveSet(); Edited(); }));

        _showRoles = null;
        // Wskazany wiersz pokazuje na podglądzie, którą część zmienia; bez myszy ten z fokusem.
        var marked = new List<(FrameworkElement Row, string Role)>();
        void Marks(Grid row, string role)
        {
            marked.Add((row, role));
            void Update() => mark(marked.FirstOrDefault(m => m.Row.IsMouseOver).Role ?? marked.FirstOrDefault(m => m.Row.IsKeyboardFocusWithin).Role);
            row.Background = Brushes.Transparent; // bez tła mysz trafia tylko w napisy
            row.MouseEnter += (_, _) => Update();
            row.MouseLeave += (_, _) => Update();
            row.IsKeyboardFocusWithinChanged += (_, _) => Update();
        }
        Grid Role(string title, string desc, string role, Func<string> get, Action<string> set)
        {
            var button = new ColorButton(get(), alpha: false);
            var auto = Fl.Btn("Use automatic", () => { set(""); _showRoles!(); Edited(); });
            auto.Margin = new Thickness(0, 0, 8, 0);
            void ShowRole()
            {
                bool own = get() != "";
                button.Set(own ? Ui.Col(get()) : M3.Role(role), own ? null : Loc.T("Automatic"));
                auto.Visibility = own ? Visibility.Visible : Visibility.Collapsed;
                System.Windows.Automation.AutomationProperties.SetName(button, Loc.T(title));
            }
            // Wiersza z własnym kolorem nie odświeżamy: zamknęłoby to otwarty próbnik.
            _showRoles += () => { if (get() == "") ShowRole(); };
            button.ColorChanged += v => { set(v); auto.Visibility = Visibility.Visible; Edited(); };
            ShowRole();
            var row = new StackPanel { Orientation = Orientation.Horizontal };
            row.Children.Add(auto);
            row.Children.Add(button);
            var line = p.Row(title, desc, row);
            Marks(line, role);
            return line;
        }
        void Level(string title, string desc, Func<double> get, Action<double> set)
        {
            var slider = p.Slider(title, desc, -100, 100, 5, get, v => { set(v); Edited(); });
            Marks((Grid)((FrameworkElement)slider.Parent).Parent, "surface");
        }

        bool open = _rebuilding ? _fine : Tuned() && !OnSet();
        _fine = open;
        var fold = p.Fold("Fine-tune", "Colors of single parts, the background and the logo.", open, () =>
        {
            p.Section("Parts of the interface");
            Role("Cards", "Song, weather, calendar and everything switched on.", "card", () => c.Card, v => c.Card = v);
            Role("Highlight", "The time, the play button, sliders and today's date.", "bright", () => c.Highlight, v => c.Highlight = v);
            Role("Second accent", "A Claude Code session waiting for you, warnings and the GPU card.", "tertiary", () => c.SecondAccent, v => c.SecondAccent = v);
            Role("Desktop clock", "Automatic picks a color that stands out on the wallpaper.", "clock", () => c.Clock, v => c.Clock = v);
            Role("Background", "The island, bars, side panel and this window.", "surface", () => c.Background, v => c.Background = v);
            Level("Background brightness", "At 0 the background stays as it is.", () => c.BackgroundLight, v => c.BackgroundLight = v);
            Level("Background tint", "Left is neutral gray, right is more colorful.", () => c.BackgroundTint, v => c.BackgroundTint = v);
            p.Action("Back to automatic", "All parts follow your color and style again.", "Reset", Reset);

            p.Section("Logo");
            p.Row("Preview", "Large, and at the size it has in the tray, on a dark and a light taskbar.", LogoPreview());
            Grid? clash = null;
            void ShowClash()
            {
                // Ta sama granica co w palette.rs: poniżej niej wyspa podmienia jeden z kolorów.
                var back = c.LogoBackground != "" ? Ui.Col(c.LogoBackground) : M3.Role("card");
                var front = c.LogoCard != "" ? Ui.Col(c.LogoCard) : M3.Role("onCard");
                var rows = ((Panel)clash!.Parent).Children;
                clash.Visibility = rows[rows.IndexOf(clash) - 1].Visibility = M3.Contrast(back, front) < 3 ? Visibility.Visible : Visibility.Collapsed;
            }
            Role("Logo background", "Automatic uses the color of the cards.", "logoBackground", () => c.LogoBackground, v => { c.LogoBackground = v; ShowClash(); });
            Role("Logo card", "The card with the feather. The other two shades are mixed from this pair.", "logoCard", () => c.LogoCard, v => { c.LogoCard = v; ShowClash(); });
            clash = p.Row("Not enough contrast between the two colors",
                "The feather would disappear, so a light or dark shade replaces the automatic color, or the card when both are your own.", Fl.Glyph("\uE7BA"));
            _showRoles += ShowClash;
            ShowClash();
        });
        fold.Expanded += (_, _) => _fine = true;
        fold.Collapsed += (_, _) => _fine = false;
        View(OnSet() ? "sets" : c.Source);
        Show();

        p.Section("Apply to Windows");
        p.Note("Everything below changes Windows itself, so you will see it in your other apps too.");
        Grid? accent = null;
        void ShowAccent() => (accent!.IsEnabled, accent.Opacity, outline.Visibility) = (c.WindowsAccent, c.WindowsAccent ? 1 : 0.38, c.WindowsAccent ? Visibility.Visible : Visibility.Collapsed);
        p.Toggle("Windows accent", "Buttons, selections and links in Windows and its apps, and the outline in Alt+Tab. Off brings back your previous accent.",
            () => c.WindowsAccent, v => { c.WindowsAccent = v; ShowAccent(); Changed(); });
        accent = Role("Alt+Tab outline and Windows accent",
            "Windows shares this color: it also changes buttons, links, the taskbar and Start. Dark colors look lighter in Alt+Tab.",
            "windowsAccent", () => c.WindowsAccentColor, v => c.WindowsAccentColor = v);
        ShowAccent();
        p.Toggle("Border of the active window", "The other windows get a dimmed border, like in Hyprland.",
            () => c.WindowBorders, v => { c.WindowBorders = v; Changed(); });
        p.Tweak(Tweaks.SystemTweaks.Get("accent-taskbar"));
        p.Tweak(Tweaks.SystemTweaks.Get("accent-titlebars"));
        return p;
    }

    static Border Dot(string color, double size) => new()
    {
        Width = size, Height = size, CornerRadius = new CornerRadius(size / 2), Margin = new Thickness(3, 0, 3, 0), Background = Ui.Brush(color),
        BorderThickness = new Thickness(1), BorderBrush = Ui.Brush("#40808080"),
    };

    /// <summary>Trzy źródła koloru: tapeta, własny kolor albo gotowy zestaw.</summary>
    static UniformGrid SourceTiles(Border ownDot, List<Color> wall, Dictionary<string, RadioButton> tiles, Action<string> pick)
    {
        var grid = new UniformGrid { Rows = 1, Margin = new Thickness(-5, 0, -5, 0) };
        void Tile(string id, string name, string desc, UIElement picture)
        {
            var stage = new Border { Height = 64, CornerRadius = new CornerRadius(14), Child = picture, Margin = new Thickness(0, 0, 0, 12) };
            stage.SetResourceReference(Border.BackgroundProperty, "M3.surface");
            var stack = new StackPanel();
            stack.Children.Add(stage);
            stack.Children.Add(Fl.Text(name, 14, FontWeights.SemiBold));
            stack.Children.Add(Fl.Text(desc, 12, secondary: true, wrap: true));
            var tile = new RadioButton { GroupName = "source", Content = stack, Margin = new Thickness(5, 0, 5, 0) };
            System.Windows.Automation.AutomationProperties.SetName(tile, Loc.T(name));
            System.Windows.Automation.AutomationProperties.SetHelpText(tile, Loc.T(desc));
            tile.SetResourceReference(StyleProperty, "M3.Tile");
            tile.Checked += (_, _) => pick(id);
            tiles[id] = tile;
            grid.Children.Add(tile);
        }
        StackPanel Row(IEnumerable<UIElement> items)
        {
            var row = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            foreach (var i in items) row.Children.Add(i);
            return row;
        }
        // Bez propozycji z tapety (wyspa jeszcze nie działała) sama ikona obrazu.
        Tile("wallpaper", "Wallpaper", "Changes together with your wallpaper", wall.Count > 0 ? Row(wall.Take(4).Select(w => Dot(Ui.Hex(w), 26))) : Row(new[] { Fl.Glyph("\uE91B", 26) }));
        Tile("custom", "Your own color", "One color, the rest is matched to it", Row(new[] { ownDot }));
        Tile("sets", "Ready-made set", "Colors that already go together", Row(new[] { "Ember", "Midnight", "Sakura", "Matcha" }.Select(name =>
        {
            var s = Sets.First(x => x.Name == name);
            var card = new Border { Width = 18, Height = 9, CornerRadius = new CornerRadius(4.5), Background = Ui.Brush(s.Card), VerticalAlignment = VerticalAlignment.Center };
            return new Border { Width = 32, Height = 32, CornerRadius = new CornerRadius(9), Margin = new Thickness(3, 0, 3, 0), Background = Ui.Brush(s.Background), BorderThickness = new Thickness(1), BorderBrush = Ui.Brush("#40808080"), Child = card };
        })));
        return grid;
    }

    /// <summary>Style palety z podglądem policzonym przez wyspę dla bieżącego koloru.</summary>
    static UniformGrid StyleTiles(PaletteSettings c, Action changed)
    {
        var grid = new UniformGrid { Rows = 1, Margin = new Thickness(-5, 0, -5, 0) };
        foreach (var (id, name, desc) in new[]
                 {
                     ("exact", "Exact", "Your color, unchanged"), ("pastel", "Pastel", "Light and soft"),
                     ("mixed", "Mixed", "Adds other hues"), ("gray", "Gray", "No color at all"),
                 })
        {
            Border Shape(string role, double w, double h, UIElement? child = null)
            {
                var b = new Border { Width = w, Height = h, CornerRadius = new CornerRadius(h / 2), Margin = new Thickness(3, 0, 3, 0), Child = child };
                b.SetResourceReference(Border.BackgroundProperty, $"M3.style.{id}.{role}");
                return b;
            }
            var time = new TextBlock { Text = "12:30", FontSize = 12, FontWeight = FontWeights.SemiBold, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            time.SetResourceReference(TextBlock.ForegroundProperty, $"M3.style.{id}.onBright");
            var shapes = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            // Jak na wyspie: karta w kolorze, a na niej jasna godzina.
            var card = Shape("card", 104, 32, Shape("bright", 54, 24, time));
            ((Border)card.Child).HorizontalAlignment = HorizontalAlignment.Right;
            shapes.Children.Add(card);
            var stage = new Border { Height = 56, CornerRadius = new CornerRadius(14), Child = shapes, Margin = new Thickness(0, 0, 0, 12) };
            stage.SetResourceReference(Border.BackgroundProperty, $"M3.style.{id}.surface");
            var stack = new StackPanel();
            stack.Children.Add(stage);
            stack.Children.Add(Fl.Text(name, 14, FontWeights.SemiBold));
            stack.Children.Add(Fl.Text(desc, 12, secondary: true, wrap: true));
            var tile = new RadioButton { GroupName = "style", Content = stack, IsChecked = c.Variant == id, Margin = new Thickness(5, 0, 5, 0) };
            System.Windows.Automation.AutomationProperties.SetName(tile, Loc.T(name));
            tile.SetResourceReference(StyleProperty, "M3.Tile");
            tile.Checked += (_, _) => { c.Variant = id; changed(); };
            grid.Children.Add(tile);
        }
        return grid;
    }

    /// <summary>Kafle zestawów rysowane wprost z ich kolorów: karta z drugim akcentem i godzina, na tle zestawu.</summary>
    static UniformGrid SetTiles(List<RadioButton> tiles, Func<int, bool> isSet, Action<int> pick)
    {
        var grid = new UniformGrid { Columns = 4, Margin = new Thickness(-5, -5, -5, -5) };
        for (int i = 0; i < Sets.Length; i++)
        {
            int index = i;
            var s = Sets[i];
            static Border Shape(string color, double w, double h, UIElement? child = null)
                => new() { Width = w, Height = h, CornerRadius = new CornerRadius(h / 2), Background = Ui.Brush(color), Child = child };
            var time = new TextBlock
            {
                Text = "12:30", FontSize = 12, FontWeight = FontWeights.SemiBold, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center,
                Foreground = M3.IsLight(Ui.Col(s.Highlight)) ? Brushes.Black : Brushes.White,
            };
            var inside = new Grid { Margin = new Thickness(12, 0, 4, 0) };
            inside.Children.Add(new Border { Child = Shape(s.SecondAccent, 16, 8), HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Center });
            inside.Children.Add(new Border { Child = Shape(s.Highlight, 54, 24, time), HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center });
            var stack = new StackPanel();
            stack.Children.Add(new Border { Height = 56, CornerRadius = new CornerRadius(14), Background = Ui.Brush(s.Background), Child = Shape(s.Card, 104, 32, inside), Margin = new Thickness(0, 0, 0, 12) });
            stack.Children.Add(Fl.Text(s.Name, 14, FontWeights.SemiBold));
            var tile = new RadioButton { GroupName = "set", Content = stack, IsChecked = isSet(i), Margin = new Thickness(5) };
            System.Windows.Automation.AutomationProperties.SetName(tile, Loc.T(s.Name));
            tile.SetResourceReference(StyleProperty, "M3.Tile");
            tile.Checked += (_, _) => pick(index);
            tiles.Add(tile);
            grid.Children.Add(tile);
        }
        return grid;
    }

    /// <summary>Duże logo i dwa w prawdziwym rozmiarze ikony zasobnika, na ciemnym i jasnym pasku.</summary>
    static StackPanel LogoPreview()
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal };
        foreach (var bar in new[] { "#FF1B1D21", "#FFF7F8FA" })
            row.Children.Add(new Border
            {
                Width = 48, Height = 48, CornerRadius = new CornerRadius(12), Margin = new Thickness(0, 0, 10, 0), VerticalAlignment = VerticalAlignment.Center,
                Background = Ui.Brush(bar), BorderBrush = Ui.Brush("#40808080"), BorderThickness = new Thickness(1), Child = new Logo(SystemParameters.SmallIconWidth),
            });
        row.Children.Add(new Logo(96) { Margin = new Thickness(10, 0, 0, 0) });
        return row;
    }

    /// <summary>Podgląd na żywo: pasek wyspy i kilka kontrolek. Wszystko na zasobach M3, więc odświeża się samo, gdy wyspa przeliczy paletę.
    /// `Mark` obrysowuje części w kolorze danej roli; null zdejmuje obrys.</summary>
    static (FrameworkElement View, FrameworkElement Outline, Action<string?> Mark) PalettePreview()
    {
        var rings = new List<(string[] Roles, Border Ring)>();
        Border Ring(FrameworkElement inside, double radius, params string[] roles)
        {
            var ring = new Border { Child = inside, BorderThickness = new Thickness(2), Padding = new Thickness(1), CornerRadius = new CornerRadius(radius + 3), BorderBrush = Brushes.Transparent, VerticalAlignment = VerticalAlignment.Center };
            rings.Add((roles, ring));
            return ring;
        }
        Border Chip(string text, string bg, string fg, bool bold = false)
        {
            var t = new TextBlock { Text = text, FontSize = 14, FontWeight = bold ? FontWeights.SemiBold : FontWeights.Normal, VerticalAlignment = VerticalAlignment.Center };
            t.SetResourceReference(TextBlock.ForegroundProperty, fg);
            var b = new Border { CornerRadius = new CornerRadius(15), Padding = new Thickness(14, 5, 14, 6), Child = t };
            b.SetResourceReference(Border.BackgroundProperty, bg);
            return b;
        }
        Border Bar(string role, double width)
        {
            var b = new Border { Height = 6, Width = width, CornerRadius = new CornerRadius(3), HorizontalAlignment = HorizontalAlignment.Left };
            b.SetResourceReference(Border.BackgroundProperty, role);
            return b;
        }
        static StackPanel Row(double gap, params UIElement[] items)
        {
            var row = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center };
            foreach (FrameworkElement i in items)
            {
                if (row.Children.Count > 0) i.Margin = new Thickness(gap, 0, 0, 0);
                row.Children.Add(i);
            }
            return row;
        }
        var media = Chip("♫  " + Loc.T("Now playing"), "M3.card", "M3.onCard");
        var song = media.Child;
        media.Child = null;
        media.Child = Row(7, song, Ring(Bar("M3.tertiaryCard", 14), 3, "tertiary"));
        var pill = new Border
        {
            CornerRadius = new CornerRadius(21), Padding = new Thickness(3), HorizontalAlignment = HorizontalAlignment.Center,
            Child = Row(0, Ring(media, 15, "card"), Ring(Chip(DateTime.Now.ToString("ddd, d MMM", Loc.Culture), "M3.card", "M3.onCard"), 15, "card"),
                Ring(Chip(DateTime.Now.ToString("HH:mm"), "M3.bright", "M3.onBright", bold: true), 15, "bright")),
        };
        pill.SetResourceReference(Border.BackgroundProperty, "M3.surface");

        var progress = new Grid { Width = 120 };
        progress.Children.Add(Bar("M3.surfaceContainerHighest", 120));
        progress.Children.Add(Ring(Bar("M3.brightSurface", 70), 3, "bright"));
        ((FrameworkElement)progress.Children[1]).HorizontalAlignment = HorizontalAlignment.Left;
        var clock = Chip(DateTime.Now.ToString("HH:mm"), "M3.clockBack", "M3.clock", bold: true);
        ((TextBlock)clock.Child).FontSize = 20;
        clock.ToolTip = Loc.T("Desktop clock");
        // Miniatura okna z obrysem jak w Alt+Tab.
        var window = new Border { Width = 40, Height = 28, CornerRadius = new CornerRadius(7), BorderThickness = new Thickness(3) };
        window.SetResourceReference(Border.BorderBrushProperty, "M3.windowsAccent");
        window.SetResourceReference(Border.BackgroundProperty, "M3.surfaceContainerHighest");
        var outline = Ring(window, 7, "windowsAccent");
        var controls = Row(16, Ring(new Logo(28), 7, "logoBackground", "logoCard"), Ring(Chip(Loc.T("Selected"), "M3.card", "M3.onCard"), 15, "card"), progress,
            new ToggleSwitch(true) { IsHitTestVisible = false, Focusable = false }, Ring(clock, 15, "clock"), outline);
        controls.Margin = new Thickness(0, 8, 0, 0);

        var stack = new StackPanel();
        stack.Children.Add(Ring(pill, 21, "surface"));
        ((FrameworkElement)stack.Children[0]).HorizontalAlignment = HorizontalAlignment.Center;
        stack.Children.Add(controls);
        var card = new Border { CornerRadius = new CornerRadius(24), Padding = new Thickness(16, 10, 16, 12), Child = stack, BorderThickness = new Thickness(2), BorderBrush = Brushes.Transparent, Margin = new Thickness(-2, 0, -2, 10) };
        card.SetResourceReference(Border.BackgroundProperty, "M3.surfaceContainerLow");
        rings.Add((new[] { "surface" }, card));
        return (card, outline, role =>
        {
            foreach (var (roles, ring) in rings)
                if (role != null && roles.Contains(role)) ring.SetResourceReference(Border.BorderBrushProperty, "M3.onSurface");
                else ring.BorderBrush = Brushes.Transparent;
        });
    }
}
