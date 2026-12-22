using System.Globalization;
using System.Net.Http;
using System.Text.Json;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Threading;

namespace Wyspa.SettingsUi;

/// <summary>Pasek zadań: dok, górny pasek i zasobnik. Teksty po angielsku.</summary>
internal sealed partial class SettingsWindow
{
    Page TaskbarModePage()
    {
        var p = new Page("Dock & tray", "Where your apps and tray icons live.");
        var l = S.Layout;
        var stages = new List<(Border Stage, Func<FrameworkElement> Draw)>();
        var parts = new List<(StackPanel Panel, UIElement Why, bool DockOnly)>();
        bool Works(bool dockOnly) => l.Taskbar == "dock" || l.Taskbar == "top" && !dockOnly;
        void Show()
        {
            foreach (var (stage, draw) in stages) stage.Child = draw();
            foreach (var (panel, why, dockOnly) in parts)
            {
                (panel.Visibility, panel.IsEnabled, panel.Opacity) = (Works(dockOnly) ? Visibility.Visible : Visibility.Collapsed, true, 1);
                why.Visibility = Visibility.Collapsed;
            }
        }
        void Edited() { Show(); Changed(); }
        // Część strony, która ma sens tylko bez paska Windows (albo tylko z dokiem). Wyszukiwarka pokazuje ją wygaszoną z wyjaśnieniem.
        void Part(bool dockOnly, Action build)
        {
            StackPanel panel = null!;
            var why = Fl.Text(dockOnly ? "Works with Dock, chosen at the top of this page." : "Works with Dock or Top bar, chosen at the top of this page.", 12.5, secondary: true, wrap: true);
            why.Margin = new Thickness(16, 12, 16, 0);
            panel = p.Group(() => { p.Add(why); build(); }, () =>
            {
                if (!Works(dockOnly)) (panel.Visibility, panel.IsEnabled, panel.Opacity) = (Visibility.Visible, false, 0.5);
                why.Visibility = Works(dockOnly) ? Visibility.Collapsed : Visibility.Visible;
            });
            panel.Margin = new Thickness();
            parts.Add((panel, why, dockOnly));
        }
        UniformGrid Tiles(string group, Func<string> get, Action<string> set, Func<string, FrameworkElement> draw, params (string Id, string Name, string Desc)[] options)
        {
            var grid = new UniformGrid { Rows = 1, Margin = new Thickness(-5, 0, -5, 0) };
            foreach (var (id, name, desc) in options)
            {
                var stage = new Border { Margin = new Thickness(0, 0, 0, 12) };
                stages.Add((stage, () => draw(id)));
                var stack = new StackPanel();
                stack.Children.Add(stage);
                stack.Children.Add(Fl.Text(name, 14, FontWeights.SemiBold));
                stack.Children.Add(Fl.Text(desc, 12, secondary: true, wrap: true));
                var tile = new RadioButton { GroupName = group, Content = stack, IsChecked = get() == id, Margin = new Thickness(5, 0, 5, 0) };
                System.Windows.Automation.AutomationProperties.SetName(tile, name);
                System.Windows.Automation.AutomationProperties.SetHelpText(tile, desc);
                tile.SetResourceReference(StyleProperty, "M3.Tile");
                tile.Checked += (_, _) => { set(id); Edited(); };
                grid.Children.Add(tile);
            }
            return grid;
        }

        p.Add(Tiles("taskbar", () => l.Taskbar, v => l.Taskbar = v, id => MiniScreen(id, l.DockSide, l.Shape, l.DockSize),
            ("windows", "Windows taskbar", "Nothing changes, the island is an extra"),
            ("dock", "Dock", "Apps in a dock, desktops and status icons on top"),
            ("top", "Top bar", "Everything on top, the bottom stays empty")));

        Part(true, () =>
        {
            p.Section("Place of the dock");
            p.Add(Tiles("side", () => l.DockSide, v => l.DockSide = v, id => MiniScreen("dock", id, l.Shape, l.DockSize),
                ("bottom", "Bottom", "In the middle of the bottom edge"),
                ("left", "Left", "Upright, windows keep their full height"),
                ("right", "Right", "The right panel opens next to it")));
        });
        Part(false, () =>
        {
            p.Section("Shape");
            p.Add(Tiles("shape", () => l.Shape, v => l.Shape = v, id => MiniScreen(l.Taskbar, l.DockSide, id, l.DockSize),
                ("floating", "Floating", "Rounded bars away from the edge"),
                ("attached", "Attached", "Bars grow out of the edge"),
                ("islands", "Islands", "Every app and group on its own")));
        });
        Part(true, () =>
        {
            p.Section("Size of the dock");
            p.Add(Tiles("size", () => l.DockSize, v => l.DockSize = v, id => MiniScreen("dock", l.DockSide, l.Shape, id),
                ("small", "Small", "More room for windows"),
                ("medium", "Medium", "Like the Windows taskbar"),
                ("large", "Large", "Big icons, easy to hit")));
            p.Section();
            p.Toggle("Hide the dock automatically", "Windows can use its space. Rest the mouse at the middle of the edge to bring the dock back.",
                () => l.DockAutoHide, v => { l.DockAutoHide = v; Edited(); });
        });
        Part(false, () =>
        {
            p.Section("Running apps");
            p.Add(Tiles("mark", () => l.RunningMark, v => l.RunningMark = v, MiniApps,
                ("line", "Line", "Longer for the app in use"),
                ("dot", "Dot", "Brighter for the app in use"),
                ("highlight", "Highlight", "A background behind the icon")));

            p.Section("What to show");
            p.Toggle("Pinned apps", "Off leaves only the apps that are running.", () => !l.OnlyRunning, v => { l.OnlyRunning = !v; Edited(); });
            p.Choice("Virtual desktops", "In the top left corner.", new[] { ("Dots", "dots"), ("Numbers", "numbers"), ("Hidden", "none") }, () => l.Desktops, v => { l.Desktops = v; Edited(); });
            p.Toggle("Chat button", "In the top left corner. The shortcut works without it, too.", () => l.ShowChat, v => { l.ShowChat = v; Edited(); });
            p.Toggle("Tray icons", "Programs running in the background, in the top right corner.", () => l.ShowTray, v => { l.ShowTray = v; Edited(); });
            p.Toggle("Status icons", "Sound, network, battery and notifications. They open the right panel.", () => l.ShowStatus, v => { l.ShowStatus = v; Edited(); });
        });

        p.Section("Good to know");
        p.Note("Dock and Top bar hide the Windows taskbar. It comes back as soon as you switch back or close Featherdeck.");
        p.Note("Apps: left click opens or switches, middle click opens a new window. Pinned apps come from the Windows taskbar.");
        p.Note("Top corners: click a desktop to switch to it, scroll over the speaker to change the volume.");
        Show();
        return p;
    }

