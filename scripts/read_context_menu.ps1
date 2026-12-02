# Builds the same right-click menu File Explorer builds for a file (the classic
# menu, i.e. "Show more options" on Windows 11) and prints its entries,
# including submenus. Nothing is shown on screen and nothing is invoked.
param([Parameter(Mandatory)][string[]]$Path, [string]$Filter = 'RightClick Convert')

Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public static class ShellMenu {
    [ComImport, Guid("000214E6-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IShellFolder {
        void ParseDisplayName(IntPtr hwnd, IntPtr pbc, [MarshalAs(UnmanagedType.LPWStr)] string name, out uint eaten, out IntPtr ppidl, ref uint attrs);
        void EnumObjects(IntPtr hwnd, int flags, out IntPtr ppenum);
        void BindToObject(IntPtr pidl, IntPtr pbc, ref Guid riid, out IntPtr ppv);
        void BindToStorage(IntPtr pidl, IntPtr pbc, ref Guid riid, out IntPtr ppv);
        [PreserveSig] int CompareIDs(IntPtr lParam, IntPtr pidl1, IntPtr pidl2);
        void CreateViewObject(IntPtr hwnd, ref Guid riid, out IntPtr ppv);
        void GetAttributesOf(uint cidl, [MarshalAs(UnmanagedType.LPArray)] IntPtr[] apidl, ref uint rgf);
        void GetUIObjectOf(IntPtr hwnd, uint cidl, [MarshalAs(UnmanagedType.LPArray)] IntPtr[] apidl, ref Guid riid, IntPtr reserved, [MarshalAs(UnmanagedType.Interface)] out object ppv);
    }
    [ComImport, Guid("000214E4-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IContextMenu {
        [PreserveSig] int QueryContextMenu(IntPtr hmenu, uint indexMenu, uint idCmdFirst, uint idCmdLast, uint uFlags);
        void InvokeCommand(IntPtr pici);
        void GetCommandString(UIntPtr idCmd, uint uType, IntPtr reserved, IntPtr name, uint cch);
    }
    [ComImport, Guid("000214F4-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IContextMenu2 {
        [PreserveSig] int QueryContextMenu(IntPtr hmenu, uint indexMenu, uint idCmdFirst, uint idCmdLast, uint uFlags);
        void InvokeCommand(IntPtr pici);
        void GetCommandString(UIntPtr idCmd, uint uType, IntPtr reserved, IntPtr name, uint cch);
        [PreserveSig] int HandleMenuMsg(uint uMsg, IntPtr wParam, IntPtr lParam);
    }
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)] static extern int SHParseDisplayName(string name, IntPtr pbc, out IntPtr pidl, uint sfgaoIn, out uint sfgaoOut);
    [DllImport("shell32.dll")] static extern int SHBindToParent(IntPtr pidl, ref Guid riid, [MarshalAs(UnmanagedType.Interface)] out IShellFolder ppv, out IntPtr ppidlLast);
    [DllImport("user32.dll")] static extern IntPtr CreatePopupMenu();
    [DllImport("user32.dll")] static extern bool DestroyMenu(IntPtr h);
    [DllImport("user32.dll")] static extern int GetMenuItemCount(IntPtr h);
    [DllImport("user32.dll")] static extern IntPtr GetSubMenu(IntPtr h, int pos);
    [DllImport("user32.dll")] static extern uint GetMenuState(IntPtr h, uint id, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetMenuString(IntPtr h, uint item, StringBuilder s, int max, uint flags);
    [DllImport("ole32.dll")] static extern void CoTaskMemFree(IntPtr p);

    const uint MF_BYPOSITION = 0x400, MF_SEPARATOR = 0x800;
    const uint WM_INITMENUPOPUP = 0x0117;

    static void Dump(IntPtr menu, int depth, List<string> lines, IContextMenu2 cm2) {
        int n = GetMenuItemCount(menu);
        for (int i = 0; i < n; i++) {
            // For a submenu, GetMenuState puts the item count in the high byte,
            // which can look like the separator flag: check for a submenu first.
            IntPtr sub = GetSubMenu(menu, i);
            uint state = GetMenuState(menu, (uint)i, MF_BYPOSITION);
            if (sub == IntPtr.Zero && (state & MF_SEPARATOR) != 0) { lines.Add(new string(' ', depth * 4) + "--------"); continue; }
            var sb = new StringBuilder(260);
            GetMenuString(menu, (uint)i, sb, 260, MF_BYPOSITION);
            lines.Add(new string(' ', depth * 4) + sb.ToString().Replace("&", "") + (sub != IntPtr.Zero ? "  >" : ""));
            if (sub != IntPtr.Zero) {
                // Submenus are filled in lazily, when they are about to open.
                if (cm2 != null) cm2.HandleMenuMsg(WM_INITMENUPOPUP, sub, (IntPtr)i);
                Dump(sub, depth + 1, lines, cm2);
            }
        }
    }

    public static string[] Read(string[] paths, bool extended) {
        var lines = new List<string>();
        var pidls = new List<IntPtr>();
        var children = new List<IntPtr>();
        IShellFolder parent = null;
        Guid iidFolder = new Guid("000214E6-0000-0000-C000-000000000046");
        foreach (var p in paths) {
            IntPtr pidl; uint attrs;
            int hr = SHParseDisplayName(p, IntPtr.Zero, out pidl, 0, out attrs);
            if (hr != 0) throw new Exception("cannot parse " + p);
            pidls.Add(pidl);
            IShellFolder f; IntPtr last;
            SHBindToParent(pidl, ref iidFolder, out f, out last);
            if (parent == null) parent = f;
            children.Add(last);
        }
        Guid iidMenu = new Guid("000214E4-0000-0000-C000-000000000046");
        object obj;
        parent.GetUIObjectOf(IntPtr.Zero, (uint)children.Count, children.ToArray(), ref iidMenu, IntPtr.Zero, out obj);
        var cm = (IContextMenu)obj;
        var cm2 = obj as IContextMenu2;
        IntPtr menu = CreatePopupMenu();
        cm.QueryContextMenu(menu, 0, 1, 0x7FFF, extended ? 0x100u : 0u);
        Dump(menu, 0, lines, cm2);
        DestroyMenu(menu);
        foreach (var p in pidls) CoTaskMemFree(p);
        return lines.ToArray();
    }
}
'@

$lines = [ShellMenu]::Read($Path, $false)
if ($Filter) {
  # Print the matching entry and everything nested under it.
  $on = $false
  foreach ($l in $lines) {
    $indent = $l.Length - $l.TrimStart().Length
    if ($l -match $Filter -and $indent -eq 0) { $on = $true; $l; continue }
    if ($on) { if ($indent -gt 0) { $l } else { $on = $false } }
  }
  if (-not ($lines -match $Filter)) { "NOT FOUND. Top-level entries: " + (($lines | Where-Object { $_ -notmatch '^\s' -and $_ -notmatch '^-' }) -join ' | ') }
} else { $lines }
