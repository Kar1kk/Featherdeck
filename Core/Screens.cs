using System.Runtime.InteropServices;

namespace Wyspa.Core;

internal sealed record ScreenInfo(string Device, Native.RECT Bounds, Native.RECT Work, bool Primary, double DpiScale)
{
    public string Label => (Primary ? Loc.T("Główny") : Device.Replace(@"\\.\", "")) + $" ({Bounds.Width}×{Bounds.Height})";
}

internal static class Screens
{
    public static List<ScreenInfo> All()
    {
        var list = new List<ScreenInfo>();
        Native.EnumDisplayMonitors(0, 0, (hMon, _, _, _) =>
        {
            var mi = new Native.MONITORINFOEX { cbSize = Marshal.SizeOf<Native.MONITORINFOEX>() };
            if (Native.GetMonitorInfo(hMon, ref mi))
            {
                double scale = 1;
                if (Native.GetDpiForMonitor(hMon, 0, out uint dx, out _) == 0 && dx > 0) scale = dx / 96.0;
                list.Add(new ScreenInfo(mi.szDevice, mi.rcMonitor, mi.rcWork, (mi.dwFlags & 1) != 0, scale));
            }
            return true;
        }, 0);
        return list;
    }

    /// <summary>Monitor o podanej nazwie, a gdy go nie ma – główny.</summary>
    public static ScreenInfo Pick(string device)
    {
        var all = All();
        return all.FirstOrDefault(s => s.Device == device && device.Length > 0)
            ?? all.FirstOrDefault(s => s.Primary)
            ?? all.FirstOrDefault()
            ?? new ScreenInfo("", new Native.RECT { Right = 1920, Bottom = 1080 }, new Native.RECT { Right = 1920, Bottom = 1032 }, true, 1);
    }
}
