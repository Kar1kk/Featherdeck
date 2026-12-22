using System.Diagnostics;
using System.Windows.Controls.Primitives;
using System.Windows.Threading;
using Wyspa.Tweaks;

namespace Wyspa.SettingsUi;

internal sealed partial class SettingsWindow
{
    DispatcherTimer? _accentTimer;
    WallpaperColors? _wall;

    // ------------------------------------------------------------------ kolory i tryb

    Page ColorsPage()
    {
        var p = new Page("Light & dark mode", "Windows itself. These changes stay even when Featherdeck is closed.");
        p.Section("Tryb");
        p.Tweak(SystemTweaks.Get("apps-theme"));
        p.Tweak(SystemTweaks.Get("system-theme"));
        p.Tweak(SystemTweaks.Get("transparency"));

        if (S.Palette.WindowsAccent) return p; // akcent prowadzi strona Colors
        p.Section("Akcent");
        var accent = SystemTweaks.Get("accent");
        string pending = "";
        p.Color("Kolor akcentu", "Przyciski, przełączniki, zaznaczenia i łącza w całym systemie.", () => Ui.Hex(Accent.Get()), v =>
        {
            // zmiana akcentu przerysowuje cały system – stosujemy ją dopiero, gdy kursor na chwilę się zatrzyma
            pending = v;
            if (_accentTimer == null)
            {
                _accentTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(280) };
                _accentTimer.Tick += (_, _) =>
                {
                    _accentTimer.Stop();
                    if (_accentTimer.Tag is string color) accent.Apply(color);
                };
            }
            _accentTimer.Tag = pending;
            _accentTimer.Stop();
            _accentTimer.Start();
        }, alpha: false);
        return p;
    }

    // ------------------------------------------------------------------ pasek zadań

    /// <summary>Ustawienia, którymi steruje teraz wyspa i które sama odda: zmiana albo przywrócenie zgubiłyby ich pierwotną wartość.</summary>
    bool Held(Tweak t) => t.Id == "taskbar-autohide" && S.Layout.Taskbar != "windows" || t.Id == "accent" && S.Palette.WindowsAccent;

    Page TaskbarPage()
    {
        var p = new Page("Pasek zadań");
        p.Section("Układ i zawartość");
        foreach (var t in SystemTweaks.InGroup(SystemTweaks.Taskbar).Where(t => !Held(t))) p.Tweak(t);
        if (S.Layout.Taskbar != "windows") p.Note("Featherdeck keeps the Windows taskbar hidden while you use the dock or the top bar, so automatic hiding can’t be changed now.");
        return p;
    }

    // ------------------------------------------------------------------ Eksplorator i pulpit

    Page ExplorerPage()
    {
        var p = new Page("Eksplorator i pulpit");
        p.Section("Eksplorator plików");
        foreach (var t in SystemTweaks.InGroup(SystemTweaks.Explorer)) p.Tweak(t);

        p.Section();
        p.Action("Uruchom ponownie Eksploratora", "Potrzebne po zmianie menu kontekstowego. Pasek zadań zniknie na 2–3 sekundy; otwarte okna folderów zostaną zamknięte.",
            "Uruchom ponownie", () =>
            {
                if (MessageBox.Show(Loc.T("Uruchomić ponownie Eksploratora Windows?") + "\n" + Loc.T("Otwarte okna folderów zostaną zamknięte."), "Featherdeck",
                        MessageBoxButton.OKCancel, MessageBoxImage.Question) == MessageBoxResult.OK)
                    Shell.RestartExplorer();
            });
        return p;
    }

    // ------------------------------------------------------------------ efekty

    Page EffectsPage()
    {
        var p = new Page("Efekty i animacje", "Systemowe efekty wizualne. Wyłączenie animacji przyspiesza odczuwalną reakcję interfejsu.");
        p.Section("Animations in Featherdeck");
        var why = Fl.Text("", 12.5, secondary: true, wrap: true);
        why.Margin = new Thickness(16, 12, 16, 0);
        StackPanel more = null!; // wszystko, co działa tylko przy pełnych animacjach
        void Allow()
        {
            more.IsEnabled = Motion.Full;
            more.Opacity = Motion.Full ? 1 : 0.4;
            why.Text = Loc.T(S.Animations == "full" ? "Windows has its animations turned off, so Featherdeck only fades. Turn them on below to pick a style." : "Style, speed and entrance work with Full animations.");
            why.Visibility = Motion.Full ? Visibility.Collapsed : Visibility.Visible;
        }
        p.Add(MotionTiles("animations", S.Animations, null, v => { S.Animations = v; Allow(); },
            ("full", "Full", "Things slide and change shape."), ("reduced", "Reduced", "Things only fade in and out."), ("off", "Off", "Everything changes at once.")));
        p.Add(why);
        // Wygaszane razem, gdy styl nie ma czego zmieniać.
        more = p.Group(() =>
        {
            p.Section("Style");
            var styles = MotionTiles("style", S.AnimationStyle, id => new MotionPreview(id, "grow"), v => S.AnimationStyle = v,
                ("standard", "Standard", "Smooth, with a hint of spring"), ("snappy", "Snappy", "Quick, stops dead"),
                ("bouncy", "Bouncy", "Overshoots and settles back"), ("calm", "Calm", "Slow and soft"));
            p.Add(styles);
            p.Section();
            p.Choice("Speed", "For every style.", new[] { ("Slow", "slow"), ("Normal", "normal"), ("Fast", "fast") }, () => S.AnimationSpeed, v =>
            {
                S.AnimationSpeed = v;
                Changed();
                foreach (var t in styles.Children.OfType<RadioButton>())
                {
                    var show = (MotionPreview)((StackPanel)t.Content).Children[0];
                    show.Draw();
                    if (t.IsChecked == true) show.Play();
                }
            });
            p.Section("How the island and the side panel open");
            p.Add(MotionTiles("entrance", S.AnimationEntrance, id => new MotionPreview(null, id), v => S.AnimationEntrance = v,
                ("grow", "Grow", "The island grows out of its pill, the panel slides in"), ("slide", "Slide", "Both slide in from the screen edge"),
                ("fade", "Fade", "Both appear in place")));
        }, () => { });
        Allow();
        p.Section("Animations and effects in Windows");
        p.Note("With “Control and element animations in windows” turned off, Featherdeck only fades, too.");
        foreach (var t in SystemTweaks.InGroup(SystemTweaks.Effects)) p.Tweak(t, () => Dispatcher.BeginInvoke(Allow, DispatcherPriority.Background)); // Windows musi najpierw ogłosić zmianę
        return p;
    }

    /// <summary>Kafle wyboru; podgląd rusza się raz po najechaniu i po wybraniu.</summary>
    UniformGrid MotionTiles(string group, string current, Func<string, IPreview>? preview, Action<string> set, params (string Id, string Name, string Desc)[] options)
    {
        var grid = new UniformGrid { Rows = 1, Margin = new Thickness(-5, 0, -5, 0) };
        foreach (var (id, name, desc) in options)
        {
            var stack = new StackPanel();
            var show = preview?.Invoke(id);
            if (show != null) stack.Children.Add((UIElement)show);
            stack.Children.Add(Fl.Text(name, 14, FontWeights.SemiBold));
            stack.Children.Add(Fl.Text(desc, 12, secondary: true, wrap: true));
            var tile = new RadioButton { GroupName = group, Content = stack, IsChecked = current == id, Margin = new Thickness(5, 0, 5, 0) };
            System.Windows.Automation.AutomationProperties.SetName(tile, Loc.T(name));
            System.Windows.Automation.AutomationProperties.SetHelpText(tile, Loc.T(desc));
            tile.SetResourceReference(StyleProperty, "M3.Tile");
            tile.Checked += (_, _) => { set(id); Changed(); show?.Play(); };
            tile.MouseEnter += (_, _) => show?.Play();
            grid.Children.Add(tile);
        }
        return grid;
    }

    // ------------------------------------------------------------------ tapeta

    Page WallpaperPage()
    {
        var p = new Page("Tapeta", "Własny obraz albo gradient wygenerowany z czterech kolorów.");
        var tweak = SystemTweaks.Get("wallpaper");
        string path = Wallpaper.CurrentPath();

        p.Section("Bieżąca tapeta");
        p.Action("Obraz", path.Length > 0 ? path : "Jednolity kolor lub pokaz slajdów.", "Wybierz obraz…", () =>
        {
            var dialog = new Microsoft.Win32.OpenFileDialog { Filter = Loc.T("Obrazy") + "|*.jpg;*.jpeg;*.png;*.bmp;*.webp;*.jfif|" + Loc.T("Wszystkie pliki") + "|*.*" };
            if (dialog.ShowDialog(this) != true) return;
            Backup.Remember(tweak.Id, tweak.Read);
            Wallpaper.Set(dialog.FileName, Wallpaper.CurrentStyle());
            Rebuild();
        });
        p.Choice("Dopasowanie", null, Wallpaper.Styles, Wallpaper.CurrentStyle, v =>
        {
            if (Wallpaper.CurrentPath().Length == 0) return;
            Backup.Remember(tweak.Id, tweak.Read);
            Wallpaper.SetStyle(v);
        });

        _wall ??= new WallpaperColors();
        var w = _wall;
        p.Note("Restoring brings back a picture. A slideshow or Windows Spotlight has to be turned on again in the settings of Windows.");
        p.Section("Generator gradientu");
        p.Color("Tło", null, () => w.WallBase, v => w.WallBase = v, alpha: false);
        p.Color("Plama 1 (lewa góra)", null, () => w.Wall1, v => w.Wall1 = v, alpha: false);
        p.Color("Plama 2 (prawa góra)", null, () => w.Wall2, v => w.Wall2 = v, alpha: false);
        p.Color("Plama 3 (dół)", null, () => w.Wall3, v => w.Wall3 = v, alpha: false);
        p.Action("Ready?", "Tapeta powstaje w rozdzielczości głównego monitora i od razu jest ustawiana.", "Wygeneruj i ustaw", () =>
        {
            ApplyGeneratedWallpaper(w, "wlasna");
            Rebuild();
        }, accent: true);
        return p;
    }

    void ApplyGeneratedWallpaper(WallpaperColors preset, string name)
    {
        var tweak = SystemTweaks.Get("wallpaper");
        Cursor = System.Windows.Input.Cursors.Wait;
        try
        {
            Backup.Remember(tweak.Id, tweak.Read);
            string file = Wallpaper.Generate(Ui.Col(preset.WallBase), Ui.Col(preset.Wall1), Ui.Col(preset.Wall2), Ui.Col(preset.Wall3), name);
            Wallpaper.Set(file, "fill");
        }
        catch (Exception ex)
        {
            Log.Write("Tapeta: " + ex);
            MessageBox.Show(Loc.T("Nie udało się wygenerować tapety:") + " " + ex.Message, "Featherdeck", MessageBoxButton.OK, MessageBoxImage.Warning);
        }
        finally { Cursor = null; }
    }

    // ------------------------------------------------------------------ kopia i przywracanie

    Page RestorePage()
    {
        var p = new Page("Kopia i przywracanie", "Przed pierwszą zmianą każdego ustawienia Windows zapisywana jest jego oryginalna wartość. Stąd można ją przywrócić.");
        var changed = SystemTweaks.All.Where(t => Backup.All.ContainsKey(t.Id) && !Held(t)).ToList();

        p.Section("Zmienione ustawienia Windows");
        bool held = SystemTweaks.All.Any(t => Backup.All.ContainsKey(t.Id) && Held(t)) || S.Palette.WindowsAccent;
        if (held) p.Note("Featherdeck is using the Windows accent or taskbar right now. To get the original back, first turn off “Windows accent” on the Colors page or choose the Windows taskbar on the Dock & tray page.");
        if (changed.Count == 0 && !held) p.Note("Nic jeszcze nie zostało zmienione – wszystkie ustawienia Windows mają wartości oryginalne.");
        foreach (var t in changed)
        {
            string original = t.Kind == TweakKind.Special ? Loc.T("zapisana wartość początkowa") : Loc.T("było:") + " " + t.Describe(Backup.All[t.Id]);
            p.Action(t.Title, original, "Przywróć", () =>
            {
                Backup.Restore(t);
                Rebuild();
            });
        }
        if (changed.Count > 1)
        {
            p.Section();
            p.Action("Przywróć wszystkie ustawienia Windows", "Cofa każdą zmianę z listy powyżej.", "Przywróć wszystko", () =>
            {
                foreach (var t in changed) Backup.Restore(t);
                Rebuild();
            }, accent: true);
        }

        p.Section("Ustawienia wyspy");
        p.Action("Reset island settings", "Colors, taskbar mode, panels, chat agents and widgets go back to their defaults. Saved API keys are deleted.", "Reset", () =>
        {
            if (MessageBox.Show(Loc.T("Reset the island settings?"), "Featherdeck", MessageBoxButton.OKCancel, MessageBoxImage.Question) != MessageBoxResult.OK) return;
            foreach (var a in S.Chat.Agents) ChatKeys.Delete(a.Id);
            Motion.S = S = new AppSettings { Language = S.Language };
            Store.Normalize(S);
            Changed();
            Rebuild();
        });
        p.Action("Folder danych", Store.Dir, "Otwórz", () =>
        {
            Directory.CreateDirectory(Store.Dir);
            Process.Start(new ProcessStartInfo(Store.Dir) { UseShellExecute = true });
        });

        p.Section("O programie");
        // Tłumaczenia są zapisane linijkami, więc każda idzie przez słownik osobno.
        p.Note(Loc.F("Featherdeck {0} – pasek informacji u góry ekranu połączony z regulacją wyglądu Windows.", typeof(Store).Assembly.GetName().Version?.ToString(3)) + "\n" +
               Loc.T("Zmiany systemowe są wykonywane przez rejestr bieżącego użytkownika i publiczne interfejsy Windows: bez uprawnień administratora, ") +
               Loc.T("bez sterowników i bez wstrzykiwania kodu do innych procesów. Dzięki temu nic nie psuje się po aktualizacjach systemu, ") +
               Loc.T("ale zakres jest węższy niż w narzędziach modyfikujących kod Eksploratora (np. przebudowa menu Start czy zegara w zasobniku)."));
        return p;
    }
}
