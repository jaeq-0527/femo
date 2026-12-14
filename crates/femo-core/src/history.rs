//! Run history, kept in the app's own data folder (not next to the media).
//!
//! Every real run gets `<history>/<run id>/` with:
//! - `run.json`: a journal updated at each stage and every few images while
//!   shrinking. If the device dies (battery, crash), the journal is left at the
//!   last stage reached, so the next launch can tell the user the run was
//!   interrupted, how far it got, and where the backup is.
//! - `README.txt` and `FEMO-run-<id>-log.csv` once the run finishes, or a
//!   README describing the error if it failed.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::storage::{join, Dir};
use crate::{FemoError, Result, RunReport};

pub const JOURNAL_NAME: &str = "run.json";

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
    folder: String,
    record: Mutex<RunRecord>,
}

impl<'a> Journal<'a> {
    pub(crate) fn start(history: &'a dyn Dir, mut record: RunRecord) -> Result<Self> {
        // The run ID was chosen to be free in the history folder (see plan()).
        let folder = record.run_id.clone();
        history.create_dir_all(&folder)?;
        record.stage = Stage::Started;
        record.updated = now();
        let j = Self { dir: history, folder, record: Mutex::new(record) };
        j.save()?;
        Ok(j)
    }

    fn save(&self) -> Result<()> {
        let r = self.record.lock().unwrap();
        let json = serde_json::to_string_pretty(&*r)
            .map_err(|e| FemoError::Io { path: JOURNAL_NAME.into(), source: std::io::Error::other(e) })?;
        self.dir.write(&join(&self.folder, JOURNAL_NAME), json.as_bytes())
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
        let _ = self.dir.write(&join(&self.folder, &crate::log::csv_name(&report.run_id)), crate::log::csv_log(report).as_bytes());
        let _ = self.dir.write(&join(&self.folder, "README.txt"), crate::log::run_log(report).as_bytes());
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
        let _ = self.dir.write(&join(&self.folder, "README.txt"), crate::log::problem_log(&r).as_bytes());
    }
}

/// All runs in the history folder, newest first.
pub fn list_runs(history: &dyn Dir) -> Result<Vec<RunRecord>> {
    let mut runs = Vec::new();
    for f in history.list()?.files {
        if f.rel.ends_with(&format!("/{JOURNAL_NAME}")) && f.rel.matches('/').count() == 1 {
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
        let _ = history.write(&join(&r.run_id, "README.txt"), crate::log::problem_log(r).as_bytes());
        let mut done = r.clone();
        done.error = Some(format!(
            "Interrupted while {} ({} of {} files). The device probably lost power or the app was closed.",
            stage_words(r.stage),
            r.done,
            r.total
        ));
        done.stage = Stage::Failed;
        if let Ok(json) = serde_json::to_string_pretty(&done) {
            let _ = history.write(&join(&r.run_id, JOURNAL_NAME), json.as_bytes());
        }
    }
    Ok(runs)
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
