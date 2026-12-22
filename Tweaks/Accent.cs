using System.Globalization;
using Microsoft.Win32;

namespace Wyspa.Tweaks;

/// <summary>
/// Kolor akcentu Windows. System trzyma go w kilku miejscach naraz (paleta ośmiu odcieni, kolor menu Start,
/// kolor DWM) – ustawiamy wszystkie spójnie i rozgłaszamy zmianę, żeby zadziałała bez wylogowania.
/// </summary>
internal static class Accent
{
    const string AccentKey = @"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";
    const string DwmKey = @"Software\Microsoft\Windows\DWM";

    public static Color Get()
    {
        int abgr = Reg.Int(DwmKey, "AccentColor", unchecked((int)0xFFD47800));
        return Color.FromRgb((byte)(abgr & 0xFF), (byte)((abgr >> 8) & 0xFF), (byte)((abgr >> 16) & 0xFF));
    }

    public static void Set(Color c)
    {
        Ui.Hsv(c, out double h, out double s, out double v);
        // paleta: trzy jaśniejsze, bazowy, trzy ciemniejsze; ósmy (kolor dopełniający) zostaje systemowy
        var shades = new[]
        {
            Ui.FromHsv(h, s * 0.40, v + (1 - v) * 0.95),
            Ui.FromHsv(h, s * 0.68, v + (1 - v) * 0.70),
            Ui.FromHsv(h, s * 0.90, v + (1 - v) * 0.35),
            c,
            Ui.FromHsv(h, s, v * 0.86),
            Ui.FromHsv(h, s, v * 0.62),
            Ui.FromHsv(h, s, v * 0.42),
        };
        byte[] palette = Reg.Bytes(AccentKey, "AccentPalette") is { Length: 32 } old ? (byte[])old.Clone() : new byte[32];
        for (int i = 0; i < shades.Length; i++)
        {
            palette[i * 4] = shades[i].R;
            palette[i * 4 + 1] = shades[i].G;
            palette[i * 4 + 2] = shades[i].B;
            palette[i * 4 + 3] = 0;
        }
        if (palette[28] == 0 && palette[29] == 0 && palette[30] == 0)
        {
            var comp = Ui.FromHsv(h + 180, Math.Min(1, s * 0.8), Math.Max(0.6, v));
            palette[28] = comp.R; palette[29] = comp.G; palette[30] = comp.B;
        }

        Reg.Set(AccentKey, "AccentPalette", palette, RegistryValueKind.Binary);
        Reg.SetInt(AccentKey, "AccentColorMenu", Abgr(c));
        Reg.SetInt(AccentKey, "StartColorMenu", Abgr(shades[4]));
        Reg.SetInt(DwmKey, "AccentColor", Abgr(c));
        int argb = unchecked((int)(0xC4000000u | ((uint)c.R << 16) | ((uint)c.G << 8) | c.B));
        Reg.SetInt(DwmKey, "ColorizationColor", argb);
        Reg.SetInt(DwmKey, "ColorizationAfterglow", argb);
        Announce();
    }

    static int Abgr(Color c) => unchecked((int)(0xFF000000u | ((uint)c.B << 16) | ((uint)c.G << 8) | c.R));

    static void Announce()
    {
        Native.BroadcastSettingChange("ImmersiveColorSet");
        Native.BroadcastSettingChange("WindowsThemeElement");
    }

    static readonly (string Path, string Name)[] Values =
    {
        (AccentKey, "AccentColorMenu"), (AccentKey, "StartColorMenu"),
        (DwmKey, "AccentColor"), (DwmKey, "ColorizationColor"), (DwmKey, "ColorizationAfterglow"),
    };

    /// <summary>Pełny zapis stanu (do kopii): pięć liczb i paleta.</summary>
    public static string Snapshot()
    {
        var parts = Values.Select(v => Reg.Int(v.Path, v.Name, 0).ToString(CultureInfo.InvariantCulture)).ToList();
        parts.Add(Convert.ToHexString(Reg.Bytes(AccentKey, "AccentPalette") ?? Array.Empty<byte>()));
        return "snap:" + string.Join("|", parts);
    }

    /// <summary>Przyjmuje kolor „#AARRGGBB" albo zapis z <see cref="Snapshot"/>.</summary>
    public static void Write(string value)
    {
        if (!value.StartsWith("snap:"))
        {
            Set(Ui.Col(value, Get()));
            return;
        }
        string[] parts = value[5..].Split('|');
        if (parts.Length != Values.Length + 1) return;
        for (int i = 0; i < Values.Length; i++)
        {
            int v = int.Parse(parts[i], CultureInfo.InvariantCulture);
            if (v != 0) Reg.SetInt(Values[i].Path, Values[i].Name, v);
            else Reg.Delete(Values[i].Path, Values[i].Name); // przed zmianą go nie było
        }
        if (parts[^1] == "") Reg.Delete(AccentKey, "AccentPalette");
        else if (parts[^1].Length == 64) Reg.Set(AccentKey, "AccentPalette", Convert.FromHexString(parts[^1]), RegistryValueKind.Binary);
        Announce();
    }
}
