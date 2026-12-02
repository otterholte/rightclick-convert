//! Loads rcc_shell.dll the way Explorer's helper process does and prints the
//! menu it offers for the files given on the command line. Nothing is invoked.
//!   cargo run --release -p rcc-shell --example probe -- <dll> <kind 0-7> FILES...

use std::ffi::c_void;
use windows::core::{Interface, GUID, HRESULT, HSTRING, PCSTR};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, IBindCtx, IClassFactory, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Shell::{
    IExplorerCommand, IShellItem, IShellItemArray, SHCreateItemFromParsingName, SHCreateShellItemArrayFromIDLists,
    SHGetIDListFromObject,
};

type GetClassObject = unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT;

fn text(p: windows::core::Result<windows::core::PWSTR>) -> String {
    match p {
        Ok(p) => unsafe {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as *const c_void));
            s
        },
        Err(e) => format!("<{:#x}>", e.code().0),
    }
}

fn main() -> windows::core::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dll, kind, files) = (&args[0], args[1].parse::<u128>().unwrap(), &args[2..]);
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let clsid = GUID::from_u128(0x6D0A7F51_3C2E_4B8A_9E41_5A1B6F2C7D00 + kind);
        let root: IExplorerCommand = if dll == "com" {
            // The registered package, in Windows' own helper process: exactly
            // what Explorer does.
            windows::Win32::System::Com::CoCreateInstance(&clsid, None, windows::Win32::System::Com::CLSCTX_LOCAL_SERVER)?
        } else {
            let lib = LoadLibraryW(&HSTRING::from(dll.as_str()))?;
            let entry = GetProcAddress(lib, PCSTR(b"DllGetClassObject\0".as_ptr())).expect("export missing");
            let get: GetClassObject = std::mem::transmute(entry);
            let mut raw = std::ptr::null_mut();
            get(&clsid, &IClassFactory::IID, &mut raw).ok()?;
            let factory = IClassFactory::from_raw(raw);
            factory.CreateInstance(None)?
        };

        let mut pidls = Vec::new();
        for f in files {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(f.as_str()), None)?;
            pidls.push(SHGetIDListFromObject(&item)? as *const _);
        }
        let items: Option<IShellItemArray> = if pidls.is_empty() { None } else { Some(SHCreateShellItemArrayFromIDLists(&pidls)?) };

        println!("title : {}", text(root.GetTitle(items.as_ref())));
        println!("icon  : {}", text(root.GetIcon(items.as_ref())));
        println!("state : {:?}  flags: {:?}", root.GetState(items.as_ref(), false), root.GetFlags());
        fn walk(cmd: &IExplorerCommand, items: Option<&IShellItemArray>, depth: usize) {
            let Ok(subs) = (unsafe { cmd.EnumSubCommands() }) else { return };
            loop {
                let mut one = [None];
                let mut got = 0;
                let _ = unsafe { subs.Next(&mut one, Some(&mut got)) };
                if got == 0 {
                    break;
                }
                let sub = one[0].take().unwrap();
                let flags = unsafe { sub.GetFlags() }.unwrap_or(0);
                let pad = "    ".repeat(depth);
                if flags & 8 != 0 {
                    println!("{pad}--------");
                } else {
                    println!("{pad}{}{}", text(unsafe { sub.GetTitle(items) }), if flags & 1 != 0 { "  >" } else { "" });
                    if flags & 1 != 0 {
                        walk(&sub, items, depth + 1);
                    }
                }
            }
        }
        walk(&root, items.as_ref(), 1);
        let _: Option<IBindCtx> = None;
    }
    Ok(())
}
