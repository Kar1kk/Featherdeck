using System.Windows.Input;
using System.Windows.Threading;

namespace Wyspa.SettingsUi;

/// <summary>Strona „Panels”: skrót i krawędź ekranu dla prawego panelu oraz skrót czatu.</summary>
internal sealed partial class SettingsWindow
{
    /// <summary>Odświeża na stronie informację o zajętych skrótach.</summary>
    Action? _panelStatus;

    Page PanelsPage()
    {
        var p = new Page("Panels", "How the right panel and the chat open.");
        var status = new List<Action<int?>>();
        p.Section("Right panel: system, notifications, calendar");
        ShortcutRow(p, S.Panels.Right, S.Panels.Left, "The chat already uses it.", bit: 2, status);
        EdgeRows(p, S.Panels.Right);
        p.Slider("Wait at the edge", "Longer means fewer accidental openings.", 0, 1000, 50, () => S.Panels.Delay, v => { S.Panels.Delay = v; Changed(); }, " ms");
        p.Note("Opened with the mouse, the panel closes when the cursor leaves it. It stays quiet in games, in full screen and while a mouse button is held.");
        p.Section("Chat shortcut");
        ShortcutRow(p, S.Panels.Left, S.Panels.Right, "The right panel already uses it.", bit: 1, status);
        _panelStatus = () =>
        {
            if (_saveTimer.IsEnabled) return; // wyspa zna jeszcze poprzedni skrót
            int? busy = Store.AskIsland(Store.CmdHotkeysStatus);
            foreach (var show in status) show(busy);
        };
        return p;
    }

    /// <param name="bit">Bit tego skrótu w odpowiedzi wyspy na CmdHotkeysStatus.</param>
    void ShortcutRow(Page p, PanelKey a, PanelKey other, string clash, int bit, List<Action<int?>> status)
    {
        var info = Fl.Text("", 12, wrap: true);
        info.SetResourceReference(TextBlock.ForegroundProperty, "M3.bright");
        info.Margin = new Thickness(0, 4, 0, 0);
        System.Windows.Automation.AutomationProperties.SetLiveSetting(info, System.Windows.Automation.AutomationLiveSetting.Polite);
        void Say(string text)
        {
            info.Text = text;
            info.Visibility = text == "" ? Visibility.Collapsed : Visibility.Visible;
        }
        Say("");
        bool warned = false;
        var remove = Fl.Btn("Remove", () => { });
        var key = new HotkeyButton(a.Key, k => k.ToString() == other.Key ? Loc.T(clash) : null, t => { warned = false; Say(t); });
        void Set(string k)
        {
            a.Key = k;
            remove.IsEnabled = k != "";
            Changed();
        }
        key.Recorded += k => Set(k.ToString());
        remove.IsEnabled = a.Key != "";
        remove.Margin = new Thickness(8, 0, 0, 0);
        remove.Click += (_, _) => { key.Show(""); Say(""); Set(""); };
        var keys = new StackPanel { Orientation = Orientation.Horizontal };
        keys.Children.Add(key);
        keys.Children.Add(remove);
        var row = p.Row("Shortcut", "Click the button and press the keys.", keys);
        ((StackPanel)row.Children[0]).Children.Add(info);

        status.Add(busy =>
        {
            bool taken = busy is { } b && (b & bit) != 0;
            if (key.Recording || !taken && !warned) return;
            warned = taken;
            Say(taken ? Loc.F("{0} is used by another program, so it doesn't work here. Pick a different one.", a.Key) : "");
        });
    }

    void EdgeRows(Page p, PanelAccess a)
    {
        var rows = new List<UIElement>();
        void Enable() => rows.ForEach(r => { r.IsEnabled = a.Edge; r.Opacity = a.Edge ? 1 : 0.38; });
        var main = Screens.Pick("").Bounds;
        bool shared = Screens.All().Any(s => s.Bounds.Left == main.Right && s.Bounds.Top < main.Bottom && s.Bounds.Bottom > main.Top);
        p.Toggle("Open with the mouse",
            shared ? "Stop the cursor just inside the right edge of the main screen. Another screen starts there, so the cursor won't stop by itself."
                   : "Push the cursor against the right edge of the main screen.",
            () => a.Edge, v => { a.Edge = v; Enable(); Changed(); });

        var mini = new EdgePreview(a, (double)main.Width / Math.Max(1, main.Height));
        rows.Add(p.Row("Active part of the edge", "The highlighted strip opens the panel.", mini));
        Slider from = null!, to = null!;
        from = p.Slider("From", "Measured from the top of the screen.", 0, 95, 5, () => a.From, v =>
        {
            a.From = v;
            if (to.Value < v + 5) to.Value = v + 5;
            mini.InvalidateVisual();
            Changed();
        }, "%");
        rows.Add((UIElement)((FrameworkElement)from.Parent).Parent);
        to = p.Slider("To", null, 5, 100, 5, () => a.To, v =>
        {
            a.To = v;
            if (from.Value > v - 5) from.Value = v - 5;
            mini.InvalidateVisual();
            Changed();
        }, "%");
        rows.Add((UIElement)((FrameworkElement)to.Parent).Parent);
        Enable();
    }
}

