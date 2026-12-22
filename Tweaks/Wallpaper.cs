using System.Runtime.InteropServices;
using System.Text;
using System.Windows.Media.Imaging;
using Microsoft.Win32;

namespace Wyspa.Tweaks;

/// <summary>Tapeta pulpitu: odczyt, ustawianie i generator miękkich gradientów w kolorach motywu.</summary>
internal static class Wallpaper
{
    const string DesktopKey = @"Control Panel\Desktop";

    public static readonly (string Label, string Value)[] Styles =
    {
        ("Wypełnienie", "fill"), ("Dopasowanie", "fit"), ("Rozciągnięcie", "stretch"),
        ("Sąsiadująco", "tile"), ("Wyśrodkowanie", "center"), ("Na wszystkie ekrany", "span"),
    };

    public static string CurrentPath()
    {
        var sb = new StringBuilder(520);
        return Native.SpiString(0x0073 /*SPI_GETDESKWALLPAPER*/, (uint)sb.Capacity, sb, 0) ? sb.ToString() : "";
    }

    public static string CurrentStyle()
    {
        string style = Reg.Str(DesktopKey, "WallpaperStyle", "10"), tile = Reg.Str(DesktopKey, "TileWallpaper", "0");
        return style switch
        {
            "10" => "fill",
            "6" => "fit",
            "2" => "stretch",
            "22" => "span",
            _ => tile == "1" ? "tile" : "center",
        };
    }

