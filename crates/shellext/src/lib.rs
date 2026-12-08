//! RightClick Convert's entry in File Explorer's Windows 11 right-click menu.
//!
//! Explorer loads this small library in a separate helper process (never
//! inside Explorer itself), asks it what to show for the selected files, and
//! tells it which entry was clicked. All it ever does in response is start
//! `rightclick-convert.exe` with the list of files.

#![allow(non_snake_case)]

use rcc_catalog::{
    compress_target, ext_of, kind_of, shell_class, shell_clsid, shell_compress_clsid, shell_tools_clsid, targets_for_ext, targets_for_kind, tool_menu,
    tools_ext, Kind, ShellClass, ToolAction,
};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, AtomicPtr, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use windows::core::{implement, Interface, Ref, BOOL, GUID, HRESULT, HSTRING, PWSTR};
use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_NOTIMPL, E_POINTER, HINSTANCE, HMODULE, S_FALSE, S_OK};
use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx, IClassFactory, IClassFactory_Impl};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::UI::Shell::{
    IEnumExplorerCommand, IEnumExplorerCommand_Impl, IExplorerCommand, IExplorerCommand_Impl, IShellItemArray, SHStrDupW,
    SIGDN_FILESYSPATH,
};

const ECS_ENABLED: u32 = 0;
const ECS_HIDDEN: u32 = 2;
const ECF_DEFAULT: u32 = 0;
const ECF_HASSUBCOMMANDS: u32 = 1;
const ECF_ISSEPARATOR: u32 = 8;

static MODULE: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static OBJECTS: AtomicIsize = AtomicIsize::new(0);

/// Counts live COM objects so Windows knows when the library can be unloaded.
struct Alive;
impl Alive {
    fn new() -> Alive {
        OBJECTS.fetch_add(1, Ordering::SeqCst);
        Alive
    }
}
impl Drop for Alive {
    fn drop(&mut self) {
        OBJECTS.fetch_sub(1, Ordering::SeqCst);
    }
}

fn install_dir() -> PathBuf {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetModuleFileNameW(Some(HMODULE(MODULE.load(Ordering::SeqCst))), &mut buf) } as usize;
    let path = PathBuf::from(String::from_utf16_lossy(&buf[..n]));
    path.parent().map(Path::to_path_buf).unwrap_or_default()
}

/// Installed from the Microsoft Store (or its test layout, marked by store.mode).
fn store() -> bool {
    static STORE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *STORE.get_or_init(|| {
        let dir = install_dir();
        dir.join("store.mode").exists() || dir.to_string_lossy().to_ascii_lowercase().contains(r"\windowsapps\")
    })
}

fn dup(text: &str) -> windows::core::Result<PWSTR> {
    unsafe { SHStrDupW(&HSTRING::from(text)) }
}

/// File-system paths of the selection, at most `limit` of them.
fn paths_of(items: &IShellItemArray, limit: u32) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let count = items.GetCount().unwrap_or(0).min(limit);
        for i in 0..count {
            let Ok(item) = items.GetItemAt(i) else { continue };
            if let Ok(name) = item.GetDisplayName(SIGDN_FILESYSPATH) {
                if let Ok(s) = name.to_string() {
                    out.push(s);
                }
                CoTaskMemFree(Some(name.0 as *const c_void));
            }
        }
    }
    out
}

/// What the selection looks like, as far as the menu cares.
#[derive(Clone)]
struct Shape {
    /// `None` when the selection mixes kinds (or holds nothing we convert).
    kind: Option<Kind>,
    /// Set when every file has the same extension.
    single_ext: Option<String>,
    count: usize,
    compressible: bool,
    /// Every file is a picture the image tools can open.
    all_pictures: bool,
}

fn shape_of(paths: &[String], total: usize) -> Shape {
    let mut kind: Option<Kind> = None;
    let mut mixed = false;
    let mut exts: Vec<String> = Vec::new();
    let mut compressible = false;
    let mut all_pictures = !paths.is_empty();
    for p in paths {
        let path = Path::new(p);
        let ext = ext_of(path);
        match (kind_of(path), kind) {
            (Some(k), None) if !mixed => kind = Some(k),
            (Some(k), Some(seen)) if k == seen => {}
            _ => mixed = true,
        }
        compressible |= compress_target(&ext).is_some();
        all_pictures &= tools_ext(&ext);
        if !exts.contains(&ext) {
            exts.push(ext);
        }
    }
    Shape {
        kind: if mixed { None } else { kind },
        single_ext: if exts.len() == 1 { exts.pop() } else { None },
        count: total,
        compressible,
        all_pictures,
    }
}

