fn main() {
    // Rebuild the program's embedded icon whenever the icon file changes.
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-changed=../../ui");
    tauri_build::build()
}
