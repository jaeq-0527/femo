//! FEMO engine.
//!
//! Shrinks images in a user-picked folder so they fit inside a target box,
//! keeping every file's name, location and format so frontends keep working.
//!
//! Design rules (from the product spec):
//! - Backup first: the whole folder is backed up (verified and flushed to storage) to
//!   <backup location>/FEMO-original-<yymmddHHMM>/<name> before anything is shrunk in
//!   place. The backup keeps the folder's exact name, so undo is delete-and-move.
//!   The user can skip the backup after a warning; then originals can't be restored.
//! - Every run is journaled in the app's own history folder, so failed runs keep their
//!   error and runs cut off by a dead battery are detected on the next launch.
//! - Preview first. Nothing is written unless `preview` is false.
//! - Disk space is checked before anything is written; not enough = hard stop.
//! - Shrink only, never upscale, never make a file bigger.
//! - Same file name, same format (the format the file actually contains).
//! - All file access goes through `Dir` (desktop: `LocalDir`; Android: folder picker).
//! - Output is built under an "(incomplete)" name and renamed when finished.

mod history;
mod layout;
mod log;
mod optimize;
mod reencode;
mod scan;
mod storage;
mod target;

pub use layout::{default_history_dir, default_save_to, ORIGINALS_PREFIX};
pub use storage::{Dir, FileMeta, Listing, LocalDir};
pub use history::{
    history_csv_name, interrupted_runs, journal_name, list_runs, readme_name, stage_words, progress_unit, RunRecord, Stage,
};
pub use log::{csv_log, csv_name, problem_log, run_log};
pub use optimize::{optimize, plan, Action, BackupPlan, Entry, OptimizeOptions, Plan, RunReport, ShrunkFile, FileResult, FileStatus};
pub use scan::{scan, ImageInfo, ScanReport, ScanSummary, SkipReason, SkippedFile};
pub use target::{suggest_targets, Suggestion, Target, MIN_SUGGESTED_SIZE};

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum FemoError {
    #[error("folder not found or not a folder: {0}")]
    NotAFolder(PathBuf),
    #[error("the output folder can't be inside the media folder ({0})")]
    OutputInsideMedia(PathBuf),
    #[error("not enough free space on the output drive: needs up to {} MB, {} MB available. Nothing was changed", .needed / 1_048_576, .available / 1_048_576)]
    NotEnoughSpace { needed: u64, available: u64 },
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

pub type Result<T> = std::result::Result<T, FemoError>;
