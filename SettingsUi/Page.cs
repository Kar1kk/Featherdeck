using System.Globalization;
using Wyspa.Tweaks;

namespace Wyspa.SettingsUi;

/// <summary>Wiersz, nagłówek albo kafel, który znajduje wyszukiwarka. `Show` odsłania go, gdy siedzi w zwiniętej części strony.</summary>
internal sealed record Entry(string Title, string Desc, string Section, FrameworkElement Element, FrameworkElement? Control, Action[] Show);

/// <summary>
/// Budowniczy strony ustawień: sekcje-karty z wierszami „opis po lewej, kontrolka po prawej".
/// Każdy wiersz jest związany z dokładnie jedną wartością, więc wszystko reguluje się niezależnie.
/// </summary>
internal sealed class Page
{
    public string Title { get; }
    public string Subtitle { get; }
    public StackPanel Root { get; } = new() { Margin = new Thickness(32, 4, 32, 32), MaxWidth = 980 };
    /// <summary>Część strony, która zostaje na ekranie przy przewijaniu.</summary>
    public FrameworkElement? Pinned { get; init; }
    StackPanel? _card;
    StackPanel _into;
    string _section = "";
    readonly List<Entry> _entries = new();
    readonly List<Action> _show = new();

    public Page(string title, string subtitle = "")
    {
        Title = Loc.T(title);
        Subtitle = Loc.T(subtitle);
        _into = Root;
    }

    /// <summary>Wszystko, co da się znaleźć na stronie. Kafle i próbki zgłaszają się nazwą z AutomationProperties.Name.</summary>
    public List<Entry> Entries()
    {
        var all = new List<Entry>();
        foreach (var e in _entries)
        {
            if (e.Title != "") all.Add(e);
            if (e.Control != null) Named(e.Control, e);
        }
        return all;

        void Named(DependencyObject at, Entry row)
        {
            // W zwykłym wierszu szukamy tylko próbek: reszta kontrolek powtarza jego nazwę.
            if (at is FrameworkElement el && (row.Title == "" || el is System.Windows.Controls.Primitives.ToggleButton)
                && System.Windows.Automation.AutomationProperties.GetName(el) is { Length: > 0 } name)
            {
                string help = System.Windows.Automation.AutomationProperties.GetHelpText(el);
                if (name[0] != '#' && name != row.Title) all.Add(row with { Title = name, Desc = help != "" ? help : AllText(el), Element = el });
                return;
            }
            foreach (var child in LogicalTreeHelper.GetChildren(at).OfType<DependencyObject>()) Named(child, row);
        }
        // Bez godziny z miniatur i znaków ikon.
        static string AllText(DependencyObject at) => at is TextBlock t ? t.Text.Any(char.IsLetter) ? t.Text : ""
            : string.Join(" ", LogicalTreeHelper.GetChildren(at).OfType<DependencyObject>().Select(AllText));
    }

    void Remember(string title, string? desc, FrameworkElement element, FrameworkElement? control = null, bool raw = false)
        => _entries.Add(new Entry(raw ? title : Loc.T(title), Loc.T(desc), _section, element, control, _show.ToArray()));

    StackPanel Nest(Action build, Action show)
    {
        var (outer, panel) = (_into, new StackPanel { Margin = new Thickness(0, 10, 0, 0) });
        (_into, _card) = (panel, null);
        _show.Add(show);
        build();
        _show.RemoveAt(_show.Count - 1);
        (_into, _card) = (outer, null);
        return panel;
    }

    /// <summary>Część strony, którą chowa się w całości. `show` pokazuje ją, gdy wyszukiwarka prowadzi do jej wiersza.</summary>
    public StackPanel Group(Action build, Action show)
    {
        var panel = Nest(build, show);
        _into.Children.Add(panel);
        return panel;
    }

