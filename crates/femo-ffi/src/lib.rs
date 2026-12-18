//! Bridge between the FEMO engine (`femo-core`) and the Android app.
//!
//! The Android app implements [`Tree`] over a folder the user picked with the
//! system folder picker (Storage Access Framework). Kotlin only *finds* files
//! and hands over open file descriptors; all reading, writing, safety checks and
//! image work happen here in Rust, exactly as on Windows.
//!
//! Kotlin bindings are generated with UniFFI (see `android/README.md`).

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::FromRawFd;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use femo_core as core;
use core::{Dir, FemoError};

uniffi::setup_scaffolding!();

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum FemoFfiError {
    /// Anything that stopped the operation. `reason` is written for the user.
    #[error("{reason}")]
    Failed { reason: String },
}

impl FemoFfiError {
    fn msg(m: impl Into<String>) -> Self {
        Self::Failed { reason: m.into() }
    }
}

impl From<FemoError> for FemoFfiError {
    fn from(e: FemoError) -> Self {
        Self::msg(e.to_string())
    }
}

impl From<uniffi::UnexpectedUniFFICallbackError> for FemoFfiError {
    fn from(e: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::msg(format!("Android storage error: {}", e.reason))
    }
}

type FfiResult<T> = std::result::Result<T, FemoFfiError>;

// ---------------------------------------------------------------------------
// Tree: a picked folder, implemented in Kotlin
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, uniffi::Record)]
pub struct TreeFile {
    /// Relative path with `/` separators, e.g. "snes/covers/Mario.png".
    pub rel: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, uniffi::Record)]
pub struct TreeListing {
    pub files: Vec<TreeFile>,
    /// Every subfolder, relative (including empty ones).
    pub dirs: Vec<String>,
}

/// A folder the user picked. Paths are relative to it and use `/`.
///
/// File descriptors returned by `open_read` / `create_file` are *detached*:
/// Rust takes ownership and closes them.
#[uniffi::export(with_foreign)]
pub trait Tree: Send + Sync {
    /// The folder's own name, e.g. "media".
    fn name(&self) -> String;
    /// Readable location that is also unique, e.g. "Internal storage/ROMs/media".
    /// Used in logs and to tell whether one folder is inside another.
    fn location(&self) -> String;
    /// Every file and subfolder, recursively.
    fn list(&self) -> FfiResult<TreeListing>;
    fn exists(&self, rel: String) -> bool;
    fn size(&self, rel: String) -> FfiResult<u64>;
    /// Open an existing file for reading.
    fn open_read(&self, rel: String) -> FfiResult<i32>;
    /// Create a NEW empty file (the parent folder exists) and open it for writing.
    /// Must fail if the name is already taken, never pick a different name.
    fn create_file(&self, rel: String) -> FfiResult<i32>;
    fn create_dir_all(&self, rel: String) -> FfiResult<()>;
    /// Delete a file, or a folder and everything in it.
    fn delete(&self, rel: String) -> FfiResult<()>;
    /// Rename in place (same parent folder). Must fail rather than pick a
    /// different name if `new_name` is taken.
    fn rename(&self, rel: String, new_name: String) -> FfiResult<()>;
    /// Free space on the drive holding this folder.
    fn available_space(&self) -> FfiResult<u64>;
}

const TMP_SUFFIX: &str = ".femo-tmp";

/// Adapts a Kotlin [`Tree`] to the engine's [`Dir`].
struct TreeDir(Arc<dyn Tree>);

fn io_err(dir: &TreeDir, rel: &str, e: impl std::fmt::Display) -> FemoError {
    FemoError::Io {
        path: PathBuf::from(format!("{}/{rel}", dir.0.location())),
        source: std::io::Error::other(e.to_string()),
    }
}

fn split_parent(rel: &str) -> (&str, &str) {
    match rel.rfind('/') {
        Some(i) => (&rel[..i], &rel[i + 1..]),
        None => ("", rel),
    }
}

impl TreeDir {
    fn open(&self, rel: &str, fd: FfiResult<i32>) -> core::Result<File> {
        let fd = fd.map_err(|e| io_err(self, rel, e))?;
        if fd < 0 {
            return Err(io_err(self, rel, "could not open file"));
        }
        // SAFETY: Kotlin detached this descriptor and handed ownership to us.
        Ok(unsafe { File::from_raw_fd(fd) })
    }
}

