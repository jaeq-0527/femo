//! Shrink in place, with a full backup first: the whole picked folder is copied to
//! `<backup location>/FEMO-original-<id>/<name>` and verified, then images in the
//! picked folder itself are shrunk. The backup keeps the folder's exact name, so
//! undoing is delete-and-move with no renaming.
//!
//! The user may skip the backup (after a warning). Then nothing is copied and the
//! originals are replaced for good; each image is still swapped in safely.
//!
//! All file access goes through `storage::Dir`, so the same logic runs on desktop
//! (plain files) and Android (folder-picker URIs). Output is built as
//! `<FEMO-...> (incomplete)` and renamed only when finished.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use image::codecs::bmp::BmpEncoder;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, ImageReader};
use rayon::prelude::*;
use serde::Serialize;

use crate::history::{Journal, RunRecord, Stage};
use crate::layout::{new_run_id, ORIGINALS_PREFIX};
use crate::scan::{estimate_bytes, format_name, probe, ImageInfo, Probe};
use crate::storage::{copy_file, join, Dir};
use crate::{FemoError, Result, Target};

/// Extra free space required on top of the worst case, for filesystem overhead.
const SPACE_MARGIN_BYTES: u64 = 20 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct OptimizeOptions {
    /// When true (the default), only preview: nothing is written.
    pub preview: bool,
    pub jpeg_quality: u8,
    /// Images processed at once. Keep low on 1–4 GB devices.
    pub threads: usize,
}

impl Default for OptimizeOptions {
    fn default() -> Self {
        Self { preview: true, jpeg_quality: 85, threads: 2 }
    }
}

