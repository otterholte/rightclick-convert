//! On Windows, Explorer can start the app once per selected file, so those
//! starts are gathered into one job. Finder hands over the whole selection
//! at once, so on a Mac there is nothing to gather.

use std::path::{Path, PathBuf};

pub fn gather(_key: &str, file: &Path) -> Option<Vec<PathBuf>> {
    Some(vec![file.to_path_buf()])
}