impl Dir for TreeDir {
    fn name(&self) -> String {
        self.0.name()
    }
    fn location(&self) -> String {
        self.0.location()
    }
    fn list(&self) -> core::Result<core::Listing> {
        let l = self.0.list().map_err(|e| io_err(self, "", e))?;
        Ok(core::Listing {
            files: l
                .files
                .into_iter()
                .filter(|f| !f.rel.ends_with(TMP_SUFFIX))
                .map(|f| core::FileMeta { rel: f.rel, bytes: f.bytes })
                .collect(),
            dirs: l.dirs,
        })
    }
    fn read(&self, rel: &str) -> core::Result<Vec<u8>> {
        let mut f = self.open(rel, self.0.open_read(rel.into()))?;
        let mut v = Vec::new();
        f.read_to_end(&mut v).map_err(|e| io_err(self, rel, e))?;
        Ok(v)
    }
    fn read_head(&self, rel: &str, max: usize) -> core::Result<Vec<u8>> {
        let f = self.open(rel, self.0.open_read(rel.into()))?;
        let mut v = Vec::with_capacity(max.min(1 << 20));
        f.take(max as u64).read_to_end(&mut v).map_err(|e| io_err(self, rel, e))?;
        Ok(v)
    }
    fn exists(&self, rel: &str) -> bool {
        self.0.exists(rel.into())
    }
    fn size(&self, rel: &str) -> core::Result<u64> {
        self.0.size(rel.into()).map_err(|e| io_err(self, rel, e))
    }
    fn create_dir_all(&self, rel: &str) -> core::Result<()> {
        self.0.create_dir_all(rel.into()).map_err(|e| io_err(self, rel, e))
    }
    /// Durable replace: write `<name>.femo-tmp`, fsync it, check its size, then
    /// remove the old file and rename the temp file into place.
    ///
    /// Android's folder picker can't rename over an existing file, so there is a
    /// brief moment where only the finished temp file exists. The engine only
    /// replaces originals after the backup is complete, so nothing can be lost.
    fn write(&self, rel: &str, data: &[u8]) -> core::Result<()> {
        let tmp = format!("{rel}{TMP_SUFFIX}");
        if self.0.exists(tmp.clone()) {
            self.0.delete(tmp.clone()).map_err(|e| io_err(self, &tmp, e))?;
        }
        {
            let mut f = self.open(&tmp, self.0.create_file(tmp.clone()))?;
            f.write_all(data).map_err(|e| io_err(self, &tmp, e))?;
            f.sync_all().map_err(|e| io_err(self, &tmp, e))?;
        }
        let written = self.size(&tmp)?;
        if written != data.len() as u64 {
            let _ = self.0.delete(tmp.clone());
            return Err(io_err(self, &tmp, format!("write incomplete: {written} of {} bytes", data.len())));
        }
        if self.0.exists(rel.into()) {
            self.0.delete(rel.into()).map_err(|e| io_err(self, rel, e))?;
        }
        let (_, name) = split_parent(rel);
        self.0.rename(tmp.clone(), name.into()).map_err(|e| io_err(self, &tmp, e))
    }
    fn rename(&self, from: &str, to: &str) -> core::Result<()> {
        let (pf, _) = split_parent(from);
        let (pt, name) = split_parent(to);
        if pf != pt {
            return Err(io_err(self, from, format!("can only rename within a folder (to {to})")));
        }
        self.0.rename(from.into(), name.into()).map_err(|e| io_err(self, from, e))
    }
    fn remove_dir_all(&self, rel: &str) -> core::Result<()> {
        self.0.delete(rel.into()).map_err(|e| io_err(self, rel, e))
    }
    fn available_space(&self) -> core::Result<u64> {
        self.0.available_space().map_err(|e| io_err(self, "", e))
    }
    fn contains(&self, other: &dyn Dir) -> bool {
        let me = self.0.location();
        let them = other.location();
        them == me || them.starts_with(&format!("{}/", me.trim_end_matches('/')))
    }
}

fn dir(t: &Arc<dyn Tree>) -> TreeDir {
    TreeDir(t.clone())
}