    /// <summary>ścieżka|styl|kafelki, a potem pary |monitor|plik, bo każdy monitor może mieć własną tapetę.</summary>
    public static string Snapshot()
    {
        string s = $"{CurrentPath()}|{Reg.Str(DesktopKey, "WallpaperStyle", "10")}|{Reg.Str(DesktopKey, "TileWallpaper", "0")}";
        try
        {
            var dw = (IDesktopWallpaper)new DesktopWallpaper();
            for (uint i = 0; i < dw.GetMonitorDevicePathCount(); i++)
            {
                string id = dw.GetMonitorDevicePathAt(i);
                string file;
                try { file = dw.GetWallpaper(id); } catch (COMException) { continue; } // monitor odłączony
                if (!File.Exists(file))
                {
                    // Oryginał usunięto: Windows rysuje z własnej kopii, którą nadpisze przy następnej tapecie.
                    string used = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), $@"Microsoft\Windows\Themes\Transcoded_{i:000}");
                    if (file.Length == 0 || !File.Exists(used)) continue;
                    file = Path.Combine(Directory.CreateDirectory(Path.Combine(Store.Dir, "kopia-tapet")).FullName, $"monitor-{i}.jpg");
                    File.Copy(used, file, true);
                }
                s += $"|{id}|{file}";
            }
        }
        catch (Exception ex) { Log.Write("Tapety monitorów: " + ex.Message); }
        return s;
    }

    /// <summary>Zmienia samo dopasowanie; osobne tapety monitorów zostają.</summary>
    public static void SetStyle(string style) => ((IDesktopWallpaper)new DesktopWallpaper()).SetPosition(style switch
    {
        "center" => 0,
        "tile" => 1,
        "stretch" => 2,
        "fit" => 3,
        "span" => 5,
        _ => 4,
    });

    public static void Set(string path, string style)
    {
        (string ws, string tile) = style switch
        {
            "fit" => ("6", "0"),
            "stretch" => ("2", "0"),
            "tile" => ("0", "1"),
            "center" => ("0", "0"),
            "span" => ("22", "0"),
            _ => ("10", "0"),
        };
        SetRaw(path, ws, tile);
    }

    static void SetRaw(string path, string wallpaperStyle, string tile)
    {
        Reg.Set(DesktopKey, "WallpaperStyle", wallpaperStyle, RegistryValueKind.String);
        Reg.Set(DesktopKey, "TileWallpaper", tile, RegistryValueKind.String);
        Native.SpiSetString(0x0014 /*SPI_SETDESKWALLPAPER*/, 0, path, Native.SPIF_UPDATEINIFILE | Native.SPIF_SENDCHANGE);
    }

    /// <summary>Przywraca zapis z <see cref="Snapshot"/>; starsze zapisy nie mają tapet monitorów.</summary>
    public static void Restore(string snapshot)
    {
        string[] p = snapshot.Split('|');
        if (p.Length < 3) return;
        SetRaw(p[0], p[1], p[2]);
        if (p.Length < 5) return;
        var dw = (IDesktopWallpaper)new DesktopWallpaper();
        for (int i = 3; i + 1 < p.Length; i += 2)
        {
            try { if (File.Exists(p[i + 1])) dw.SetWallpaper(p[i], p[i + 1]); }
            catch (COMException ex) { Log.Write("Tapeta monitora: " + ex.Message); }
        }
    }

    [ComImport, Guid("C2CF3110-460E-4FC1-B9D0-8A1C0C9CC4BD")]
    class DesktopWallpaper;

    // Kolejność metod musi odpowiadać shobjidl_core.h; dalszych nie używamy.
    [ComImport, Guid("B92B56A9-8B55-4E14-9A89-0199BBB6F93B"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IDesktopWallpaper
    {
        void SetWallpaper([MarshalAs(UnmanagedType.LPWStr)] string monitor, [MarshalAs(UnmanagedType.LPWStr)] string file);
        [return: MarshalAs(UnmanagedType.LPWStr)] string GetWallpaper([MarshalAs(UnmanagedType.LPWStr)] string monitor);
        [return: MarshalAs(UnmanagedType.LPWStr)] string GetMonitorDevicePathAt(uint index);
        uint GetMonitorDevicePathCount();
        void GetMonitorRECT([MarshalAs(UnmanagedType.LPWStr)] string monitor, out System.Drawing.Rectangle rect);
        void SetBackgroundColor(uint color);
        uint GetBackgroundColor();
        void SetPosition(int position);
    }

    /// <summary>
    /// Renderuje tapetę: ciemne lub jasne tło i trzy duże, rozmyte plamy koloru. Na koniec dodaje
    /// delikatny szum, który usuwa widoczne „schodki" w gładkich gradientach.
    /// </summary>
    public static string Generate(Color background, Color c1, Color c2, Color c3, string name)
    {
        var screen = Screens.Pick("");
        int w = Math.Clamp(screen.Bounds.Width, 1280, 7680), h = Math.Clamp(screen.Bounds.Height, 720, 4320);

        var visual = new DrawingVisual();
        using (var dc = visual.RenderOpen())
        {
            dc.DrawRectangle(Ui.Brush(background), null, new Rect(0, 0, w, h));
            Blob(dc, c1, w * 0.16, h * 0.22, w * 0.52, h * 0.80);
            Blob(dc, c2, w * 0.88, h * 0.12, w * 0.46, h * 0.74);
            Blob(dc, c3, w * 0.62, h * 1.06, w * 0.56, h * 0.72);
            // winieta w kolorze tła skupia wzrok na środku ekranu
            var vignette = new RadialGradientBrush { Center = new Point(0.5, 0.5), GradientOrigin = new Point(0.5, 0.5), RadiusX = 0.85, RadiusY = 0.85 };
            vignette.GradientStops.Add(new GradientStop(Ui.Alpha(background, 0), 0.45));
            vignette.GradientStops.Add(new GradientStop(Ui.Alpha(background, 0.55), 1));
            dc.DrawRectangle(vignette, null, new Rect(0, 0, w, h));
        }

        var target = new RenderTargetBitmap(w, h, 96, 96, PixelFormats.Pbgra32);
        target.Render(visual);
        int stride = w * 4;
        byte[] px = new byte[stride * h];
        target.CopyPixels(px, stride, 0);

        uint seed = 0x9E3779B9;
        for (int i = 0; i < px.Length; i += 4)
        {
            seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5;
            int n = (int)(seed % 5) - 2;
            px[i] = (byte)Math.Clamp(px[i] + n, 0, 255);
            px[i + 1] = (byte)Math.Clamp(px[i + 1] + n, 0, 255);
            px[i + 2] = (byte)Math.Clamp(px[i + 2] + n, 0, 255);
            px[i + 3] = 255;
        }

        Directory.CreateDirectory(Store.WallpaperDir);
        foreach (string old in Directory.GetFiles(Store.WallpaperDir, "*.jpg"))
        {
            // poprzednie wygenerowane tapety nie są już potrzebne (poza aktualnie ustawioną)
            if (!string.Equals(old, CurrentPath(), StringComparison.OrdinalIgnoreCase))
                try { File.Delete(old); } catch { /* plik w użyciu */ }
        }
        string safe = string.Concat(name.Where(char.IsLetterOrDigit));
        string path = Path.Combine(Store.WallpaperDir, $"{(safe.Length > 0 ? safe : "tapeta")}-{DateTime.Now:HHmmss}.jpg");
        var encoder = new JpegBitmapEncoder { QualityLevel = 96 };
        encoder.Frames.Add(BitmapFrame.Create(BitmapSource.Create(w, h, 96, 96, PixelFormats.Bgr32, null, px, stride)));
        using (var fs = File.Create(path)) encoder.Save(fs);
        return path;
    }

    static void Blob(DrawingContext dc, Color color, double cx, double cy, double rx, double ry)
    {
        var brush = new RadialGradientBrush();
        brush.GradientStops.Add(new GradientStop(Ui.Alpha(color, 0.90), 0));
        brush.GradientStops.Add(new GradientStop(Ui.Alpha(color, 0.45), 0.42));
        brush.GradientStops.Add(new GradientStop(Ui.Alpha(color, 0.12), 0.75));
        brush.GradientStops.Add(new GradientStop(Ui.Alpha(color, 0), 1));
        dc.DrawEllipse(brush, null, new Point(cx, cy), rx, ry);
    }
}
