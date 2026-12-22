using System.Globalization;
using System.Text;
using System.Windows.Documents;
using System.Windows.Input;
using System.Windows.Threading;

namespace Wyspa.SettingsUi;

/// <summary>Pozycja wyszukiwarki. Name, Place i About to teksty do porównań: w obu językach, bez wielkich liter i ogonków.</summary>
internal sealed record Hit(string Page, string Title, string Section, string Where, string Name, string Place, string About)
{
    public static Hit From(string id, string page, Entry e)
    {
        string where = string.Join(" › ", new[] { page, e.Section }.Where(x => x != ""));
        return new(id, e.Title, e.Section, where, Both(e.Title), Both(page) + Both(e.Section), Both(e.Desc));
        static string Both(string text) => Plain(text + " " + Loc.Other(text));
    }

    /// <summary>Same małe litery i cyfry; każde słowo ma spację przed sobą, więc „ słowo” trafia tylko w początek słowa.</summary>
    public static string Plain(string text)
    {
        var words = new StringBuilder(" ");
        foreach (char c in text.ToLowerInvariant().Replace('ł', 'l').Normalize(NormalizationForm.FormD))
            if (char.IsLetterOrDigit(c)) words.Append(c);
            else if (CharUnicodeInfo.GetUnicodeCategory(c) != UnicodeCategory.NonSpacingMark && words[^1] != ' ') words.Append(' ');
        return words.ToString();
    }

    /// <summary>Im mniej, tym trafniej; null = nie pasuje. Każde słowo musi się znaleźć, w dowolnej kolejności.</summary>
    public int? Rank(string[] words)
    {
        int worst = 0;
        bool own = false; // sama nazwa strony lub sekcji wyciągałaby wszystkie jej wiersze
        foreach (string w in words)
        {
            int rank = Name.Contains(" " + w) ? 0 : w.Length > 2 && Name.Contains(w) ? 1 : Place.Contains(" " + w) ? 2 : About.Contains(" " + w) ? 3 : 4;
            if (rank == 4) return null;
            own |= rank != 2;
            worst = Math.Max(worst, rank);
        }
        return own ? worst : null;
    }

    public static List<Hit> Find(IEnumerable<Hit> all, string query)
    {
        string plain = Plain(query).TrimEnd();
        string[] words = plain.Split(' ', StringSplitOptions.RemoveEmptyEntries);
        if (words.Length == 0) return new();
        return all.Select(h => (Hit: h, Rank: h.Rank(words))).Where(x => x.Rank != null)
            .OrderBy(x => x.Rank).ThenByDescending(x => x.Hit.Name.StartsWith(plain)).ThenByDescending(x => x.Hit.Where == "Page").Select(x => x.Hit).ToList();
    }
}

/// <summary>Wyszukiwarka ustawień nad menu. Spis bierze się z tego, co strony naprawdę budują, więc nowy wiersz trafia do niego sam.</summary>
internal sealed partial class SettingsWindow
{
    TextBox _search = new() { Tag = Loc.T("Search settings"), MaxLength = 100 };
    ListBox _hits = new() { Focusable = false, BorderThickness = new Thickness(0), Background = Brushes.Transparent, Padding = new Thickness(8, 0, 8, 0), Visibility = Visibility.Collapsed };
    TextBlock _noHits = Fl.Text("No settings found. Try a different word.", 13, secondary: true, wrap: true);
    List<Hit> _index = new();
    bool _indexing;
    /// <summary>Budowanie spisu: razem i najdłuższa pojedyncza strona, bo tyle najwyżej czeka naciśnięty klawisz.</summary>
    (double Total, double Longest) _indexMs;