    /// <summary>Miniatura ekranu z rozmieszczeniem pasków: tryb, krawędź doku, kształt i rozmiar jak w ustawieniach.</summary>
    FrameworkElement MiniScreen(string mode, string side, string shape, string size)
    {
        var l = S.Layout;
        var g = new Grid { Height = 104 };
        const HorizontalAlignment L = HorizontalAlignment.Left, C = HorizontalAlignment.Center, R = HorizontalAlignment.Right;
        const VerticalAlignment T = VerticalAlignment.Top, M = VerticalAlignment.Center, B = VerticalAlignment.Bottom;
        bool attached = shape == "attached", islands = shape == "islands";
        void Block(HorizontalAlignment h, VerticalAlignment v, double width, double height, string role, CornerRadius radius, Thickness margin, double opacity = 1)
        {
            var b = new Border { Width = width, Height = height, CornerRadius = radius, HorizontalAlignment = h, VerticalAlignment = v, Margin = margin, Opacity = opacity };
            b.SetResourceReference(Border.BackgroundProperty, role);
            g.Children.Add(b);
        }
        // Górny róg: szerokości kolejnych grup, które wysepki rozdzielają.
        void Corner(HorizontalAlignment h, params double[] groups)
        {
            groups = groups.Where(w => w > 0).ToArray();
            if (groups.Length == 0) return;
            if (attached)
            {
                Block(h, T, groups.Sum() + 7, 18, "M3.card", h == L ? new CornerRadius(12, 0, 6, 0) : new CornerRadius(0, 12, 0, 6), new Thickness());
                return;
            }
            if (!islands) groups = new[] { groups.Sum() };
            double x = 7;
            foreach (double w in h == L ? groups : groups.Reverse())
            {
                Block(h, T, w, 9, "M3.card", new CornerRadius(4.5), h == L ? new Thickness(x, 7, 0, 0) : new Thickness(0, 7, x, 0));
                x += w + 3;
            }
        }

        Block(C, T, 64, 9, "M3.brightSurface", new CornerRadius(4.5), new Thickness(7));
        if (mode == "windows") Block(HorizontalAlignment.Stretch, B, double.NaN, 13, "M3.outline", new CornerRadius(0), new Thickness());
        else
        {
            Corner(L, l.ShowChat ? 9 : 0, l.Desktops == "none" ? 0 : 17, mode == "top" ? 34 : 0);
            Corner(R, l.ShowTray ? 20 : 0, l.ShowStatus ? 24 : 0);
        }
        if (mode == "dock")
        {
            bool upright = side != "bottom";
            var (h, v) = side switch { "left" => (L, M), "right" => (R, M), _ => (C, B) };
            double thick = size switch { "small" => 11, "large" => 20, _ => 15 }, gap = attached ? 0 : 7;
            double opacity = l.DockAutoHide ? 0.45 : 1; // chowany widać tylko przez chwilę
            // Boczny dok stoi na środku miejsca pod górnymi paskami.
            Thickness At(double along) => side switch { "left" => new(gap, along + 16, 0, 0), "right" => new(0, along + 16, gap, 0), _ => new(along, 0, 0, gap) };
            if (islands)
            {
                int apps = upright ? 3 : 4;
                // Margines z jednej strony przesuwa wyśrodkowany element o połowę.
                for (int i = 0; i < apps; i++) Block(h, v, thick - 1, thick - 1, "M3.card", new CornerRadius(thick * 0.3), At((i - (apps - 1) / 2.0) * 2 * (thick + 2)), opacity);
            }
            else
            {
                double length = upright ? 3.6 * thick : 6.1 * thick, r = thick / 2;
                var radius = !attached ? new CornerRadius(r) : side switch { "left" => new(0, r, r, 0), "right" => new(r, 0, 0, r), _ => new CornerRadius(r, r, 0, 0) };
                Block(h, v, upright ? thick : length, upright ? length : thick, "M3.card", radius, At(0), opacity);
            }
        }
        var screen = new Border { CornerRadius = new CornerRadius(12), Child = g, ClipToBounds = true };
        screen.SetResourceReference(Border.BackgroundProperty, "M3.surface");
        return screen;
    }

