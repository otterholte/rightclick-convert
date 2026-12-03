//! A Mac app is installed by dragging it into Applications, so there is no
//! setup step and no desktop shortcut (the Dock and Launchpad do that job).

pub fn desktop_shortcut_exists() -> bool {
    false
}

pub fn set_desktop_shortcut(_on: bool) {}

pub fn install() {
    let s = crate::settings::load();
    if s.menu {
        let _ = super::integration::install();
    }
}

pub fn uninstall() {
    let _ = super::integration::remove();
}
