using System.Windows.Media;

namespace Wyspa.SettingsUi;

/// <summary>Strona „Island”: co widać na górze w spoczynku, pasek utworu i kształt przycisku odtwarzania.</summary>
internal sealed partial class SettingsWindow
{
    Page IslandPage()
    {
        var p = new Page("Island", "What stays at the top of the screen, and how the player looks.");
        var l = S.Layout;
        p.Section("Island when you don't use it");
        p.Add(MotionTiles("rest", l.IslandRest, id => new RestPreview(id), v => l.IslandRest = v,
            ("line", "Thin line", "A few pixels at the edge, clicks go through it"),
            ("hide", "Hidden", "Nothing on the screen"),
            ("show", "Always visible", "The whole island, on top of your windows")));
        p.Section();
        p.Note("Push the mouse against the middle of the top edge: a thin line opens the whole island at once, a hidden one slides in first. Shortcuts work, too. While you drag a file, a small bar waits there: move the file onto it and the shelf opens.");
        p.Section("Top corners when you don't use them");
        var options = new[] { ("Thin line", "line"), ("Hidden", "hide"), ("Always visible", "show") };
        p.Choice("Left corner", "Chat button and desktops.", options, () => l.LeftRest, v => { l.LeftRest = v; Changed(); });
        p.Choice("Right corner", "Tray and status icons.", options, () => l.RightRest, v => { l.RightRest = v; Changed(); });
        p.Note("Corners exist with the Dock and the Top bar; choose which ones on the Dock & tray page. A corner with a line also opens from its own end of the edge. An always visible corner keeps a strip free above maximized windows.");
        p.Section("Song progress bar");
        p.Add(MotionTiles("progress", S.SongProgress, id => new ProgressPreview(id), v => S.SongProgress = v,
            ("wave", "Wave", "A flowing wave"), ("bars", "Bars", "Like an equalizer"), ("dots", "Dots", "Swelling dots"),
            ("glow", "Glow", "Light runs along the line"), ("line", "Line", "Plain, never moves")));
        p.Section();
        p.Note("It moves while music plays and the island is open, with Full animations. When paused it settles down.");
        p.Section("Play button");
        p.Add(MotionTiles("play", S.PlayShape, id => new PlayPreview(id), v => S.PlayShape = v,
            ("flower", "Flower", "Turns slowly while music plays"), ("circle", "Circle", "Plain and round"),
            ("square", "Rounded square", "Soft corners"), ("clover", "Clover", "Four leaves, turns too")));
        return p;
    }
}

/// <summary>Góra ekranu z wyspą w spoczynku.</summary>
internal sealed class RestPreview : FrameworkElement, IPreview
{
    readonly string _rest;
    public RestPreview(string rest) => (_rest, Height, Margin) = (rest, 64, new Thickness(0, 0, 0, 10));
    public void Play() { }

    protected override void OnRender(DrawingContext dc)
    {
        Brush B(string role) => (Brush)FindResource("M3." + role);
        double w = ActualWidth, mid = w / 2;
        dc.PushClip(new RectangleGeometry(new Rect(0, 0, w, Height), 12, 12));
        dc.DrawRectangle(B("surface"), null, new Rect(0, 0, w, Height));
        // Karty przeglądarki pod spodem.
        for (double x = 10; x < w - 40; x += 58) dc.DrawRoundedRectangle(B("surfaceContainerHighest"), null, new Rect(x, 6, 52, 14), 5, 5);
        dc.DrawRectangle(B("surfaceContainerHighest"), null, new Rect(0, 20, w, Height));
        if (_rest == "line") dc.DrawRoundedRectangle(B("bright"), null, new Rect(mid - 24, 2, 48, 3), 1.5, 1.5);
        if (_rest == "show") dc.DrawRoundedRectangle(B("bright"), null, new Rect(mid - 40, 6, 80, 16), 8, 8);
        dc.Pop();
    }
}

/// <summary>Przycisk pauzy w danym kształcie; te same proporcje co w ui.rs.</summary>
internal sealed class PlayPreview : FrameworkElement, IPreview
{
    readonly string _shape;
    public PlayPreview(string shape) => (_shape, Height, Margin) = (shape, 64, new Thickness(0, 0, 0, 10));
    public void Play() { }

    protected override void OnRender(DrawingContext dc)
    {
        var fill = (Brush)FindResource("M3.bright");
        const double R = 26;
        var c = new Point(ActualWidth / 2, Height / 2);
        if (_shape is "circle" or "square")
        {
            double rad = _shape == "circle" ? R : R * 0.55;
            dc.DrawRoundedRectangle(fill, null, new Rect(c.X - R, c.Y - R, 2 * R, 2 * R), rad, rad);
        }
        else
        {
            var (waves, depth) = _shape == "clover" ? (4, 0.15) : (9, 0.05);
            dc.DrawGeometry(fill, null, new PathGeometry(new[] { new PathFigure(At(0), Enumerable.Range(1, 119).Select(i => new LineSegment(At(i), false)), true) }));
            Point At(int i)
            {
                double th = i / 120.0 * Math.Tau, r = R * (1 + depth * Math.Cos(waves * th));
                return new Point(c.X + r * Math.Cos(th), c.Y + r * Math.Sin(th));
            }
        }
        var ink = (Brush)FindResource("M3.onBright");
        foreach (double x in new[] { c.X - 7, c.X + 2 }) dc.DrawRoundedRectangle(ink, null, new Rect(x, c.Y - 8, 5, 16), 1.5, 1.5);
    }
}