/// <summary>Miniatura ekranu z wysuniętym panelem i czynnym odcinkiem krawędzi.</summary>
internal sealed class EdgePreview : FrameworkElement
{
    readonly PanelAccess _access;

    public EdgePreview(PanelAccess access, double aspect)
    {
        _access = access;
        Height = 112;
        Width = Math.Clamp(Height * aspect, 80, 270);
    }

    protected override void OnRender(DrawingContext dc)
    {
        Brush B(string role) => (Brush)FindResource("M3." + role);
        double w = ActualWidth, h = ActualHeight;
        dc.PushClip(new RectangleGeometry(new Rect(0, 0, w, h), 12, 12));
        dc.DrawRectangle(B("surface"), null, new Rect(0, 0, w, h));
        dc.DrawRoundedRectangle(B("bright"), null, new Rect(w / 2 - 22, 6, 44, 8), 4, 4);
        const double panel = 40, gap = 11;
        dc.DrawRoundedRectangle(B("surfaceContainerHighest"), null, new Rect(w - gap - panel, 8, panel, h - 16), 8, 8);
        double top = h * _access.From / 100, height = h * (_access.To - _access.From) / 100;
        dc.DrawRectangle(B("bright"), null, new Rect(w - 6, top, 6, height));
        dc.Pop();
    }
}

/// <summary>Przycisk nagrywający skrót. Na czas nagrywania wyspa zwalnia swoje skróty, więc obecny też da się nacisnąć.</summary>
internal sealed class HotkeyButton : Button
{
    readonly Func<Hotkey, string?> _check;
    readonly Action<string> _say;
    readonly DispatcherTimer _limit = new() { Interval = TimeSpan.FromSeconds(10) };
    string _text;

    public event Action<Hotkey>? Recorded;
    public bool Recording { get; private set; }

    /// <param name="check">Dodatkowy powód odrzucenia albo null.</param>
    /// <param name="say">Pokazuje komunikat przy przycisku.</param>
    public HotkeyButton(string text, Func<Hotkey, string?> check, Action<string> say)
    {
        (_text, _check, _say) = (text, check, say);
        SetResourceReference(StyleProperty, typeof(Button)); // styl nie obejmuje sam klas pochodnych
        MinWidth = 170;
        Show(text);
        Click += (_, _) => { if (Recording) Stop(""); else Start(); };
        _limit.Tick += (_, _) => Stop("");
        LostKeyboardFocus += (_, _) => { if (Recording) Stop(Loc.T("Nothing recorded. If you pressed a shortcut, Windows or another program already uses it.")); };
        Unloaded += (_, _) => { if (Recording) Stop(""); };
    }

    public void Show(string text)
    {
        _text = text;
        Content = text == "" ? Loc.T("None") : text;
        System.Windows.Automation.AutomationProperties.SetName(this, Loc.F("Shortcut: {0}", Content));
    }

    void Start()
    {
        Recording = true;
        Store.AskIsland(Store.CmdHotkeysOff);
        Focus();
        Content = Loc.T("Press the keys…");
        _say(Loc.T("Esc cancels."));
        _limit.Start();
    }

    void Stop(string message)
    {
        Recording = false;
        _limit.Stop();
        Store.AskIsland(Store.CmdHotkeysOn);
        Show(_text);
        _say(message);
    }

    static ModifierKeys Held()
    {
        var mods = Keyboard.Modifiers & ~ModifierKeys.Windows;
        return Keyboard.IsKeyDown(Key.LWin) || Keyboard.IsKeyDown(Key.RWin) ? mods | ModifierKeys.Windows : mods;
    }

    protected override void OnPreviewKeyDown(KeyEventArgs e)
    {
        if (!Recording)
        {
            if (e.IsRepeat) e.Handled = true; // klawisz przytrzymany po nagraniu nie zaczyna od nowa
            else base.OnPreviewKeyDown(e);
            return;
        }
        e.Handled = true; // także Alt i Alt+Spacja, które otwierają menu okna
        var key = e.Key switch { Key.System => e.SystemKey, Key.ImeProcessed => e.ImeProcessedKey, Key.DeadCharProcessed => e.DeadCharProcessedKey, _ => e.Key };
        if (e.IsRepeat) return;
        if (key is Key.LeftCtrl or Key.RightCtrl or Key.LeftAlt or Key.RightAlt or Key.LeftShift or Key.RightShift or Key.LWin or Key.RWin)
        {
            Content = Hotkey.ModText(Held()) + "…";
            return;
        }
        Take(new Hotkey(Held(), (uint)KeyInterop.VirtualKeyFromKey(key)), key == Key.Escape);
    }

    protected override void OnPreviewKeyUp(KeyEventArgs e)
    {
        if (!Recording) { base.OnPreviewKeyUp(e); return; }
        e.Handled = true;
        Content = Held() is var mods && mods != 0 ? Hotkey.ModText(mods) + "…" : Loc.T("Press the keys…");
    }

    void Take(Hotkey k, bool escape)
    {
        if (escape && k.Mods == 0) { Stop(""); return; }
        if ((k.Problem ?? _check(k)) is { } problem) { _say(problem); return; }
        if (!k.IsFree()) { _say(Loc.F("{0} is already used by Windows or another program. Try a different one.", k)); return; }
        _text = k.ToString();
        Stop("");
        Recorded?.Invoke(k);
    }
}
