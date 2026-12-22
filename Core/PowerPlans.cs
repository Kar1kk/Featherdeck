using System.Runtime.InteropServices;
using System.Text;

namespace Wyspa.Core;

/// <summary>
/// Plany zasilania Windows: lista, przełączanie i własny plan „Cichy" (kopia planu zrównoważonego bez podbijania
/// taktowania procesora – niższe temperatury, więc wolniejsze wentylatory). Publiczne API zasilania, bez administratora.
/// </summary>
public static class PowerPlans
{
    public sealed record Plan(Guid Id, string Name);

    public const string QuietName = "Cichy (Wyspa)";
    public static readonly Guid Balanced = new("381b4222-f694-41f0-9685-ff5bb260df2e");
    static readonly Guid HighPerformance = new("8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c");
    static readonly Guid PowerSaver = new("a1841308-3541-4fab-bc81-f71556f20b4a");
    static readonly Guid Ultimate = new("e9a42b02-d5df-448d-aa00-03f14749eb61");
    static readonly Guid SubProcessor = new("54533251-82be-4824-96c1-47b60b740d00");
    static readonly Guid MaxProcessorState = new("bc5038f7-23e0-4960-96da-33abaf5935ec");
    static readonly Guid BoostMode = new("be337238-0d82-4146-a960-4f3749d470c7");
    static readonly Guid CoolingPolicy = new("94d3a615-a899-4ac5-ae2b-e4d8f634367f");

    [DllImport("powrprof.dll")] static extern uint PowerGetActiveScheme(nint root, out nint guid);
    [DllImport("powrprof.dll")] static extern uint PowerSetActiveScheme(nint root, ref Guid scheme);
    [DllImport("powrprof.dll")] static extern uint PowerEnumerate(nint root, nint scheme, nint subgroup, uint access, uint index, ref Guid buffer, ref uint size);
    [DllImport("powrprof.dll")] static extern uint PowerReadFriendlyName(nint root, ref Guid scheme, nint subgroup, nint setting, byte[]? buffer, ref uint size);
    [DllImport("powrprof.dll")] static extern uint PowerWriteFriendlyName(nint root, ref Guid scheme, nint subgroup, nint setting, byte[] buffer, uint size);
    [DllImport("powrprof.dll")] static extern uint PowerWriteDescription(nint root, ref Guid scheme, nint subgroup, nint setting, byte[] buffer, uint size);
    [DllImport("powrprof.dll")] static extern uint PowerDuplicateScheme(nint root, ref Guid source, ref nint destination);
    [DllImport("powrprof.dll")] static extern uint PowerWriteACValueIndex(nint root, ref Guid scheme, ref Guid subgroup, ref Guid setting, uint value);
    [DllImport("powrprof.dll")] static extern uint PowerWriteDCValueIndex(nint root, ref Guid scheme, ref Guid subgroup, ref Guid setting, uint value);
    [DllImport("kernel32.dll")] static extern nint LocalFree(nint memory);

    public static Guid Active
    {
        get
        {
            if (PowerGetActiveScheme(0, out nint p) != 0 || p == 0) return Guid.Empty;
            try { return Marshal.PtrToStructure<Guid>(p); }
            finally { LocalFree(p); }
        }
    }

    public static bool SetActive(Guid plan) => PowerSetActiveScheme(0, ref plan) == 0;

    public static List<Plan> List()
    {
        var plans = new List<Plan>();
        for (uint i = 0; i < 64; i++)
        {
            var id = Guid.Empty;
            uint size = 16;
            if (PowerEnumerate(0, 0, 0, 16 /*ACCESS_SCHEME*/, i, ref id, ref size) != 0) break;
            plans.Add(new Plan(id, NameOf(id)));
        }
        return plans;
    }

    static string NameOf(Guid id)
    {
        uint size = 0;
        PowerReadFriendlyName(0, ref id, 0, 0, null, ref size);
        if (size < 2) return id.ToString();
        var buffer = new byte[size];
        if (PowerReadFriendlyName(0, ref id, 0, 0, buffer, ref size) != 0) return id.ToString();
        return Encoding.Unicode.GetString(buffer, 0, (int)size).TrimEnd('\0');
    }

    /// <summary>Krótka nazwa na przycisk: wbudowane plany mają długie nazwy systemowe.</summary>
    public static string ShortName(Plan plan)
    {
        if (plan.Name == QuietName) return "Cichy";
        if (plan.Id == Balanced) return "Balans";
        if (plan.Id == HighPerformance) return "Wydajny";
        if (plan.Id == PowerSaver) return "Oszczędny";
        if (plan.Id == Ultimate) return "Maksymalny";
        return plan.Name;
    }

    /// <summary>Kolejność na przełączniku: od najcichszego do najszybszego, plany użytkownika na końcu.</summary>
    public static int Rank(Plan plan)
    {
        if (plan.Name == QuietName) return 0;
        if (plan.Id == PowerSaver) return 1;
        if (plan.Id == Balanced) return 2;
        if (plan.Id == HighPerformance) return 3;
        if (plan.Id == Ultimate) return 4;
        return 5;
    }

    public static Plan? Quiet => List().FirstOrDefault(p => p.Name == QuietName);

    /// <summary>
    /// Tworzy plan „Cichy" (jeśli go jeszcze nie ma): kopia planu zrównoważonego z wyłączonym podbijaniem taktowania,
    /// procesorem ograniczonym do 99% i pasywnym chłodzeniem. Czasy usypiania i wygaszania ekranu zostają jak w oryginale.
    /// </summary>
    public static Plan? EnsureQuiet()
    {
        if (Quiet is { } existing) return existing;
        var plans = List();
        var source = plans.Any(p => p.Id == Balanced) ? Balanced : Active;
        if (source == Guid.Empty) return null;

        nint destination = 0;
        if (PowerDuplicateScheme(0, ref source, ref destination) != 0 || destination == 0) return null;
        Guid id;
        try { id = Marshal.PtrToStructure<Guid>(destination); }
        finally { LocalFree(destination); }

        byte[] name = Encoding.Unicode.GetBytes(QuietName + "\0");
        byte[] description = Encoding.Unicode.GetBytes("Bez podbijania taktowania procesora: niższe temperatury i cichsze wentylatory. Utworzony przez Wyspę.\0");
        PowerWriteFriendlyName(0, ref id, 0, 0, name, (uint)name.Length);
        PowerWriteDescription(0, ref id, 0, 0, description, (uint)description.Length);
        var sub = SubProcessor;
        foreach (var (setting, value) in new[] { (MaxProcessorState, 99u), (BoostMode, 0u), (CoolingPolicy, 0u) })
        {
            var s = setting;
            PowerWriteACValueIndex(0, ref id, ref sub, ref s, value);
            PowerWriteDCValueIndex(0, ref id, ref sub, ref s, value);
        }
        return new Plan(id, QuietName);
    }
}
