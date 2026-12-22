using System.Windows.Input;

namespace Wyspa.Core;

/// <summary>Skrót klawiszowy panelu albo czatu zapisany jak „Win+Alt+N”. Zasady i nazwy klawiszy te same co w featherdeck-rs/src/access.rs.</summary>
internal readonly record struct Hotkey(ModifierKeys Mods, uint Key)
{
    // Klawisze poza literami, cyframi, F1–F24 i Num0–Num9.
    static readonly (string Name, uint Vk)[] Named =
    {
        ("Pause", 0x13), ("Space", 0x20), ("PageUp", 0x21), ("PageDown", 0x22), ("End", 0x23), ("Home", 0x24),
        ("Left", 0x25), ("Up", 0x26), ("Right", 0x27), ("Down", 0x28), ("Insert", 0x2D), ("Delete", 0x2E), ("ScrollLock", 0x91),
        (";", 0xBA), ("=", 0xBB), (",", 0xBC), ("-", 0xBD), (".", 0xBE), ("/", 0xBF), ("`", 0xC0), ("[", 0xDB), ("\\", 0xDC), ("]", 0xDD), ("'", 0xDE),
    };

    static readonly (string Name, ModifierKeys Mod)[] Modifiers =
        { ("Win", ModifierKeys.Windows), ("Ctrl", ModifierKeys.Control), ("Alt", ModifierKeys.Alt), ("Shift", ModifierKeys.Shift) };

    static readonly Dictionary<string, uint> Keys = new(
        Enumerable.Range('A', 26).Concat(Enumerable.Range('0', 10)).Select(c => (Name: ((char)c).ToString(), Vk: (uint)c))
            .Concat(Enumerable.Range(1, 24).Select(n => (Name: "F" + n, Vk: 0x6Fu + (uint)n)))
            .Concat(Enumerable.Range(0, 10).Select(n => (Name: "Num" + n, Vk: 0x60u + (uint)n)))
            .Concat(Named).Select(k => KeyValuePair.Create(k.Name, k.Vk)), StringComparer.OrdinalIgnoreCase);

    public static string ModText(ModifierKeys mods) => string.Concat(Modifiers.Where(m => mods.HasFlag(m.Mod)).Select(m => m.Name + "+"));

    public override string ToString()
    {
        uint vk = Key;
        return ModText(Mods) + Keys.FirstOrDefault(k => k.Value == vk).Key;
    }

    public static Hotkey? Parse(string text)
    {
        var parts = text.Split('+');
        if (!Keys.TryGetValue(parts[^1], out uint vk)) return null;
        var mods = ModifierKeys.None;
        foreach (string part in parts[..^1])
        {
            var mod = Modifiers.FirstOrDefault(m => m.Name.Equals(part, StringComparison.OrdinalIgnoreCase)).Mod;
            if (mod == ModifierKeys.None) return null;
            mods |= mod;
        }
        var key = new Hotkey(mods, vk);
        return key.Problem == null ? key : null;
    }

    /// <summary>Dlaczego ten skrót się nie nadaje; null = w porządku.</summary>
    public string? Problem
    {
        get
        {
            uint vk = Key;
            if (!Keys.ContainsValue(vk)) return Loc.T("This key can't be used in a shortcut.");
            bool alone = vk is 0x13 or 0x91 or >= 0x7C and <= 0x87; // Pause, ScrollLock, F13–F24
            if (!alone && (Mods & ~ModifierKeys.Shift) == 0) return Loc.T("Hold Win, Ctrl or Alt as well.");
            bool types = vk is 0x20 or >= 0x30 and <= 0x39 or >= 0x41 and <= 0x5A or >= 0xBA and <= 0xDE;
            if (types && Mods.HasFlag(ModifierKeys.Control | ModifierKeys.Alt) && !Mods.HasFlag(ModifierKeys.Windows))
                return Loc.T("Ctrl+Alt is the same as AltGr, which types letters like ą. Pick another one.");
            return null;
        }
    }

    // MOD_ALT, MOD_CONTROL, MOD_SHIFT i MOD_WIN mają te same wartości co ModifierKeys.
    /// <summary>Czy żaden program ani Windows nie używa teraz tego skrótu.</summary>
    public bool IsFree()
    {
        const int id = 1;
        if (!Native.RegisterHotKey(0, id, (uint)Mods, Key)) return false;
        Native.UnregisterHotKey(0, id);
        return true;
    }
}
