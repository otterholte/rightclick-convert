# Lists desktop icons with their positions, and can place one icon directly
# below another using the shell's own positioning call (no mouse input).
#   desktop_icon.ps1                       # list
#   desktop_icon.ps1 -Move RightClick Convert -Below Halo
param([string]$Move, [string]$Below)

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public static class DesktopIcons {
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }

    [ComImport, Guid("6D5140C1-7436-11CE-8034-00AA006009FA"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IServiceProvider {
        [PreserveSig] int QueryService(ref Guid service, ref Guid riid, [MarshalAs(UnmanagedType.IUnknown)] out object ppv);
    }
    [ComImport, Guid("000214E2-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IShellBrowser {
        void GetWindow(out IntPtr hwnd);
        void ContextSensitiveHelp(bool f);
        void InsertMenusSB(IntPtr h, IntPtr w);
        void SetMenuSB(IntPtr a, IntPtr b, IntPtr c);
        void RemoveMenusSB(IntPtr h);
        void SetStatusTextSB(IntPtr t);
        void EnableModelessSB(bool f);
        void TranslateAcceleratorSB(IntPtr msg, ushort id);
        void BrowseObject(IntPtr pidl, uint flags);
        void GetViewStateStream(uint mode, out IntPtr stm);
        void GetControlWindow(uint id, out IntPtr hwnd);
        void SendControlMsg(uint id, uint msg, IntPtr w, IntPtr l, out IntPtr ret);
        void QueryActiveShellView([MarshalAs(UnmanagedType.IUnknown)] out object view);
    }
    [ComImport, Guid("CDE725B0-CCC9-4519-917E-325D72FAB4CE"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IFolderView {
        void GetCurrentViewMode(out uint mode);
        void SetCurrentViewMode(uint mode);
        void GetFolder(ref Guid riid, [MarshalAs(UnmanagedType.IUnknown)] out object ppv);
        void Item(int index, out IntPtr pidl);
        void ItemCount(uint flags, out int count);
        void Items(uint flags, ref Guid riid, [MarshalAs(UnmanagedType.IUnknown)] out object ppv);
        void GetSelectionMarkedItem(out int i);
        void GetFocusedItem(out int i);
        void GetItemPosition(IntPtr pidl, out POINT pt);
        void GetSpacing(out POINT pt);
        void GetDefaultSpacing(out POINT pt);
        [PreserveSig] int GetAutoArrange();
        void SelectItem(int item, uint flags);
        void SelectAndPositionItems(uint cidl, [MarshalAs(UnmanagedType.LPArray)] IntPtr[] apidl, [MarshalAs(UnmanagedType.LPArray)] POINT[] apt, uint flags);
    }
    [DllImport("shell32.dll")] static extern int SHGetNameFromIDList(IntPtr pidl, uint sigdn, out IntPtr name);
    [DllImport("ole32.dll")] static extern void CoTaskMemFree(IntPtr p);

    public class Icon { public string Name; public int X, Y; }

    static IFolderView View(object desktop) {
        Guid sid = new Guid("4C96BE40-915C-11CF-99D3-00AA004AE837");
        Guid iid = new Guid("000214E2-0000-0000-C000-000000000046");
        object browser;
        int hr = ((IServiceProvider)desktop).QueryService(ref sid, ref iid, out browser);
        if (hr != 0) throw new Exception("desktop browser not available");
        object view;
        ((IShellBrowser)browser).QueryActiveShellView(out view);
        return (IFolderView)view;
    }

    static string NameOf(IntPtr pidl) {
        IntPtr p;
        if (SHGetNameFromIDList(pidl, 0, out p) != 0) return "";
        string s = Marshal.PtrToStringUni(p);
        CoTaskMemFree(p);
        return s;
    }

    public static bool AutoArrange(object desktop) { return View(desktop).GetAutoArrange() == 0; }

    public static int[] Spacing(object desktop) { POINT p; View(desktop).GetSpacing(out p); return new[] { p.X, p.Y }; }

    public static List<Icon> List(object desktop) {
        var v = View(desktop);
        int n; v.ItemCount(2, out n);
        var list = new List<Icon>();
        for (int i = 0; i < n; i++) {
            IntPtr pidl; v.Item(i, out pidl);
            POINT pt; v.GetItemPosition(pidl, out pt);
            list.Add(new Icon { Name = NameOf(pidl), X = pt.X, Y = pt.Y });
            CoTaskMemFree(pidl);
        }
        return list;
    }

    public static bool MoveTo(object desktop, string name, int x, int y) {
        var v = View(desktop);
        int n; v.ItemCount(2, out n);
        for (int i = 0; i < n; i++) {
            IntPtr pidl; v.Item(i, out pidl);
            if (string.Equals(NameOf(pidl), name, StringComparison.OrdinalIgnoreCase)) {
                v.SelectAndPositionItems(1, new[] { pidl }, new[] { new POINT { X = x, Y = y } }, 0x80);
                CoTaskMemFree(pidl);
                return true;
            }
            CoTaskMemFree(pidl);
        }
        return false;
    }
}
'@

$windows = (New-Object -ComObject Shell.Application).Windows()
$hwnd = 0
$desktop = $windows.FindWindowSW(0, $null, 8, [ref]$hwnd, 1)
$icons = [DesktopIcons]::List($desktop)
$spacing = [DesktopIcons]::Spacing($desktop)
"auto-arrange: " + [DesktopIcons]::AutoArrange($desktop) + " | grid spacing: $($spacing[0]) x $($spacing[1]) | icons: $($icons.Count)"

if (-not $Move) {
    $icons | Sort-Object X, Y | ForEach-Object { "{0,5},{1,5}  {2}" -f $_.X, $_.Y, $_.Name }
    return
}
$anchor = $icons | Where-Object Name -eq $Below | Select-Object -First 1
$mine = $icons | Where-Object Name -eq $Move | Select-Object -First 1
if (-not $anchor) { "No desktop icon named '$Below'."; return }
if (-not $mine) { "No desktop icon named '$Move'."; return }
$x = $anchor.X; $y = $anchor.Y + $spacing[1]
$taken = $icons | Where-Object { $_.Name -ne $Move -and [Math]::Abs($_.X - $x) -lt ($spacing[0] / 2) -and [Math]::Abs($_.Y - $y) -lt ($spacing[1] / 2) }
if ($taken) { "The spot below $Below is taken by '$($taken.Name)'. Nothing moved."; return }
"$Below is at $($anchor.X),$($anchor.Y); $Move was at $($mine.X),$($mine.Y); moving it to $x,$y"
[void][DesktopIcons]::MoveTo($desktop, $Move, $x, $y)
$after = [DesktopIcons]::List($desktop) | Where-Object Name -eq $Move
"$Move is now at $($after.X),$($after.Y)"