fn history_dir(path: &str) -> FfiResult<core::LocalDir> {
    Ok(core::LocalDir::open_or_create(std::path::Path::new(path))?)
}

// ---------------------------------------------------------------------------
// Sizes
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, uniffi::Record)]
pub struct SizeOption {
    /// "100", "75" or "50".
    pub id: String,
    pub label: String,
    pub size: u32,
    pub recommended: bool,
}

/// 100%, 75% (recommended) and 50% of the screen's short edge.
#[uniffi::export]
pub fn suggest_sizes(screen_width: u32, screen_height: u32) -> Vec<SizeOption> {
    core::suggest_targets(screen_width, screen_height)
        .into_iter()
        .map(|s| SizeOption { id: s.id, label: s.label, size: s.size, recommended: s.recommended })
        .collect()
}

// ---------------------------------------------------------------------------
// Step 1: scan
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, uniffi::Record)]
pub struct SizeSummary {
    pub size: u32,
    /// Images bigger than the size (these get shrunk).
    pub over_count: u64,
    pub total_images: u64,
    pub total_bytes: u64,
    /// Rough estimate of all images' size after shrinking. Show as ESTIMATED.
    pub estimated_total_after: u64,
}

/// The result of reading every image header in the media folder.
#[derive(uniffi::Object)]
pub struct ScannedFolder {
    report: core::ScanReport,
}

#[uniffi::export]
impl ScannedFolder {
    pub fn image_count(&self) -> u64 {
        self.report.images.len() as u64
    }
    pub fn image_bytes(&self) -> u64 {
        self.report.images.iter().map(|i| i.bytes).sum()
    }
    /// Files with an image extension that will be left alone (GIF, animated, unreadable).
    pub fn skipped_count(&self) -> u64 {
        self.report.skipped.len() as u64
    }
    pub fn summary(&self, size: u32) -> SizeSummary {
        let s = self.report.summary(core::Target::square(size));
        SizeSummary {
            size,
            over_count: s.over_count as u64,
            total_images: s.total_images as u64,
            total_bytes: s.total_bytes,
            estimated_total_after: s.estimated_total_after,
        }
    }
}

/// Read every image header in the media folder (fast: pixels aren't decoded).
#[uniffi::export]
pub fn scan_folder(media: Arc<dyn Tree>) -> FfiResult<Arc<ScannedFolder>> {
    let report = core::scan(&dir(&media))?;
    Ok(Arc::new(ScannedFolder { report }))
}

// ---------------------------------------------------------------------------
// Step 4: preview, then run
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, uniffi::Record)]
pub struct PreviewInfo {
    pub run_id: String,
    pub shrink_count: u64,
    pub file_count: u64,
    pub total_bytes: u64,
    /// Show as ESTIMATED.
    pub estimated_after: u64,
    pub space_needed: u64,
    pub space_available: u64,
    pub has_space: bool,
    /// e.g. "FEMO-original-2612141030/media"; `None` = backup skipped.
    pub backup_folder: Option<String>,
}

fn options(preview: bool) -> core::OptimizeOptions {
    core::OptimizeOptions { preview, ..Default::default() }
}

