using System.Windows.Automation;
using System.Windows.Controls.Primitives;
using System.Windows.Input;

namespace Wyspa.SettingsUi;

/// <summary>Strona „Chat”: agenci AI czatu na wyspie.</summary>
internal sealed partial class SettingsWindow
{
    static readonly (string Label, ChatAgent Agent)[] AgentPresets =
    {
        ("Ollama (on this PC)", new() { Name = "Ollama", Kind = "ollama" }),
        ("Claude Code", new() { Name = "Claude", Kind = "claude", Model = "haiku" }),
        ("OpenAI", new() { Name = "OpenAI", Kind = "openai", Url = "https://api.openai.com/v1" }),
        ("OpenRouter", new() { Name = "OpenRouter", Kind = "openai", Url = "https://openrouter.ai/api/v1" }),
        ("Google Gemini", new() { Name = "Gemini", Kind = "openai", Url = "https://generativelanguage.googleapis.com/v1beta/openai" }),
        ("LM Studio (on this PC)", new() { Name = "LM Studio", Kind = "openai", Url = "http://127.0.0.1:1234/v1" }),
        ("Other OpenAI-compatible server", new() { Name = "My server", Kind = "openai" }),
    };

    /// <summary>Agent otwarty do edycji.</summary>
    string _agent = "";

    Page ChatPage()
    {
        var p = new Page("Chat", "AI agents in the island's chat. Each one has its own conversation, kept only until Featherdeck closes.");
        var list = S.Chat.Agents;
        var open = list.FirstOrDefault(a => a.Id == _agent) ?? list[0];
        void Edited() { Changed(); Rebuild(); }

        p.Section("Agents");
        Action described = () => { };
        foreach (var a in list)
        {
            int at = list.IndexOf(a);
            var buttons = new StackPanel { Orientation = Orientation.Horizontal };
            void Add(string text, string about, bool on, Action click)
            {
                var b = Fl.Btn(text, click);
                (b.IsEnabled, b.MinWidth, b.Margin) = (on, 0, new Thickness(6, 0, 0, 0));
                AutomationProperties.SetName(b, about);
                if (text.Length == 1) (b.FontFamily, b.ToolTip) = (Ui.IconFont, about);
                buttons.Children.Add(b);
            }
            void Move(int by) { list.RemoveAt(at); list.Insert(at + by, a); Edited(); }
            Add("\uE70E", Loc.F("Move {0} up", a.Name), at > 0, () => Move(-1));
            Add("\uE70D", Loc.F("Move {0} down", a.Name), at < list.Count - 1, () => Move(1));
            Add("Edit", Loc.F("Edit {0}", a.Name), a != open, () => { _agent = a.Id; Rebuild(); });
            Add("Remove", Loc.F("Remove {0}", a.Name), list.Count > 1, () =>
            {
                if (MessageBox.Show(this, Loc.F("Remove {0}? Its conversation and saved API key are deleted too.", a.Name), "Featherdeck", MessageBoxButton.OKCancel, MessageBoxImage.Question) != MessageBoxResult.OK) return;
                list.Remove(a);
                ChatKeys.Delete(a.Id);
                Edited();
            });
            var row = p.Row(a.Name, About(a), buttons, raw: true);
            if (a == open) described = () => (Line(row, 0).Text, Line(row, 1).Text) = (a.Name, About(a));
        }

        var add = Fl.Btn("Add…", () => { });
        add.Click += (_, _) =>
        {
            var menu = new ContextMenu { PlacementTarget = add, Placement = PlacementMode.Bottom };
            foreach (var (label, preset) in AgentPresets)
            {
                var item = new MenuItem { Header = Loc.T(label) };
                item.Click += (_, _) =>
                {
                    var a = Store.Clone(preset);
                    a.Name = Loc.T(a.Name);
                    a.Id = Guid.NewGuid().ToString("N")[..12]; // nigdy drugi raz ten sam, bo po nim zapisany jest klucz API
                    list.Add(a);
                    _agent = a.Id;
                    Edited();
                };
                menu.Items.Add(item);
            }
            menu.IsOpen = true;
        };
        p.Row("Add an agent", "A model in Ollama, Claude Code, or any OpenAI-compatible service with your own API key.", add);

        EditAgent(p, open, () => { described(); Changed(700); });
        return p;
    }

    static string About(ChatAgent a) => $"{(a.Kind == "openai" ? Loc.T("OpenAI-compatible") : ChatAgents.Label(a.Kind))} · {(a.Model == "" ? Loc.T("no model yet") : a.Model)}. {ChatAgents.About(a)}";

    /// <summary>Napis wiersza: 0 = nazwa, 1 = opis. Zmieniany w miejscu, bo przebudowa strony zabrałaby kursor z pola.</summary>
    static TextBlock Line(Grid row, int i) => (TextBlock)((StackPanel)row.Children[0]).Children[i];