#[derive(Debug, Clone, Serialize)]
pub enum Action {
    Shrink { from: (u32, u32), to: (u32, u32) },
    /// Already fits, isn't an image, or is a GIF: kept byte-for-byte.
    Keep,
    /// Has an image extension but couldn't be read: kept byte-for-byte and reported.
    Unreadable,
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub rel_path: PathBuf,
    pub bytes: u64,
    pub action: Action,
    pub estimated_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    /// Run ID (`yymmddHHMM`, `-2` for a second run in the same minute). Names the
    /// backup folder (`FEMO-original-<id>`), the history folder and the CSV log.
    pub run_id: String,
    /// Where the picked folder is (for messages and logs).
    pub media: String,
    pub media_name: String,
    pub target: Target,
    pub entries: Vec<Entry>,
    /// The backup that will be made. `None` when the user skipped the backup.
    pub backup: Option<BackupPlan>,
    /// Bytes needed: with a backup, a full copy on the backup drive; without one,
    /// room for the temporary images on the media drive. Plus a margin.
    pub space_needed: u64,
    pub space_available: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupPlan {
    /// The backup folder (a drop-in copy of the originals), for display.
    pub folder: PathBuf,
    /// Same, relative to the backup location: "FEMO-original-<id>/<name>".
    pub rel: String,
    /// The dated folder, e.g. "FEMO-original-2612061430".
    pub top: String,
}

impl Plan {
    pub fn shrink_count(&self) -> usize {
        self.entries.iter().filter(|e| matches!(e.action, Action::Shrink { .. })).count()
    }
    pub fn total_bytes(&self) -> u64 {
        self.entries.iter().map(|e| e.bytes).sum()
    }
    /// Rough size of the folder after shrinking (pixel-count estimate).
    pub fn estimated_output_bytes(&self) -> u64 {
        self.entries.iter().map(|e| e.estimated_bytes).sum()
    }
    pub fn has_space(&self) -> bool {
        self.space_available >= self.space_needed
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ShrunkFile {
    pub rel_path: PathBuf,
    pub from: (u32, u32),
    pub to: (u32, u32),
    pub bytes_before: u64,
    pub bytes_after: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum FileStatus {
    Shrunk,
    Unchanged,
    KeptBigger,
    Unreadable,
    Failed,
}

impl FileStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            FileStatus::Shrunk => "shrunk",
            FileStatus::Unchanged => "unchanged",
            FileStatus::KeptBigger => "kept_bigger",
            FileStatus::Unreadable => "unreadable",
            FileStatus::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct FileResult {
    pub rel_path: PathBuf,
    pub status: FileStatus,
    /// Image dimensions before / after, when known.
    pub from: Option<(u32, u32)>,
    pub to: Option<(u32, u32)>,
    pub bytes_before: u64,
    pub bytes_after: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RunReport {
    pub plan: Plan,
    pub preview: bool,
    /// Local start time, e.g. "2026-12-06 14:30".
    pub started: String,
    pub femo_version: String,
    pub shrunk: usize,
    pub shrunk_files: Vec<ShrunkFile>,
    /// README.txt written next to the output folder (summary + exceptions).
    pub readme: Option<PathBuf>,
    /// Run ID, the output folder's date-time stamp, e.g. "2612061430".
    pub run_id: String,
    /// Every file and what happened to it, sorted by path.
    pub files: Vec<FileResult>,
    /// Over target, but the shrunk version wasn't smaller in bytes: left as-is.
    pub kept_original: Vec<PathBuf>,
    /// Looked like images but couldn't be decoded: left as-is.
    pub unreadable: Vec<PathBuf>,
    /// In-place only: images that couldn't be written (originals are in the backup).
    pub failed: Vec<(PathBuf, String)>,
    pub bytes_before: u64,
    pub bytes_after: u64,
}

fn display_path(dir: &dyn Dir, rel: &str) -> PathBuf {
    dir.local_path(rel).unwrap_or_else(|| PathBuf::from(join(&dir.location(), rel)))
}

/// Check the folder(s) and free space, and work out what each file needs.
/// `backup_to: None` means the user chose to skip the backup. `history` is only
/// used to pick a run ID that's free there too.
/// Writes nothing. Fails with a clear error when the run can't proceed.
pub fn plan(
    media: &dyn Dir,
    backup_to: Option<&dyn Dir>,
    history: Option<&dyn Dir>,
    target: Target,
    opts: &OptimizeOptions,
) -> Result<Plan> {
    if let Some(b) = backup_to {
        if media.contains(b) {
            return Err(FemoError::OutputInsideMedia(display_path(b, "")));
        }
    }
    let listing = media.list()?;
    let mut entries: Vec<Entry> = listing
        .files
        .par_iter()
        .map(|f| plan_entry(media, &f.rel, f.bytes, target))
        .collect();
    entries.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

    let name = media.name();
    let run_id = new_run_id(backup_to, ORIGINALS_PREFIX, history);
    let (backup, space_needed, space_available) = match backup_to {
        Some(b) => {
            let top = format!("{ORIGINALS_PREFIX}-{run_id}");
            let rel = join(&top, &name);
            // The backup is a full-size copy of the folder.
            let total: u64 = entries.iter().map(|e| e.bytes).sum();
            let plan = BackupPlan { folder: display_path(b, &rel), rel, top };
            (Some(plan), total + SPACE_MARGIN_BYTES, b.available_space()?)
        }
        None => {
            // Only temporary images: at most one per worker thread at a time, and
            // never bigger than the largest image being shrunk.
            let largest = entries
                .iter()
                .filter(|e| matches!(e.action, Action::Shrink { .. }))
                .map(|e| e.bytes)
                .max()
                .unwrap_or(0);
            (None, largest * opts.threads.max(1) as u64 + SPACE_MARGIN_BYTES, media.available_space()?)
        }
    };
    Ok(Plan {
        run_id,
        media: media.location(),
        media_name: name,
        target,
        entries,
        backup,
        space_needed,
        space_available,
    })
}

fn plan_entry(media: &dyn Dir, rel: &str, bytes: u64, target: Target) -> Entry {
    let rel_path = PathBuf::from(rel);
    let keep = Entry { rel_path: rel_path.clone(), bytes, action: Action::Keep, estimated_bytes: bytes };
    match probe(media, rel) {
        Probe::NotImage | Probe::Animated(_) => keep,
        Probe::Unreadable(_) => Entry { action: Action::Unreadable, ..keep },
        Probe::Image { width: w, height: h, .. } if !target.fits(w, h) => {
            let info = ImageInfo { rel_path: rel_path.clone(), width: w, height: h, bytes, format: String::new() };
            Entry {
                rel_path,
                bytes,
                action: Action::Shrink { from: (w, h), to: target.fit_dimensions(w, h) },
                estimated_bytes: estimate_bytes(&info, target),
            }
        }
        Probe::Image { .. } => keep,
    }
}

fn rel_str(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Run (or preview) FEMO on `media`. With `backup_to`, a full verified backup is
/// made there before any image is changed. `None` = the user skipped the backup.
///
/// With a backup, a short README.txt is saved next to it (what it is, how to
/// restore). `history` is the app's own logs folder, which gets the full set:
/// README, per-file CSV and journal. Every real run is journaled
/// there, so a run cut off by a dead battery is detected on the next launch
/// (`history::interrupted_runs`) and a failed run keeps its error.
pub fn optimize(
    media: &dyn Dir,
    backup_to: Option<&dyn Dir>,
    history: Option<&dyn Dir>,
    target: Target,
    opts: &OptimizeOptions,
    progress: Option<&(dyn Fn(usize, usize) + Sync)>,
) -> Result<RunReport> {
    let plan = plan(media, backup_to, history, target, opts)?;
    let mut report = RunReport {
        preview: opts.preview,
        started: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
        femo_version: env!("CARGO_PKG_VERSION").to_string(),
        shrunk: 0,
        shrunk_files: vec![],
        readme: None,
        run_id: plan.run_id.clone(),
        files: vec![],
        kept_original: vec![],
        unreadable: vec![],
        failed: vec![],
        bytes_before: plan.total_bytes(),
        bytes_after: plan.estimated_output_bytes(),
        plan,
    };
    if !report.plan.has_space() {
        return Err(FemoError::NotEnoughSpace {
            needed: report.plan.space_needed,
            available: report.plan.space_available,
        });
    }
    if opts.preview {
        return Ok(report);
    }

    let journal = match history {
        Some(h) => Some(Journal::start(h, RunRecord {
            run_id: report.run_id.clone(),
            started: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            updated: String::new(),
            media: report.plan.media.clone(),
            media_name: report.plan.media_name.clone(),
            backup: report.plan.backup.as_ref().map(|b| b.folder.display().to_string()),
            target: format!("{}x{}", report.plan.target.max_width, report.plan.target.max_height),
            stage: Stage::Started,
            done: 0,
            total: 0,
            error: None,
            result: None,
        })?),
        None => None,
    };
    let journal_ref = journal.as_ref();
    let tracked = |done: usize, total: usize| {
        if let Some(cb) = progress {
            cb(done, total);
        }
        if let Some(j) = journal_ref {
            j.progress(done, total);
        }
    };
    match run(media, backup_to, &mut report, opts, &tracked, journal_ref) {
        Ok(()) => {
            if let Some(j) = journal_ref {
                j.complete(&report);
            }
            Ok(report)
        }
        Err(e) => {
            if let Some(j) = journal_ref {
                j.fail(&e);
            }
            Err(e)
        }
    }
}

fn run(
    media: &dyn Dir,
    backup_to: Option<&dyn Dir>,
    report: &mut RunReport,
    opts: &OptimizeOptions,
    progress: &(dyn Fn(usize, usize) + Sync),
    journal: Option<&Journal>,
) -> Result<()> {
    let stage = |st: Stage, total: usize| {
        if let Some(j) = journal {
            j.stage(st, total);
        }
    };
    let mut readme_rel = None;
    if let (Some(save_to), Some(b)) = (backup_to, report.plan.backup.clone()) {
        let partial_top = format!("{} (incomplete)", b.top);
        // A leftover "(incomplete)" folder is only ever ours, from an interrupted run.
        if save_to.exists(&partial_top) {
            save_to.remove_dir_all(&partial_top)?;
        }
        let partial_inner = join(&partial_top, &report.plan.media_name);
        stage(Stage::BackingUp, report.plan.entries.len());
        if let Err(e) = backup(media, save_to, &report.plan, &partial_inner, opts, Some(progress)) {
            let _ = save_to.remove_dir_all(&partial_top);
            return Err(e);
        }
        // The backup only gets its real name once every file is copied, verified and
        // flushed to storage. A backup still named "(incomplete)" is never trusted.
        if let Err(e) = save_to.rename(&partial_top, &b.top) {
            let _ = save_to.remove_dir_all(&partial_top);
            return Err(e);
        }
        // If power is lost while shrinking, this note tells the user the backup is
        // complete. It is replaced by the full report when the run finishes.
        let rel = join(&b.top, "README.txt");
        save_to.write(&rel, crate::log::interim_note(report).as_bytes())?;
        readme_rel = Some(rel);
        stage(Stage::BackupComplete, 0);
    }

    // ---- Nothing in the picked folder has been modified up to this point. ----

    // Backup (if any) is complete and verified; now shrink the picked folder itself.
    stage(Stage::Shrinking, report.plan.entries.len());
    let outcomes = shrink_in_place(media, &report.plan, opts, Some(progress));

    let by_rel: std::collections::HashMap<&Path, &Entry> =
        report.plan.entries.iter().map(|e| (e.rel_path.as_path(), e)).collect();
    let mut shrunk_files = Vec::new();
    let mut files = Vec::new();
    let mut after = 0;
    for (rel, o) in outcomes {
        let entry = by_rel.get(rel.as_path());
        let before = entry.map(|e| e.bytes).unwrap_or(0);
        let (from, planned_to) = match entry.map(|e| &e.action) {
            Some(Action::Shrink { from, to }) => (Some(*from), Some(*to)),
            _ => (None, None),
        };
        let (status, size_after, to) = match &o {
            Outcome::Shrunk(n) => (FileStatus::Shrunk, *n, planned_to),
            Outcome::Kept(n) => (FileStatus::Unchanged, *n, None),
            Outcome::KeptLarger(n) => (FileStatus::KeptBigger, *n, from),
            Outcome::Unreadable(n) => (FileStatus::Unreadable, *n, None),
            Outcome::Failed(_, n) => (FileStatus::Failed, *n, from),
        };
        files.push(FileResult { rel_path: rel.clone(), status, from, to, bytes_before: before, bytes_after: size_after });
        after += size_after;
        match o {
            Outcome::Shrunk(n) => {
                report.shrunk += 1;
                if let (Some(from), Some(to)) = (from, planned_to) {
                    shrunk_files.push(ShrunkFile { rel_path: rel, from, to, bytes_before: before, bytes_after: n });
                }
            }
            Outcome::KeptLarger(_) => report.kept_original.push(rel),
            Outcome::Unreadable(_) => report.unreadable.push(rel),
            Outcome::Failed(msg, _) => report.failed.push((rel, msg)),
            Outcome::Kept(_) => {}
        }
    }
    report.bytes_after = after;
    shrunk_files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    report.shrunk_files = shrunk_files;
    files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    report.files = files;
    report.kept_original.sort();
    report.unreadable.sort();
    report.failed.sort();

    // The backup gets only the README (what it is, how to restore). The per-file
    // CSV lives in the app's logs folder. A failure here doesn't undo the run.
    if let (Some(save_to), Some(readme_rel)) = (backup_to, readme_rel) {
        if save_to.write(&readme_rel, crate::log::run_log(report).as_bytes()).is_ok() {
            report.readme = Some(display_path(save_to, &readme_rel));
        }
    }
    Ok(())
}

enum Outcome {
    Shrunk(u64),
    Kept(u64),
    KeptLarger(u64),
    Unreadable(u64),
    Failed(String, u64),
}

fn pool(opts: &OptimizeOptions) -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new()
        .num_threads(opts.threads.max(1))
        .build()
        .expect("thread pool")
}

/// Copy the whole folder byte-for-byte into the backup, verifying every file's size.
fn backup(
    media: &dyn Dir,
    save_to: &dyn Dir,
    plan: &Plan,
    inner: &str,
    opts: &OptimizeOptions,
    progress: Option<&(dyn Fn(usize, usize) + Sync)>,
) -> Result<()> {
    // Mirror folders first, including empty ones.
    save_to.create_dir_all(inner)?;
    for d in media.list()?.dirs {
        save_to.create_dir_all(&join(inner, &d))?;
    }
    let total = plan.entries.len();
    let done = AtomicUsize::new(0);
    pool(opts).install(|| {
        plan.entries.par_iter().try_for_each(|e| {
            let rel = rel_str(&e.rel_path);
            copy_file(media, &rel, save_to, &join(inner, &rel), e.bytes)?;
            if let Some(cb) = progress {
                cb(done.fetch_add(1, Ordering::Relaxed) + 1, total);
            }
            Ok(())
        })
    })
}

/// Shrink one image in place. Writes only if the result is smaller; `Dir::write`
/// swaps the file in without leaving a half-written image.
fn shrink_one(media: &dyn Dir, rel: &str, target: Target, q: u8) -> Result<Outcome> {
    let original = media.read(rel)?;
    let n = original.len() as u64;
    match shrink(&original, target, q) {
        Some(out) if out.len() < original.len() => {
            media.write(rel, &out)?;
            Ok(Outcome::Shrunk(out.len() as u64))
        }
        Some(_) => Ok(Outcome::KeptLarger(n)),
        None => Ok(Outcome::Unreadable(n)),
    }
}

fn shrink_in_place(
    media: &dyn Dir,
    plan: &Plan,
    opts: &OptimizeOptions,
    progress: Option<&(dyn Fn(usize, usize) + Sync)>,
) -> Vec<(PathBuf, Outcome)> {
    // Progress counts only the images being shrunk; files that stay as they are
    // aren't touched at all, so counting them would make the run look like it
    // processes every file.
    let total = plan.entries.iter().filter(|e| matches!(e.action, Action::Shrink { .. })).count();
    let done = AtomicUsize::new(0);
    pool(opts).install(|| {
        plan.entries
            .par_iter()
            .map(|e| {
                let rel = rel_str(&e.rel_path);
                let o = match e.action {
                    Action::Keep => Outcome::Kept(e.bytes),
                    Action::Unreadable => Outcome::Unreadable(e.bytes),
                    Action::Shrink { .. } => {
                        let o = shrink_one(media, &rel, plan.target, opts.jpeg_quality)
                            .unwrap_or_else(|err| Outcome::Failed(err.to_string(), e.bytes));
                        if let Some(cb) = progress {
                            cb(done.fetch_add(1, Ordering::Relaxed) + 1, total);
                        }
                        o
                    }
                };
                (e.rel_path.clone(), o)
            })
            .collect()
    })
}

/// Decode, resize to fit `target`, re-encode in the same format. `None` if it can't
/// be decoded or written. The result may still be bigger than the original; the
/// caller keeps the original then.
fn shrink(original: &[u8], target: Target, q: u8) -> Option<Vec<u8>> {
    let reader = ImageReader::new(Cursor::new(original)).with_guessed_format().ok()?;
    let format = reader.format()?;
    let img = reader.decode().ok()?;
    let (nw, nh) = target.fit_dimensions(img.width(), img.height());
    let resized = img.resize_exact(nw, nh, FilterType::Lanczos3);
    let lossy_webp = format == ImageFormat::WebP && webp_is_lossy(original);
    // JPEG: never re-save at a higher quality than the original was saved at.
    let q = match format {
        ImageFormat::Jpeg => crate::reencode::jpeg_quality(original).map_or(q, |orig| orig.min(q)),
        _ => q,
    };
    let full = encode(&resized, format, q, lossy_webp).ok()?;
    if format == ImageFormat::Png && full.len() >= original.len() {
        // Full colour came out bigger: try palette versions (same look at handheld size).
        let candidates = crate::reencode::png_candidates(original, &img.to_rgba8(), &resized.to_rgba8());
        if let Some(smaller) = candidates.into_iter().find(|c| c.len() < original.len()) {
            return Some(smaller);
        }
    }
    Some(full)
}

/// True if a WebP file uses lossy (VP8) compression rather than lossless (VP8L).
fn webp_is_lossy(data: &[u8]) -> bool {
    let head = &data[..data.len().min(4096)];
    head.windows(4).any(|w| w == b"VP8 ")
}

/// Encode in the format the file actually contains.
fn encode(img: &DynamicImage, format: ImageFormat, jpeg_quality: u8, lossy_webp: bool) -> std::result::Result<Vec<u8>, String> {
    let mut buf = Cursor::new(Vec::new());
    let has_alpha = img.color().has_alpha();
    let res = match format {
        ImageFormat::Jpeg => {
            let enc = JpegEncoder::new_with_quality(&mut buf, jpeg_quality.clamp(1, 100));
            DynamicImage::ImageRgb8(img.to_rgb8()).write_with_encoder(enc)
        }
        ImageFormat::Png => {
            let enc = PngEncoder::new_with_quality(&mut buf, CompressionType::Best, PngFilter::Adaptive);
            img.write_with_encoder(enc)
        }
        ImageFormat::WebP => {
            // libwebp: lossy sources stay lossy, lossless stay lossless.
            let (w, h) = (img.width(), img.height());
            let owned;
            let enc = if has_alpha {
                owned = img.to_rgba8().into_raw();
                webp::Encoder::from_rgba(&owned, w, h)
            } else {
                owned = img.to_rgb8().into_raw();
                webp::Encoder::from_rgb(&owned, w, h)
            };
            let out = if lossy_webp { enc.encode(jpeg_quality as f32) } else { enc.encode_lossless() };
            return Ok(out.to_vec());
        }
        ImageFormat::Bmp => {
            let enc = BmpEncoder::new(&mut buf);
            if has_alpha {
                DynamicImage::ImageRgba8(img.to_rgba8()).write_with_encoder(enc)
            } else {
                DynamicImage::ImageRgb8(img.to_rgb8()).write_with_encoder(enc)
            }
        }
        other => return Err(format!("writing {} is not supported", format_name(other))),
    };
    res.map_err(|e| e.to_string())?;
    Ok(buf.into_inner())
}