/// Check folders and free space and work out what will happen. Writes nothing.
#[uniffi::export]
pub fn preview(
    media: Arc<dyn Tree>,
    backup_to: Option<Arc<dyn Tree>>,
    history_path: String,
    size: u32,
) -> FfiResult<PreviewInfo> {
    let m = dir(&media);
    let b = backup_to.as_ref().map(dir);
    let h = history_dir(&history_path)?;
    let p = core::plan(&m, b.as_ref().map(|d| d as &dyn Dir), Some(&h), core::Target::square(size), &options(true))?;
    Ok(PreviewInfo {
        run_id: p.run_id.clone(),
        shrink_count: p.shrink_count() as u64,
        file_count: p.entries.len() as u64,
        total_bytes: p.total_bytes(),
        estimated_after: p.estimated_output_bytes(),
        space_needed: p.space_needed,
        space_available: p.space_available,
        has_space: p.has_space(),
        backup_folder: p.backup.as_ref().map(|b| b.rel.clone()),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RunStage {
    BackingUp,
    Shrinking,
}

#[uniffi::export(with_foreign)]
pub trait ProgressListener: Send + Sync {
    fn on_progress(&self, stage: RunStage, done: u64, total: u64);
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct RunResult {
    pub run_id: String,
    pub shrunk: u64,
    /// Over the size, but shrinking didn't make the file smaller: left as-is.
    pub kept_original: u64,
    pub unreadable: u64,
    pub failed: u64,
    pub bytes_before: u64,
    pub bytes_after: u64,
    /// e.g. "FEMO-original-2612141030/media" inside the backup location.
    pub backup_folder: Option<String>,
    /// File names inside the history folder.
    pub readme_name: String,
    pub csv_name: String,
}

/// Back up (unless skipped), then shrink in place. The backup is fully written
/// and verified before any original is touched.
#[uniffi::export]
pub fn run(
    media: Arc<dyn Tree>,
    backup_to: Option<Arc<dyn Tree>>,
    history_path: String,
    size: u32,
    listener: Arc<dyn ProgressListener>,
) -> FfiResult<RunResult> {
    let m = dir(&media);
    let b = backup_to.as_ref().map(dir);
    let h = history_dir(&history_path)?;

    // The engine reports (done, total) per phase; a reset of `done` means the
    // next phase started (backup first, when there is one).
    let state = Mutex::new((if b.is_some() { RunStage::BackingUp } else { RunStage::Shrinking }, 0usize));
    let cb = |done: usize, total: usize| {
        let mut s = state.lock().unwrap();
        if done < s.1 && s.0 == RunStage::BackingUp {
            s.0 = RunStage::Shrinking;
        }
        s.1 = done;
        listener.on_progress(s.0, done as u64, total as u64);
    };
    let r = core::optimize(
        &m,
        b.as_ref().map(|d| d as &dyn Dir),
        Some(&h),
        core::Target::square(size),
        &options(false),
        Some(&cb),
    )?;
    Ok(RunResult {
        run_id: r.run_id.clone(),
        shrunk: r.shrunk as u64,
        kept_original: r.kept_original.len() as u64,
        unreadable: r.unreadable.len() as u64,
        failed: r.failed.len() as u64,
        bytes_before: r.bytes_before,
        bytes_after: r.bytes_after,
        backup_folder: r.plan.backup.as_ref().map(|b| b.rel.clone()),
        readme_name: core::readme_name(&r.run_id),
        csv_name: core::csv_name(&r.run_id),
    })
}

// ---------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, uniffi::Record)]
pub struct PastRun {
    pub run_id: String,
    pub started: String,
    pub media_name: String,
    /// e.g. "backing up" / "shrinking", for messages about interrupted runs.
    pub stage: String,
    pub interrupted: bool,
    /// Progress in the stage it stopped in, e.g. 40 of 98 "images".
    pub done: u64,
    pub total: u64,
    pub unit: String,
    /// Where the backup is; `None` = backup skipped.
    pub backup: Option<String>,
    pub error: Option<String>,
    /// e.g. "Shrunk 643 images: 112.4 MB to 100.5 MB" (completed runs only).
    pub result: Option<String>,
    /// README file name inside the history folder.
    pub readme_name: String,
}

fn past(r: core::RunRecord) -> PastRun {
    PastRun {
        readme_name: core::readme_name(&r.run_id),
        interrupted: r.interrupted(),
        stage: core::stage_words(r.stage).to_string(),
        done: r.done as u64,
        unit: core::progress_unit(r.stage).to_string(),
        total: r.total as u64,
        backup: r.backup,
        run_id: r.run_id,
        started: r.started,
        media_name: r.media_name,
        error: r.error,
        result: r.result,
    }
}

/// Runs cut off since the last launch (battery died, app killed). Each is
/// reported once: it's marked as failed and a problem README is written.
#[uniffi::export]
pub fn interrupted_runs(history_path: String) -> FfiResult<Vec<PastRun>> {
    let h = history_dir(&history_path)?;
    Ok(core::interrupted_runs(&h)?.into_iter().map(past).collect())
}

/// Every run in the history folder, newest first.
#[uniffi::export]
pub fn past_runs(history_path: String) -> FfiResult<Vec<PastRun>> {
    let h = history_dir(&history_path)?;
    let mut v: Vec<PastRun> = core::list_runs(&h)?.into_iter().map(past).collect();
    v.sort_by(|a, b| b.run_id.cmp(&a.run_id));
    Ok(v)
}
