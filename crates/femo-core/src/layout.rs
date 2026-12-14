//! Backup naming. In the user's Save-to folder, the picked folder is backed up with
//! its exact name inside a dated folder, so it can be dropped back in place with no
//! renaming:
//!
//! ```text
//! <Save to>/FEMO-original-2612061430/Media
//! ```

use std::path::PathBuf;

use crate::storage::Dir;

pub const ORIGINALS_PREFIX: &str = "FEMO-original";

/// Suggested Save-to location: the user's Downloads folder (desktop).
pub fn default_save_to() -> Option<PathBuf> {
    dirs::download_dir()
}

/// Where run logs go on desktop. FEMO is a portable app, so logs live next to the
/// program: `<folder with FEMO.exe>\\FEMO\\logs`. If that folder can't be written
/// (e.g. the exe sits in a read-only location), they go to the user's app-data
/// folder instead (`%APPDATA%\\FEMO\\logs`, `~/Library/Application Support/FEMO/logs`).
pub fn default_history_dir() -> Option<PathBuf> {
    portable_logs_dir().or_else(|| dirs::data_dir().map(|d| d.join("FEMO").join("logs")))
}

fn portable_logs_dir() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.join("FEMO").join("logs");
    std::fs::create_dir_all(&dir).ok()?;
    let probe = dir.join(".femo-write-test");
    std::fs::write(&probe, b"ok").ok()?;
    let _ = std::fs::remove_file(&probe);
    Some(dir)
}

/// A run ID (`yymmddHHMM`, then `-2`, `-3`, ... for several runs in the same minute)
/// that's free both as `<prefix>-<id>` in the backup location and as `<id>` in the
/// app history, so backup folder, history folder and log names always match.
pub(crate) fn new_run_id(backup_to: Option<&dyn Dir>, prefix: &str, history: Option<&dyn Dir>) -> String {
    let base = chrono::Local::now().format("%y%m%d%H%M").to_string();
    let free = |id: &str| {
        backup_to.map_or(true, |b| !b.exists(&format!("{prefix}-{id}")))
            && history.map_or(true, |h| !h.exists(id))
    };
    if free(&base) {
        return base;
    }
    (2..).map(|n| format!("{base}-{n}")).find(|c| free(c)).expect("some free id")
}
