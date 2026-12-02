fn main() {
    println!("cargo:rerun-if-changed=payload/payload.zip");
    println!("cargo:rerun-if-changed=setup.manifest");
    let mut res = tauri_winres::WindowsResource::new();
    res.set_icon("../app/icons/icon.ico");
    // "asInvoker" matters: Windows assumes anything called "setup" needs
    // administrator rights unless the program says otherwise.
    res.set_manifest_file("setup.manifest");
    res.set("ProductName", "RightClick Convert");
    res.set("FileDescription", "RightClick Convert Setup");
    res.compile().expect("could not embed the installer's icon and manifest");
}