    /// <summary>Trzy ikony z doku: używana aplikacja, uruchomiona i tylko przypięta.</summary>
    static FrameworkElement MiniApps(string mark)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
        for (int state = 2; state >= 0; state--)
        {
            Border Shape(string role, double w, double h, double radius, VerticalAlignment v, double opacity = 1)
            {
                var b = new Border { Width = w, Height = h, CornerRadius = new CornerRadius(radius), VerticalAlignment = v, HorizontalAlignment = HorizontalAlignment.Center, Opacity = opacity };
                b.SetResourceReference(Border.BackgroundProperty, role);
                return b;
            }
            var cell = new Grid { Width = 44, Height = 44, Margin = new Thickness(3, 0, 3, 0) };
            string on = state == 2 ? "M3.brightSurface" : "M3.onSurfaceVariant";
            if (mark == "highlight" && state > 0) cell.Children.Add(state == 2 ? Shape("M3.card", 42, 42, 13, VerticalAlignment.Center) : Shape("M3.onSurface", 42, 42, 13, VerticalAlignment.Center, 0.12));
            var icon = Shape("M3.outline", 26, 26, 8, VerticalAlignment.Center);
            if (mark != "highlight") icon.Margin = new Thickness(0, 0, 0, 5);
            cell.Children.Add(icon);
            if (mark == "line" && state > 0) cell.Children.Add(Shape(on, state == 2 ? 16 : 4, 4, 2, VerticalAlignment.Bottom));
            if (mark == "dot" && state > 0) cell.Children.Add(Shape(on, 6, 6, 3, VerticalAlignment.Bottom));
            row.Children.Add(cell);
        }
        var stage = new Border { Height = 68, CornerRadius = new CornerRadius(12), Child = row };
        stage.SetResourceReference(Border.BackgroundProperty, "M3.surface");
        return stage;
    }
}
