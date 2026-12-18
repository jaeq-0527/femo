//! Run history, kept in the app's own data folder (not next to the media).
//!
//! Every real run adds files named by its run ID directly in the history folder
//! (on desktop: `logs\` next to FEMO.exe), so a run's files sort together:
//! - `FEMO-run-<id>-journal.json`: a journal updated at each stage and every few images while
//!   shrinking. If the device dies (battery, crash), the journal is left at the
//!   last stage reached, so the next launch can tell the user the run was
//!   interrupted, how far it got, and where the backup is.
//! - `FEMO-run-<id>-README.txt` and `FEMO-run-<id>-log.csv` once the run
//!   finishes (same CSV name as next to the backup), or a README describing the
//!   error if it failed.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::storage::Dir;
use crate::{FemoError, Result, RunReport};

/// A run's files in the history folder: `FEMO-run-<id>-journal.json` etc.
pub const RUN_PREFIX: &str = "FEMO-run-";
pub const JOURNAL_SUFFIX: &str = "-journal.json";

pub fn journal_name(id: &str) -> String {
    format!("{RUN_PREFIX}{id}{JOURNAL_SUFFIX}")
}
pub fn readme_name(id: &str) -> String {
    format!("{RUN_PREFIX}{id}-README.txt")
}
pub fn history_csv_name(id: &str) -> String {
    crate::log::csv_name(id)
}

/// How often (in images) the journal is updated while shrinking.
const JOURNAL_EVERY: usize = 25;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Started,
    BackingUp,
    BackupComplete,
    Shrinking,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRecord {
    pub run_id: String,
    pub started: String,
    pub updated: String,
    pub media: String,
    pub media_name: String,
    /// Where the backup is (or is being written). `None` = backup skipped.
    pub backup: Option<String>,
    pub target: String,
    pub stage: Stage,
    /// Progress within the current stage.
    pub done: usize,
    pub total: usize,
    pub error: Option<String>,
    /// One-line result once completed, e.g. "Shrunk 643 images: 112.4 MB to 100.5 MB".
    #[serde(default)]
    pub result: Option<String>,
}

impl RunRecord {
    /// Stopped part-way without finishing or reporting an error: the device most
    /// likely lost power or the app was killed.
    pub fn interrupted(&self) -> bool {
        !matches!(self.stage, Stage::Completed | Stage::Failed)
    }
}

fn now() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// Writes the journal for one run.
pub(crate) struct Journal<'a> {
    dir: &'a dyn Dir,
    id: String,
    record: Mutex<RunRecord>,
}

impl<'a> Journal<'a> {
    pub(crate) fn start(history: &'a dyn Dir, mut record: RunRecord) -> Result<Self> {
        // The run ID was chosen to be free in the history folder (see plan()).
        let id = record.run_id.clone();
        record.stage = Stage::Started;
        record.updated = now();
        let j = Self { dir: history, id, record: Mutex::new(record) };
        j.save()?;
        Ok(j)
    }

    fn save(&self) -> Result<()> {
        let r = self.record.lock().unwrap();
        let json = serde_json::to_string_pretty(&*r)
            .map_err(|e| FemoError::Io { path: journal_name(&self.id).into(), source: std::io::Error::other(e) })?;
        self.dir.write(&journal_name(&self.id), json.as_bytes())
    }

    pub(crate) fn stage(&self, stage: Stage, total: usize) {
        {
            let mut r = self.record.lock().unwrap();
            r.stage = stage;
            r.done = 0;
            r.total = total;
            r.updated = now();
        }
        let _ = self.save();
    }

    /// Called as images finish; saves every `JOURNAL_EVERY` and at the end.
    pub(crate) fn progress(&self, done: usize, total: usize) {
        if done % JOURNAL_EVERY != 0 && done != total {
            return;
        }
        {
            let mut r = self.record.lock().unwrap();
            if done <= r.done {
                return;
            }
            r.done = done;
            r.total = total;
            r.updated = now();
        }
        let _ = self.save();
    }

    pub(crate) fn complete(&self, report: &RunReport) {
        let _ = self.dir.write(&history_csv_name(&self.id), crate::log::csv_log(report).as_bytes());
        let _ = self.dir.write(&readme_name(&self.id), crate::log::run_log(report).as_bytes());
        self.record.lock().unwrap().result = Some(crate::log::one_line(report));
        self.stage(Stage::Completed, 0);
    }

    pub(crate) fn fail(&self, err: &FemoError) {
        {
            let mut r = self.record.lock().unwrap();
            r.stage = Stage::Failed;
            r.error = Some(err.to_string());
            r.updated = now();
        }
        let _ = self.save();
        let r = self.record.lock().unwrap().clone();
        let _ = self.dir.write(&readme_name(&self.id), crate::log::problem_log(&r).as_bytes());
    }
}

/// All runs in the history folder, newest first.
pub fn list_runs(history: &dyn Dir) -> Result<Vec<RunRecord>> {
    let mut runs = Vec::new();
    for f in history.list()?.files {
        if f.rel.starts_with(RUN_PREFIX) && f.rel.ends_with(JOURNAL_SUFFIX) && !f.rel.contains('/') {
            if let Ok(r) = serde_json::from_slice::<RunRecord>(&history.read(&f.rel)?) {
                runs.push(r);
            }
        }
    }
    runs.sort_by(|a, b| b.started.cmp(&a.started).then(b.run_id.cmp(&a.run_id)));
    Ok(runs)
}

/// Runs that were cut off (device died, app killed). Apps call this on launch,
/// when no run is in progress, and show the user what it returns.
///
/// Each one gets a README explaining what happened and where the backup is, and
/// is then recorded as failed ("interrupted ..."), so it's reported only once.
pub fn interrupted_runs(history: &dyn Dir) -> Result<Vec<RunRecord>> {
    let runs: Vec<RunRecord> = list_runs(history)?.into_iter().filter(|r| r.interrupted()).collect();
    for r in &runs {
        let _ = history.write(&readme_name(&r.run_id), crate::log::problem_log(r).as_bytes());
        let mut done = r.clone();
        done.error = Some(format!(
            "Interrupted while {} ({} of {} {}). The device probably lost power or the app was closed.",
            stage_words(r.stage),
            r.done,
            r.total,
            progress_unit(r.stage)
        ));
        done.stage = Stage::Failed;
        if let Ok(json) = serde_json::to_string_pretty(&done) {
            let _ = history.write(&journal_name(&r.run_id), json.as_bytes());
        }
    }
    Ok(runs)
}

/// What progress counts in a stage: every file while backing up, only the images
/// being shrunk while shrinking.
pub fn progress_unit(stage: Stage) -> &'static str {
    if stage == Stage::Shrinking { "images" } else { "files" }
}

pub fn stage_words(stage: Stage) -> &'static str {
    match stage {
        Stage::Started => "starting",
        Stage::BackingUp => "making the backup",
        Stage::BackupComplete => "finishing the backup",
        Stage::Shrinking => "shrinking images",
        Stage::Completed => "completed",
        Stage::Failed => "failed",
    }
}