#[derive(Clone)]
enum Action {
    Target { id: &'static str, label: &'static str },
    Combine(&'static str),
    Options,
    /// Compress at a fixed strength: `(command, label)`.
    Squeeze(&'static str, &'static str),
    /// Open RightClick Convert to fit the selection under a size.
    ToSize,
    /// An image tool: starts straight away, or opens the window to ask for
    /// a size.
    Tool(ToolAction),
    Separator,
}

/// The "Compress" submenu.
fn compress_actions() -> Vec<Action> {
    vec![
        Action::Squeeze("compress-light", "Light"),
        Action::Squeeze("compress", "Balanced"),
        Action::Squeeze("compress-max", "Max"),
        Action::Separator,
        Action::ToSize,
    ]
}

/// The "Image Tools" flyout. One flat list (Windows 11 draws only one level
/// below an entry), with a line between each group of tools.
fn tool_list() -> Vec<Action> {
    let mut list = Vec::new();
    let mut last = None;
    // Read each time the menu opens, so adding the AI tools shows at once.
    for t in tool_menu(rcc_catalog::addon().on) {
        if last.is_some_and(|g| g != t.group) {
            list.push(Action::Separator);
        }
        last = Some(t.group);
        list.push(Action::Tool(t));
    }
    list
}

/// The flyout of "Convert": the formats, then the extras. Windows 11's menu
/// draws only one level below an entry, so this list must stay flat. With a
/// known selection the list is exact; with none (Explorer did not say) it
/// falls back to everything for the file kind.
fn actions(kind_hint: Option<Kind>, shape: Option<&Shape>) -> Vec<Action> {
    let kind = match shape {
        Some(s) => s.kind,
        None => kind_hint,
    };
    let mut list: Vec<Action> = Vec::new();
    if let Some(kind) = kind {
        let targets = match shape.and_then(|s| s.single_ext.as_deref()) {
            Some(ext) => targets_for_ext(ext),
            None => targets_for_kind(kind),
        };
        for t in targets {
            list.push(Action::Target { id: t.id, label: t.label });
        }
        if shape.map(|s| s.count > 1).unwrap_or(true) {
            let combine = match kind {
                Kind::Image => Some("Combine into one PDF"),
                Kind::Pdf => Some("Merge into one PDF"),
                Kind::Audio => Some("Join into one track"),
                _ => None,
            };
            if let Some(label) = combine {
                list.push(Action::Separator);
                list.push(Action::Combine(label));
            }
        }
        list.push(Action::Separator);
    }
    list.push(Action::Options);
    list
}

fn launch(flags: &[&str], paths: &[String]) -> windows::core::Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let list = std::env::temp_dir().join(format!(
        "rcc-menu-{}-{}.txt",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::write(&list, paths.join("\n")).map_err(|_| windows::core::Error::from(E_FAIL))?;
    std::process::Command::new(install_dir().join("rightclick-convert.exe"))
        .args(flags)
        .arg("--list")
        .arg(&list)
        .spawn()
        .map_err(|_| windows::core::Error::from(E_FAIL))?;
    Ok(())
}

type Seen = Arc<Mutex<Option<Vec<String>>>>;

fn remember(seen: &Seen, items: Ref<IShellItemArray>) -> Option<(Vec<String>, usize)> {
    let items = items.as_ref()?;
    let total = unsafe { items.GetCount().unwrap_or(0) } as usize;
    let sample = paths_of(items, 200);
    if sample.is_empty() {
        return None;
    }
    *seen.lock().unwrap_or_else(|e| e.into_inner()) = Some(sample.clone());
    Some((sample, total))
}

// ------------------------------------------------------------- root entry

#[implement(IExplorerCommand)]
struct Root {
    /// Which of the two entries this is, and for what kind of file.
    class: ShellClass,
    /// File kind this entry was registered for; `None` for folders.
    kind: Option<Kind>,
    seen: Seen,
    shape: Mutex<Option<Shape>>,
    _alive: Alive,
}

impl Root_Impl {
    fn compressing(&self) -> bool {
        matches!(self.class, ShellClass::Compress(_))
    }
    fn tools(&self) -> bool {
        matches!(self.class, ShellClass::Tools)
    }
    fn note(&self, items: Ref<IShellItemArray>) {
        if let Some((sample, total)) = remember(&self.seen, items) {
            *self.shape.lock().unwrap_or_else(|e| e.into_inner()) = Some(shape_of(&sample, total));
        }
    }
}

impl IExplorerCommand_Impl for Root_Impl {
    fn GetTitle(&self, items: Ref<IShellItemArray>) -> windows::core::Result<PWSTR> {
        self.note(items);
        dup(if self.tools() {
            "Image Tools"
        } else if self.compressing() {
            "Compress"
        } else if self.kind.is_none() {
            // Folders open the app. The Store copy's entries sit under a
            // "RightClick Convert" group already, so say what it does.
            if store() { "Open in RightClick Convert" } else { "RightClick Convert" }
        } else {
            "Convert"
        })
    }
    fn GetIcon(&self, items: Ref<IShellItemArray>) -> windows::core::Result<PWSTR> {
        self.note(items);
        let file = if self.tools() {
            "tools.ico"
        } else if self.compressing() {
            "compress.ico"
        } else {
            "icon.ico"
        };
        dup(&install_dir().join(file).to_string_lossy())
    }
    fn GetToolTip(&self, _items: Ref<IShellItemArray>) -> windows::core::Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }
    fn GetCanonicalName(&self) -> windows::core::Result<GUID> {
        Ok(GUID::from_u128(match self.class {
            ShellClass::Convert(kind) => shell_clsid(kind),
            ShellClass::Compress(kind) => shell_compress_clsid(kind),
            ShellClass::Tools => shell_tools_clsid(),
        }))
    }
    fn GetState(&self, items: Ref<IShellItemArray>, _slow: BOOL) -> windows::core::Result<u32> {
        self.note(items);
        // Image tools only make sense when everything selected is a picture.
        if self.tools() {
            if let Some(shape) = self.shape.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                if !shape.all_pictures {
                    return Ok(ECS_HIDDEN);
                }
            }
        }
        // Nothing in the selection can be made smaller: no Compress entry.
        if self.compressing() {
            if let Some(shape) = self.shape.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                if !shape.compressible {
                    return Ok(ECS_HIDDEN);
                }
            }
        }
        Ok(ECS_ENABLED)
    }
    fn Invoke(&self, items: Ref<IShellItemArray>, _ctx: Ref<IBindCtx>) -> windows::core::Result<()> {
        // Only reached for folders (files open the flyout instead).
        let paths = match items.as_ref() {
            Some(a) => paths_of(a, u32::MAX),
            None => self.seen.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default(),
        };
        launch(&["--open"], &paths)
    }
    fn GetFlags(&self) -> windows::core::Result<u32> {
        Ok(if self.kind.is_some() { ECF_HASSUBCOMMANDS } else { ECF_DEFAULT })
    }
    fn EnumSubCommands(&self) -> windows::core::Result<IEnumExplorerCommand> {
        if self.kind.is_none() {
            return Err(E_NOTIMPL.into());
        }
        let shape = self.shape.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let list = if self.tools() {
            tool_list()
        } else if self.compressing() {
            compress_actions()
        } else {
            actions(self.kind, shape.as_ref())
        };
        let commands: Vec<IExplorerCommand> = list
            .into_iter()
            .map(|action| Sub { action, seen: self.seen.clone(), _alive: Alive::new() }.into())
            .collect();
        Ok(Enum { commands, next: AtomicUsize::new(0), _alive: Alive::new() }.into())
    }
}

