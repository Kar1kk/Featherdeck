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
        var p = new Page("Dock & tray", "Where your apps and tray icons live, and when the island shows.");
        var l = S.Layout;
        var stages = new List<(Border Stage, Func<FrameworkElement> Draw)>();
        var rows = new List<(FrameworkElement Control, Func<bool> Works)>(); // bez skutku, gdy ich róg jest wyłączony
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
            foreach (var (control, works) in rows) (control.IsEnabled, control.Opacity) = (works(), works() || control is ComboBox ? 1 : 0.38); // lista gaśnie sama
        }
        bool Left() => l.Taskbar != "dock" || l.TopCorners is "both" or "left";
        bool Right() => l.Taskbar != "dock" || l.TrayInDock || l.TopCorners is "both" or "right";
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
            ("dock", "Dock", "Apps in a dock, the top corners are optional"),
            ("top", "Top bar", "Everything on top, the bottom stays empty")));

        p.Section("Top of the screen");
        p.Add(Tiles("top-hide", () => l.HideTop ? "hide" : "show", v => l.HideTop = v == "hide", id => MiniScreen(l.Taskbar, l.DockSide, l.Shape, l.DockSize, null, id == "hide"),
            ("hide", "Hidden until you need it", "Push the mouse against the middle of the top edge and it slides in"),
            ("show", "Always visible", "The island stays on top of your windows")));
        p.Section();
        p.Note("This covers the island and the top corners. While hidden, they leave the whole screen to your windows, and files can't be dropped on the island. Shortcuts still work.");

        Part(true, () =>
        {
            p.Section("Top corners");
            p.Add(Tiles("corners", () => l.TopCorners, v => l.TopCorners = v, id => MiniScreen("dock", l.DockSide, l.Shape, l.DockSize, id),
                ("both", "Both", "Desktops on the left, tray and status on the right"),
                ("left", "Only left", "Chat button and desktops"),
                ("right", "Only right", "Tray and status icons"),
                ("none", "None", "Just the dock with your apps")));
            p.Section();
            p.Toggle("Tray and status icons in the dock", "At the end of the dock instead of the top right corner. Without them on screen you can't reach programs that only have a tray icon.",
                () => l.TrayInDock, v => { l.TrayInDock = v; Edited(); });

            p.Section("Place of the dock");
            p.Add(Tiles("side", () => l.DockSide, v => l.DockSide = v, id => MiniScreen("dock", id, l.Shape, l.DockSize),
                ("bottom", "Bottom", "Along the bottom edge"),
                ("left", "Left", "Upright, windows keep their full height"),
                ("right", "Right", "The right panel opens next to it")));
            p.Section();
            p.Choice("Position on the edge", "Start is the left end, or the top end of an upright dock. On the right, the dock's part of the edge doesn't open the right panel.", new[] { ("Start", "start"), ("Middle", "middle"), ("End", "end") }, () => l.DockAlign, v => { l.DockAlign = v; Edited(); });
        });
        Part(false, () =>
        {
            p.Section("Shape");
            p.Add(Tiles("shape", () => l.Shape, v => l.Shape = v, id => MiniScreen(l.Taskbar, l.DockSide, id, l.DockSize),
                ("floating", "Floating", "Rounded bars away from the edge"),
                ("attached", "Attached", "Bars grow out of the edge"),
                ("islands", "Islands", "Every app and group on its own")));
            p.Section();
            p.Slider("Bar background", "0% leaves only the icons and colored groups on the wallpaper.", 0, 100, 5, () => l.BarOpacity, v => { l.BarOpacity = v; Edited(); }, "%");
            p.Slider("Space between apps", null, 0, 24, 2, () => l.IconSpacing, v => { l.IconSpacing = v; Edited(); }, " px");
        });
        Part(true, () =>
        {
            p.Section("Size of the dock");
            p.Add(Tiles("size", () => l.DockSize, v => l.DockSize = v, id => MiniScreen("dock", l.DockSide, l.Shape, id),
                ("small", "Small", "More room for windows"),
                ("medium", "Medium", "Like the Windows taskbar"),
                ("large", "Large", "Big icons, easy to hit")));
            p.Section();
            p.Toggle("Hide the dock automatically", "Windows can use its space. Rest the mouse at the edge near the dock's place to bring it back.",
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
            rows.Add((p.Choice("Virtual desktops", "In the top left corner.", new[] { ("Dots", "dots"), ("Numbers", "numbers"), ("Hidden", "none") }, () => l.Desktops, v => { l.Desktops = v; Edited(); }), Left));
            rows.Add((p.Toggle("Chat button", "In the top left corner. The shortcut works without it, too.", () => l.ShowChat, v => { l.ShowChat = v; Edited(); }), Left));
            rows.Add((p.Toggle("Tray icons", "Programs running in the background.", () => l.ShowTray, v => { l.ShowTray = v; Edited(); }), Right));
            rows.Add((p.Toggle("Status icons", "Sound, network, battery and notifications. They open the right panel.", () => l.ShowStatus, v => { l.ShowStatus = v; Edited(); }), Right));
        });

        p.Section("Good to know");
        p.Note("Dock and Top bar hide the Windows taskbar. It comes back as soon as you switch back or close Featherdeck.");
        p.Note("Apps: left click opens or switches, middle click opens a new window. Pinned apps come from the Windows taskbar.");
        p.Note("Top corners: click a desktop to switch to it, scroll over the speaker to change the volume.");
        Show();
        return p;
    }

    /// <summary>Miniatura ekranu z rozmieszczeniem pasków: tryb, krawędź doku, kształt i rozmiar jak w ustawieniach; `corners` puste = rogi z ustawień.</summary>
    FrameworkElement MiniScreen(string mode, string side, string shape, string size, string? corners = null, bool? hideTop = null)
    {
        var l = S.Layout;
        var g = new Grid { Height = 104 };
        const HorizontalAlignment L = HorizontalAlignment.Left, C = HorizontalAlignment.Center, R = HorizontalAlignment.Right;
        const VerticalAlignment T = VerticalAlignment.Top, M = VerticalAlignment.Center, B = VerticalAlignment.Bottom;
        bool attached = shape == "attached", islands = shape == "islands";
        double top = hideTop ?? l.HideTop ? 0.35 : 1; // schowaną górę widać tylko przez chwilę
        double back = 0.3 + 0.7 * l.BarOpacity / 100; // miniatura nie ma ikon, więc zupełnie przezroczysty pasek by zniknął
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
                Block(h, T, groups.Sum() + 7, 18, "M3.card", h == L ? new CornerRadius(12, 0, 6, 0) : new CornerRadius(0, 12, 0, 6), new Thickness(), back * top);
                return;
            }
            if (!islands) groups = new[] { groups.Sum() };
            double x = 7;
            foreach (double w in h == L ? groups : groups.Reverse())
            {
                Block(h, T, w, 9, "M3.card", new CornerRadius(4.5), h == L ? new Thickness(x, 7, 0, 0) : new Thickness(0, 7, x, 0), back * top);
                x += w + 3;
            }
        }

        Block(C, T, 52, 9, "M3.brightSurface", new CornerRadius(4.5), new Thickness(7), top);
        if (mode == "windows") Block(HorizontalAlignment.Stretch, B, double.NaN, 13, "M3.outline", new CornerRadius(0), new Thickness());
        else
        {
            corners = mode == "top" ? "both" : corners ?? l.TopCorners;
            if (corners is "both" or "left") Corner(L, l.ShowChat ? 9 : 0, l.Desktops == "none" ? 0 : 17, mode == "top" ? 34 : 0);
            if (corners is "both" or "right" && !(mode == "dock" && l.TrayInDock)) Corner(R, l.ShowTray ? 14 : 0, l.ShowStatus ? 18 : 0);
        }
        if (mode == "dock")
        {
            bool upright = side != "bottom";
            double thick = size switch { "small" => 11, "large" => 20, _ => 15 }, gap = attached ? 0 : 7, r = thick / 2;
            var row = new StackPanel
            {
                Orientation = upright ? Orientation.Vertical : Orientation.Horizontal,
                HorizontalAlignment = side switch { "left" => L, "right" => R, _ => l.DockAlign switch { "start" => L, "end" => R, _ => C } },
                VerticalAlignment = !upright ? B : l.DockAlign switch { "start" => T, "end" => B, _ => M },
                // Boczny dok stoi pod górnymi paskami.
                Margin = side switch { "left" => new(gap, corners == "none" ? 7 : 23, 0, 7), "right" => new(0, corners == "none" ? 7 : 23, gap, 7), _ => new(7, 0, 7, gap) },
                Opacity = l.DockAutoHide ? 0.45 : 1, // chowany widać tylko przez chwilę
            };
            Border Piece(double length, string role, CornerRadius radius, double opacity, double space = 0)
            {
                var b = new Border { Width = upright ? thick : length, Height = upright ? length : thick, CornerRadius = radius, Opacity = opacity, Margin = upright ? new Thickness(0, 0, 0, space) : new Thickness(0, 0, space, 0) };
                b.SetResourceReference(Border.BackgroundProperty, role);
                return b;
            }
            bool tray = l.TrayInDock && (l.ShowTray || l.ShowStatus);
            double wide = l.IconSpacing / 12;
            if (islands)
            {
                for (int i = 0; i < (!upright ? 4 : tray ? 2 : 3); i++) row.Children.Add(Piece(thick - 1, "M3.card", new CornerRadius(thick * 0.3), back, 3 + wide));
                if (tray) row.Children.Add(Piece((upright ? 1.2 : 1.5) * thick, "M3.brightSurface", new CornerRadius(thick * 0.3), 1));
            }
            else
            {
                var radius = !attached ? new CornerRadius(r) : side switch { "left" => new(0, r, r, 0), "right" => new(r, 0, 0, r), _ => new CornerRadius(r, r, 0, 0) };
                var bar = new Grid();
                double length = (upright ? 3.6 : 6.1) * thick + 3 * wide + (tray ? 1.8 * thick : 0);
                bar.Children.Add(Piece(upright ? Math.Min(length, 74) : length, "M3.card", radius, back));
                if (tray)
                {
                    var chip = Piece(1.5 * thick, "M3.brightSurface", new CornerRadius(r), 1);
                    (chip.Width, chip.Height) = upright ? (thick - 6, chip.Height) : (chip.Width, thick - 6);
                    (chip.HorizontalAlignment, chip.VerticalAlignment, chip.Margin) = upright ? (C, B, new Thickness(0, 0, 0, 3)) : (R, M, new Thickness(0, 0, 3, 0));
                    bar.Children.Add(chip);
                }
                row.Children.Add(bar);
            }
            g.Children.Add(row);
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