    void EditAgent(Page p, ChatAgent a, Action edited)
    {
        p.Section("Selected agent");
        TextBox Field(string title, string desc, Func<string> get, Action<string> set, int max, out Grid row)
        {
            var box = new TextBox { Text = get(), Width = 330, MaxLength = max };
            AutomationProperties.SetName(box, Loc.T(title));
            box.TextChanged += (_, _) => { set(box.Text); edited(); };
            row = p.Row(title, desc, box);
            return box;
        }

        Field("Name", "Shown on the button in the chat.", () => a.Name, v => a.Name = v, 40, out _);

        Grid? keyRow = null;
        var key = new PasswordBox { Width = 190, MaxLength = 1000 };
        Button forget = null!;
        forget = Fl.Btn("Remove key", () => { ChatKeys.Delete(a.Id); ShowKey(); });
        void ShowKey()
        {
            if (keyRow == null) return;
            var s = ChatAgents.Server(a.Url, out _);
            bool has = s != null && ChatKeys.Read(a.Id, s.Origin) != null;
            Line(keyRow, 1).Text = has ? Loc.F("Saved in Windows Credential Manager, only for {0}.", s!.Uri.Host) : Loc.T("No key saved for this address. Servers on this PC usually don't need one.");
            forget.Visibility = has ? Visibility.Visible : Visibility.Collapsed;
        }
        void SaveKey()
        {
            string text = key.Password.Trim();
            if (text == "") return;
            if (ChatAgents.Server(a.Url, out string error) is not { } s) { Line(keyRow!, 1).Text = error; return; }
            bool ok = ChatKeys.Save(a.Id, s.Origin, text);
            if (ok) key.Clear();
            ShowKey();
            if (!ok) Line(keyRow!, 1).Text = Loc.T("This doesn't look like an API key. Copy it again, without spaces.");
        }
        if (a.Kind == "openai")
        {
            const string hint = "The part before /chat/completions.";
            string Hint(string url) => ChatAgents.Server(url, out string error) == null ? error : Loc.T(hint);
            Grid? urlRow = null;
            Field("Server address", Hint(a.Url), () => a.Url, v => { a.Url = ChatAgents.Address(v); Line(urlRow!, 1).Text = Hint(v); ShowKey(); }, 500, out urlRow);

            var save = Fl.Btn("Save key", SaveKey);
            save.Margin = forget.Margin = new Thickness(8, 0, 0, 0);
            AutomationProperties.SetName(key, Loc.T("API key"));
            key.KeyDown += (_, e) => { if (e.Key == Key.Enter) SaveKey(); };
            var row = new StackPanel { Orientation = Orientation.Horizontal };
            foreach (FrameworkElement el in new FrameworkElement[] { key, save, forget }) row.Children.Add(el);
            keyRow = p.Row("API key", "…", row);
            ShowKey();
        }

        var model = new ComboBox { IsEditable = true, IsTextSearchEnabled = false, Width = 330, Text = a.Model };
        AutomationProperties.SetName(model, "Model"); // po polsku tak samo
        if (a.Kind == "claude") foreach (string m in new[] { "haiku", "sonnet", "opus" }) model.Items.Add(m);
        model.AddHandler(TextBoxBase.TextChangedEvent, new TextChangedEventHandler((_, _) =>
        {
            if (model.Text == a.Model) return;
            a.Model = model.Text;
            edited();
        }));
        p.Row("Model", a.Kind switch
        {
            "ollama" => "Pick an installed model or type its name.",
            "claude" => "haiku is fast and light on your limit; sonnet and opus answer better.",
            _ => "The model's name exactly as the service lists it.",
        }, model);
        if (a.Kind == "ollama")
        {
            if (!_probe) model.Loaded += async (_, _) =>
            {
                if (model.Items.Count > 0) return;
                foreach (string m in await ChatAgents.OllamaModels() ?? new()) model.Items.Add(m);
            };
            p.Note("Have a .gguf file? Put the line  FROM C:\\path\\model.gguf  in a file named Modelfile and run  ollama create my-model -f Modelfile. The model then appears in the list above. Ollama copies the file, so it takes up disk space twice until you delete the original.");
        }

        var prompt = Field("Extra instructions", "Optional. For example: answer in English, or: you are a strict proofreader.", () => a.Prompt, v => a.Prompt = v, 2000, out _);
        (prompt.AcceptsReturn, prompt.TextWrapping, prompt.Height, prompt.VerticalScrollBarVisibility) = (true, TextWrapping.Wrap, 76, ScrollBarVisibility.Auto);

        Grid? checkRow = null;
        Button check = null!;
        check = Fl.Btn("Check", async () =>
        {
            SaveKey();
            check.IsEnabled = false;
            Line(checkRow!, 1).Text = Loc.T("Checking…");
            try
            {
                var (ok, text) = await ChatAgents.Check(a);
                Line(checkRow!, 1).Text = (ok ? "✓ " : "✕ ") + text;
            }
            finally { check.IsEnabled = true; }
        });
        checkRow = p.Row("Check connection", a.Kind == "openai" ? "Sends one short test message to the server." : "Sends no message.", check);
        AutomationProperties.SetLiveSetting(Line(checkRow, 1), AutomationLiveSetting.Polite);
    }
}