    FrameworkElement SearchBox(Grid menu)
    {
        var box = new Grid { Margin = new Thickness(12, 0, 12, 4) };
        _search.SetResourceReference(StyleProperty, "M3.Search");
        System.Windows.Automation.AutomationProperties.SetName(_search, Loc.T("Search settings"));
        var key = Fl.Text("Ctrl+F", 11, secondary: true);
        var clear = Fl.Glyph("\uE711", 12);
        clear.ToolTip = Loc.T("Clear (Esc)");
        clear.Cursor = Cursors.Hand;
        clear.Padding = new Thickness(8);
        clear.Background = Brushes.Transparent;
        clear.MouseLeftButtonDown += (_, e) => { _search.Clear(); _search.Focus(); e.Handled = true; };
        foreach (var t in new[] { key, clear })
        {
            t.HorizontalAlignment = HorizontalAlignment.Right;
            t.VerticalAlignment = VerticalAlignment.Center;
        }
        key.Margin = new Thickness(0, 0, 14, 0);
        key.IsHitTestVisible = false;
        clear.Margin = new Thickness(0, 0, 6, 0);
        clear.Visibility = Visibility.Collapsed;
        box.Children.Add(_search);
        box.Children.Add(key);
        box.Children.Add(clear);

        _hits.SetResourceReference(ItemsControl.ItemContainerStyleProperty, "M3.NavItem");
        ScrollViewer.SetHorizontalScrollBarVisibility(_hits, ScrollBarVisibility.Disabled);
        System.Windows.Automation.AutomationProperties.SetName(_hits, Loc.T("Search results"));
        _noHits.Margin = new Thickness(20, 12, 20, 0);
        _noHits.Visibility = Visibility.Collapsed;
        menu.Children.Add(_hits);
        menu.Children.Add(_noHits);

        _search.GotKeyboardFocus += async (_, _) => await RefreshIndex();
        _search.TextChanged += (_, _) =>
        {
            bool empty = _search.Text == "";
            key.Visibility = empty ? Visibility.Visible : Visibility.Collapsed;
            clear.Visibility = empty ? Visibility.Collapsed : Visibility.Visible;
            _hits.SelectedItem = null; // przy nowym słowie od najlepszego wyniku
            ShowHits();
        };
        _search.PreviewKeyDown += (_, e) =>
        {
            switch (e.Key)
            {
                case Key.Escape: _search.Clear(); break;
                case Key.Enter: Open(_hits.SelectedItem); break;
                case Key.Down or Key.Up when _hits.Items.Count > 0:
                    _hits.SelectedIndex = Math.Clamp(_hits.SelectedIndex + (e.Key == Key.Down ? 1 : -1), 0, _hits.Items.Count - 1);
                    _hits.ScrollIntoView(_hits.SelectedItem);
                    break;
                default: return;
            }
            e.Handled = true;
        };
        return box;
    }

    /// <summary>Buduje strony jedną po drugiej w przerwach między klawiszami. Przy każdym wejściu w pole od nowa, bo część wierszy zależy od ustawień.</summary>
    async Task RefreshIndex()
    {
        if (_indexing) return;
        _indexing = true;
        var probe = new SettingsWindow(Store.Clone(S));
        var index = new List<Hit>();
        var (total, longest) = (0.0, 0.0);
        foreach (string id in _nav.Items.OfType<ListBoxItem>().Select(i => i.Tag).OfType<string>())
        {
            await Dispatcher.Yield(DispatcherPriority.Background);
            var watch = System.Diagnostics.Stopwatch.StartNew();
            try
            {
                var page = probe.Build(id);
                index.Add(Hit.From(id, "", new Entry(page.Title, page.Subtitle, "", page.Root, null, Array.Empty<Action>())) with { Where = "Page" });
                index.AddRange(page.Entries().Select(e => Hit.From(id, page.Title, e)));
            }
            catch (Exception ex) { Log.Write($"Wyszukiwarka, strona {id}: {ex}"); }
            total += watch.Elapsed.TotalMilliseconds;
            longest = Math.Max(longest, watch.Elapsed.TotalMilliseconds);
        }
        probe.Close(); // niezamknięte trzymałoby program po zamknięciu właściwego okna
        (_index, _indexMs, _indexing) = (index, (total, longest), false);
        ShowHits();
    }