// ----------------------------------------------------------- flyout entry

#[implement(IExplorerCommand)]
struct Sub {
    action: Action,
    seen: Seen,
    _alive: Alive,
}

impl IExplorerCommand_Impl for Sub_Impl {
    fn GetTitle(&self, _items: Ref<IShellItemArray>) -> windows::core::Result<PWSTR> {
        dup(match &self.action {
            Action::Target { label, .. } => label,
            Action::Combine(label) => label,
            Action::Options => "More options\u{2026}",
            Action::Squeeze(_, label) => label,
            Action::ToSize => "To a specific size\u{2026}",
            Action::Tool(t) => t.flat,
            Action::Separator => "",
        })
    }
    fn GetIcon(&self, _items: Ref<IShellItemArray>) -> windows::core::Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }
    fn GetToolTip(&self, _items: Ref<IShellItemArray>) -> windows::core::Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }
    fn GetCanonicalName(&self) -> windows::core::Result<GUID> {
        Ok(GUID::zeroed())
    }
    fn GetState(&self, _items: Ref<IShellItemArray>, _slow: BOOL) -> windows::core::Result<u32> {
        Ok(ECS_ENABLED)
    }
    fn Invoke(&self, items: Ref<IShellItemArray>, _ctx: Ref<IBindCtx>) -> windows::core::Result<()> {
        let mut paths = items.as_ref().map(|a| paths_of(a, u32::MAX)).unwrap_or_default();
        if paths.is_empty() {
            paths = self.seen.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
        }
        match &self.action {
            Action::Target { id, .. } => launch(&["--quick", id], &paths),
            Action::Combine(_) => launch(&["--quick", "combine"], &paths),
            Action::Options => launch(&["--open"], &paths),
            Action::Squeeze(command, _) => launch(&["--quick", command], &paths),
            Action::ToSize => launch(&["--open", "--target-size"], &paths),
            Action::Tool(t) if t.opens_app => launch(&["--open", "--tool", t.id], &paths),
            Action::Tool(t) => launch(&["--quick", t.id], &paths),
            Action::Separator => Ok(()),
        }
    }
    fn GetFlags(&self) -> windows::core::Result<u32> {
        Ok(if matches!(self.action, Action::Separator) { ECF_ISSEPARATOR } else { ECF_DEFAULT })
    }
    fn EnumSubCommands(&self) -> windows::core::Result<IEnumExplorerCommand> {
        Err(E_NOTIMPL.into())
    }
}