    /// <summary>Część strony rozwijana jednym kliknięciem; wyszukiwarka otwiera ją sama.</summary>
    public Expander Fold(string title, string desc, bool open, Action build)
    {
        var texts = Texts(title, desc);
        var fold = new Expander { Header = texts, IsExpanded = open, Margin = new Thickness(0, 26, 0, 0) };
        System.Windows.Automation.AutomationProperties.SetName(fold, Loc.T(title));
        fold.SetResourceReference(FrameworkElement.StyleProperty, "M3.Fold");
        _section = "";
        Remember(title, desc, texts);
        _into.Children.Add(fold);
        fold.Content = Nest(build, () => fold.IsExpanded = true);
        return fold;
    }

    static StackPanel Texts(string title, string? desc)
    {
        var texts = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        texts.Children.Add(Fl.Text(title, 14, wrap: true));
        if (!string.IsNullOrEmpty(desc))
        {
            var d = Fl.Text(desc, 12, secondary: true, wrap: true);
            d.Margin = new Thickness(0, 2, 0, 0);
            texts.Children.Add(d);
        }
        return texts;
    }

    public void Section(string? header = null)
    {
        if (header != null)
        {
            var text = Fl.Text(header, 14, FontWeights.SemiBold);
            text.SetResourceReference(TextBlock.ForegroundProperty, "M3.brightSurface");
            text.Margin = new Thickness(16, _into.Children.Count == 0 ? 4 : 26, 0, 10);
            text.HorizontalAlignment = HorizontalAlignment.Left;
            _into.Children.Add(text);
            _section = "";
            Remember(header, null, text);
            _section = text.Text;
        }
        else if (_into.Children.Count > 0) _into.Children.Add(new Border { Height = 14 });
        _card = new StackPanel();
        _into.Children.Add(Fl.Card(new Border { Child = _card }));
    }

    public void Add(FrameworkElement element)
    {
        // Sekcja z własną treścią zamiast wierszy: pusta karta spod nagłówka jest zbędna.
        if (_card is { Children.Count: 0 }) _into.Children.RemoveAt(_into.Children.Count - 1);
        _card = null;
        _into.Children.Add(element);
        Remember("", null, element, element);
    }

    /// <param name="raw">Nazwa od użytkownika albo programu (agent, aplikacja): bez tłumaczenia.</param>
    public Grid Row(string title, string? desc, FrameworkElement? control, bool raw = false)
    {
        if (_card == null) Section();
        if (_card!.Children.Count > 0) _card.Children.Add(Fl.Divider());

        var grid = new Grid { Margin = new Thickness(20, 13, 20, 13), MinHeight = 34 };
        grid.ColumnDefinitions.Add(new ColumnDefinition());
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        var texts = Texts(title, desc);
        if (raw) ((TextBlock)texts.Children[0]).Text = title;
        grid.Children.Add(texts);
        if (control != null)
        {
            string name = ((TextBlock)texts.Children[0]).Text; // dla czytników ekranu
            if (control is ToggleSwitch or ComboBox) System.Windows.Automation.AutomationProperties.SetName(control, name);
            else if (control is ColorButton) System.Windows.Automation.AutomationProperties.SetHelpText(control, name);
            control.VerticalAlignment = VerticalAlignment.Center;
            control.Margin = new Thickness(18, 0, 0, 0);
            Grid.SetColumn(control, 1);
            grid.Children.Add(control);
        }
        _card.Children.Add(grid);
        Remember(title, desc, grid, control, raw);
        return grid;
    }

    public void Note(string text)
    {
        if (_card == null) Section();
        if (_card!.Children.Count > 0) _card.Children.Add(Fl.Divider());
        var t = Fl.Text(text, 12.5, secondary: true, wrap: true);
        t.Margin = new Thickness(20, 13, 20, 13);
        _card.Children.Add(t);
    }

    public ToggleSwitch Toggle(string title, string? desc, Func<bool> get, Action<bool> set)
    {
        var toggle = new ToggleSwitch(get());
        toggle.Toggled += set;
        Row(title, desc, toggle);
        return toggle;
    }