    void ShowHits()
    {
        bool searching = _search.Text.Trim() != "";
        var hits = Hit.Find(_index, _search.Text);
        var chosen = (_hits.SelectedItem as ListBoxItem)?.Tag;
        _hits.Items.Clear();
        foreach (var hit in hits)
        {
            var texts = new StackPanel();
            var title = Fl.Text("", 14, wrap: true);
            title.Text = hit.Title; // już w bieżącym języku, a bywa nazwą agenta lub programu
            texts.Children.Add(title);
            var where = Fl.Text(Loc.T(hit.Where), 11.5, wrap: true);
            where.Opacity = 0.8;
            texts.Children.Add(where);
            // Fokus zostaje w polu, więc strzałki i Enter działają także po kliknięciu wyniku.
            var item = new ListBoxItem { Tag = hit, Content = texts, Focusable = false, Padding = new Thickness(14, 8, 14, 9), Margin = new Thickness(0, 1, 0, 1), IsSelected = hit.Equals(chosen) };
            System.Windows.Automation.AutomationProperties.SetName(item, $"{hit.Title}, {Loc.T(hit.Where)}");
            foreach (TextBlock t in texts.Children) t.SetBinding(TextBlock.ForegroundProperty, new System.Windows.Data.Binding(nameof(Foreground)) { Source = item });
            item.MouseLeftButtonUp += (_, _) => { _hits.SelectedItem = item; Open(item); };
            _hits.Items.Add(item);
        }
        if (_hits.SelectedItem == null) _hits.SelectedIndex = 0;
        _nav.Visibility = searching ? Visibility.Collapsed : Visibility.Visible;
        _hits.Visibility = searching ? Visibility.Visible : Visibility.Collapsed;
        _noHits.Visibility = searching && hits.Count == 0 && _index.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
    }

    /// <summary>Otwiera stronę wyniku, odsłania wiersz, przewija do niego i na chwilę go obrysowuje. Zwraca wskazany element.</summary>
    FrameworkElement? Open(object? item)
    {
        if (item is not ListBoxItem { Tag: Hit hit }) return null;
        _nav.SelectedItem = _nav.Items.OfType<ListBoxItem>().First(i => i.Tag as string == hit.Page);
        var all = _shown.Entries();
        int at = all.FindIndex(e => e.Title == hit.Title && e.Section == hit.Section);
        if (at >= 0) foreach (var show in all[at].Show) show();
        _scroll.UpdateLayout();
        // Wiersz może być akurat schowany (np. ostrzeżenie); wtedy wskazujemy najbliższy widoczny przed nim.
        while (at >= 0 && !all[at].Element.IsVisible) at--;
        if (at < 0) { _scroll.ScrollToTop(); return null; }
        var target = all[at].Element;
        _shown.Root.RenderTransform = Transform.Identity; // ramka nie idzie za wjeżdżającą stroną, więc ta od razu stoi na miejscu
        _scroll.ScrollToVerticalOffset(target.TranslatePoint(new Point(), _shown.Root).Y - _scroll.ViewportHeight / 3);
        _scroll.UpdateLayout();
        if (AdornerLayer.GetAdornerLayer(target) is { } layer)
        {
            var ring = new Ring(target);
            layer.Add(ring);
            Motion.Flash(ring, () => layer.Remove(ring));
        }
        return target;
    }

    /// <summary>Obrys znalezionego wiersza, nagłówka albo kafla.</summary>
    sealed class Ring : Adorner
    {
        public Ring(FrameworkElement el) : base(el) => IsHitTestVisible = false;

        protected override void OnRender(DrawingContext dc)
        {
            var area = new Rect(AdornedElement.RenderSize);
            if (AdornedElement is not System.Windows.Controls.Primitives.ToggleButton) area.Inflate(12, 6);
            var line = (Brush)FindResource("M3.brightSurface");
            dc.PushOpacity(0.14);
            dc.DrawRoundedRectangle(line, null, area, 18, 18);
            dc.Pop();
            dc.DrawRoundedRectangle(null, new Pen(line, 2), area, 18, 18);
        }
    }
}