// -------------------------------------------------------------- enumerator

#[implement(IEnumExplorerCommand)]
struct Enum {
    commands: Vec<IExplorerCommand>,
    next: AtomicUsize,
    _alive: Alive,
}

impl IEnumExplorerCommand_Impl for Enum_Impl {
    fn Next(&self, count: u32, out: *mut Option<IExplorerCommand>, fetched: *mut u32) -> HRESULT {
        if out.is_null() {
            return E_POINTER;
        }
        let mut given = 0u32;
        while given < count {
            let i = self.next.load(Ordering::SeqCst);
            let Some(cmd) = self.commands.get(i) else { break };
            unsafe { out.add(given as usize).write(Some(cmd.clone())) };
            self.next.store(i + 1, Ordering::SeqCst);
            given += 1;
        }
        if !fetched.is_null() {
            unsafe { *fetched = given };
        }
        if given == count {
            S_OK
        } else {
            S_FALSE
        }
    }
    fn Skip(&self, count: u32) -> windows::core::Result<()> {
        self.next.fetch_add(count as usize, Ordering::SeqCst);
        Ok(())
    }
    fn Reset(&self) -> windows::core::Result<()> {
        self.next.store(0, Ordering::SeqCst);
        Ok(())
    }
    fn Clone(&self) -> windows::core::Result<IEnumExplorerCommand> {
        Ok(Enum {
            commands: self.commands.clone(),
            next: AtomicUsize::new(self.next.load(Ordering::SeqCst)),
            _alive: Alive::new(),
        }
        .into())
    }
}

// ------------------------------------------------------------ COM plumbing

#[implement(IClassFactory)]
struct Factory {
    class: ShellClass,
    _alive: Alive,
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<windows::core::IUnknown>, iid: *const GUID, object: *mut *mut c_void) -> windows::core::Result<()> {
        if object.is_null() || iid.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *object = std::ptr::null_mut() };
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let root: IExplorerCommand = Root {
            class: self.class,
            kind: match self.class {
                ShellClass::Convert(kind) => kind,
                ShellClass::Compress(kind) => Some(kind),
                ShellClass::Tools => Some(Kind::Image),
            },
            seen: Arc::new(Mutex::new(None)),
            shape: Mutex::new(None),
            _alive: Alive::new(),
        }
        .into();
        unsafe { root.query(iid, object).ok() }
    }
    fn LockServer(&self, lock: BOOL) -> windows::core::Result<()> {
        if lock.as_bool() {
            OBJECTS.fetch_add(1, Ordering::SeqCst);
        } else {
            OBJECTS.fetch_sub(1, Ordering::SeqCst);
        }
        Ok(())
    }
}

#[no_mangle]
extern "system" fn DllMain(module: HINSTANCE, reason: u32, _reserved: *mut c_void) -> BOOL {
    if reason == 1 {
        // DLL_PROCESS_ATTACH
        MODULE.store(module.0, Ordering::SeqCst);
    }
    BOOL(1)
}

#[no_mangle]
extern "system" fn DllGetClassObject(clsid: *const GUID, iid: *const GUID, object: *mut *mut c_void) -> HRESULT {
    if clsid.is_null() || iid.is_null() || object.is_null() {
        return E_POINTER;
    }
    unsafe { *object = std::ptr::null_mut() };
    let wanted = unsafe { (*clsid).to_u128() };
    let Some(class) = shell_class(wanted) else {
        return CLASS_E_CLASSNOTAVAILABLE;
    };
    let factory: IClassFactory = Factory { class, _alive: Alive::new() }.into();
    unsafe { factory.query(iid, object) }
}

#[no_mangle]
extern "system" fn DllCanUnloadNow() -> HRESULT {
    if OBJECTS.load(Ordering::SeqCst) <= 0 {
        S_OK
    } else {
        S_FALSE
    }
}