    public Slider Slider(string title, string? desc, double min, double max, double step, Func<double> get, Action<double> set, string unit = "")
    {
        string suffix = Loc.T(unit);
        string Format(double v) => v.ToString(step < 1 ? "0.#" : "0", CultureInfo.CurrentCulture) + suffix;
        var slider = new System.Windows.Controls.Slider
        {
            Minimum = min, Maximum = max, Width = 210, TickFrequency = step, IsSnapToTickEnabled = true,
            SmallChange = step, LargeChange = step * 5, Value = Math.Clamp(get(), min, max), VerticalAlignment = VerticalAlignment.Center,
        };
        var value = Fl.Text(Format(slider.Value), 13, secondary: true);
        value.Width = 64;
        value.TextAlignment = TextAlignment.Right;
        value.VerticalAlignment = VerticalAlignment.Center;
        value.Margin = new Thickness(0, 0, 12, 0);
        System.Windows.Automation.AutomationProperties.SetName(slider, Loc.T(title));
        slider.ValueChanged += (_, e) =>
        {
            value.Text = Format(e.NewValue);
            set(e.NewValue);
        };
        var panel = new StackPanel { Orientation = Orientation.Horizontal };
        panel.Children.Add(value);
        panel.Children.Add(slider);
        Row(title, desc, panel);
        return slider;
    }

    public ComboBox Choice(string title, string? desc, IEnumerable<(string Label, string Value)> options, Func<string> get, Action<string> set, double width = 230)
    {
        var combo = new ComboBox { Width = width };
        string current = get();
        foreach (var (label, value) in options)
        {
            var item = new ComboBoxItem { Content = Loc.T(label), Tag = value };
            combo.Items.Add(item);
            if (value == current) combo.SelectedItem = item;
        }
        combo.SelectionChanged += (_, _) =>
        {
            if (combo.SelectedItem is ComboBoxItem { Tag: string v }) set(v);
        };
        Row(title, desc, combo);
        return combo;
    }

    public void Color(string title, string? desc, Func<string> get, Action<string> set, bool alpha = true)
    {
        var button = new ColorButton(get(), alpha);
        button.ColorChanged += set;
        Row(title, desc, button);
    }

    public Button Action(string title, string? desc, string buttonText, Action onClick, bool accent = false)
    {
        var button = Fl.Btn(buttonText, onClick, accent);
        Row(title, desc, button);
        return button;
    }

    /// <summary>Wiersz dla poprawki systemowej – kontrolka dobierana do jej rodzaju.</summary>
    public void Tweak(Tweak t, Action? changed = null)
    {
        string desc = t.NeedsExplorer ? (Loc.T(t.Desc) + " " + Loc.T("Wymaga ponownego uruchomienia Eksploratora.")).Trim() : t.Desc;
        Action back = () => { }; // kontrolka znów pokazuje to, co jest w Windows
        bool reverting = false;
        void Apply(string value)
        {
            if (reverting) return;
            if (!t.Apply(value))
            {
                reverting = true;
                back();
                reverting = false;
                MessageBox.Show(Loc.F("Windows odrzucił zmianę ustawienia „{0}”.", Loc.T(t.Title)), "Featherdeck", MessageBoxButton.OK, MessageBoxImage.Information);
            }
            changed?.Invoke();
        }

        switch (t.Kind)
        {
            case TweakKind.Toggle:
                var toggle = Toggle(t.Title, desc, () => t.Current() == "1", v => Apply(v ? "1" : "0"));
                back = () => toggle.IsOn = t.Current() == "1";
                break;
            case TweakKind.Choice:
                var combo = Choice(t.Title, desc, t.Options, t.Current, Apply);
                back = () => combo.SelectedItem = combo.Items.OfType<ComboBoxItem>().FirstOrDefault(i => (string)i.Tag == t.Current());
                break;
            case TweakKind.Slider:
                double Now() => double.TryParse(t.Current(), NumberStyles.Any, CultureInfo.InvariantCulture, out double v) ? v : t.Min;
                var slider = Slider(t.Title, desc, t.Min, t.Max, t.Step, Now,
                    v => Apply(((int)Math.Round(v)).ToString(CultureInfo.InvariantCulture)), t.Unit);
                back = () => slider.Value = Now();
                break;
        }
        // Sklejony opis nie ma polskiego odpowiednika w słowniku, a sam opis poprawki go ma.
        if (t.NeedsExplorer) _entries[^1] = _entries[^1] with { Desc = Loc.T(t.Desc) };
    }
}
