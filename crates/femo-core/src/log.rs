//! Plain-text run log. Apps show it as the run history; a copy is saved as
//! README.txt next to each output folder so the folder explains itself.

use std::fmt::Write;

use crate::history::{RunRecord, Stage};
use crate::RunReport;

/// File name of a run's CSV log.
pub fn csv_name(run_id: &str) -> String {
    format!("FEMO-run-{run_id}-log.csv")
}

/// Quote a CSV field (game names often contain commas).
fn csv_field(v: &str) -> String {
    if v.contains([',', '"', '\n']) {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v.to_string()
    }
}

/// Every file in the run with its status. Opens in Excel / Google Sheets.
pub fn csv_log(r: &RunReport) -> String {
    // Readme on top, one line per row in column A, so the CSV explains itself in
    // Excel / Sheets. The file table starts after the blank row.
    let mut s = String::new();
    for line in run_log(r).lines() {
        let _ = writeln!(s, "{}", csv_field(line));
    }
    s.push('\n');
    s.push_str("file,status,width_before,height_before,width_after,height_after,bytes_before,bytes_after\n");
    let dim = |d: Option<(u32, u32)>, i: usize| d.map(|d| if i == 0 { d.0 } else { d.1 }.to_string()).unwrap_or_default();
    for f in &r.files {
        let path = f.rel_path.to_string_lossy().replace('\\', "/");
        let _ = writeln!(
            s,
            "{},{},{},{},{},{},{},{}",
            csv_field(&path),
            f.status.as_str(),
            dim(f.from, 0),
            dim(f.from, 1),
            dim(f.to, 0),
            dim(f.to, 1),
            f.bytes_before,
            f.bytes_after
        );
    }
    s
}

/// Short result for lists of past runs.
pub(crate) fn one_line(r: &RunReport) -> String {
    let n = r.shrunk;
    format!(
        "Shrunk {n} image{}: {} to {}",
        if n == 1 { "" } else { "s" },
        mb(r.bytes_before),
        mb(r.bytes_after)
    )
}

fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0)
}

/// "2612061430" -> "20 26-12-06 14:30" style description.
fn describe_run_id(id: &str) -> Option<String> {
    let d = id.get(..10)?;
    if !d.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(format!("20{}-{}-{} at {}:{}", &d[0..2], &d[2..4], &d[4..6], &d[6..8], &d[8..10]))
}

/// Written into the backup right after it's complete, before shrinking starts.
/// Only still present if the run was interrupted (e.g. the battery died).
pub(crate) fn interim_note(r: &RunReport) -> String {
    let p = &r.plan;
    let name = &p.media_name;
    format!(
        "FEMO run {id} (started {when})\n\
         \n\
         THIS BACKUP IS COMPLETE. Every file of {name} was copied and verified here\n\
         before anything was changed.\n\
         \n\
         If you are reading this note, the shrinking step was interrupted (for example the\n\
         battery died). Your {name} folder may be partly shrunk; that is safe to use.\n\
         \n\
         To get your originals back: delete the {name} folder at\n\
         {media}\n\
         and move the {name} folder from here into its place. No renaming needed.\n",
        id = r.run_id,
        when = r.started,
        media = p.media,
    )
}

pub fn run_log(r: &RunReport) -> String {
    let p = &r.plan;
    let name = &p.media_name;
    let mut s = String::new();
    let line = "=".repeat(60);
    let _ = writeln!(s, "FEMO (Frontend Media Optimizer) run report");
    let _ = writeln!(s, "{line}");
    let _ = writeln!(s, "Date:        {}", r.started);
    let _ = writeln!(s, "Run ID:      {}", r.run_id);
    let _ = writeln!(s, "FEMO:        v{}", r.femo_version);
    let target = if p.target.max_width == p.target.max_height {
        format!("fit inside {0}x{0} px (longest side up to {0} px)", p.target.max_width)
    } else {
        format!("fit inside {}x{} px", p.target.max_width, p.target.max_height)
    };
    let _ = writeln!(s, "Target:      {target}");
    let _ = writeln!(s, "Picked:      {}", p.media);
    let _ = writeln!(s);

    let _ = writeln!(s, "Shrunk:      {} (images shrunk in place)", p.media);
    match &p.backup {
        Some(b) => {
            let _ = writeln!(s, "Backup:      {}", b.folder.display());
            let _ = writeln!(s, "             FULL BACKUP of the {name} folder, exactly as it was before shrinking.");
            let _ = writeln!(s, "             Every file was copied and verified before anything was shrunk.");
            let _ = writeln!(s);
            let _ = writeln!(s, "To undo: delete the {name} folder at the picked location, then move the {name}");
            let _ = writeln!(s, "folder from the backup into its place. No renaming needed.");
            let _ = writeln!(s);
            let _ = writeln!(s, "Reading the backup folder name: {}", b.top);
            let _ = writeln!(s, "  FEMO-original = full backup of your originals");
            let _ = writeln!(s, "  {} = run ID: the date and time of the run as yymmddHHMM", r.run_id);
            if let Some(when) = describe_run_id(&r.run_id) {
                let _ = writeln!(s, "  ({when})");
            }
            let _ = writeln!(s, "  A trailing -2, -3 means more than one run in the same minute.");
        }
        None => {
            let _ = writeln!(s, "Backup:      SKIPPED (chosen by you). The original images were replaced and");
            let _ = writeln!(s, "             can't be restored by FEMO.");
        }
    }
    let _ = writeln!(s);

    let others = p.entries.len() - p.shrink_count() - r.unreadable.len();
    let _ = writeln!(s, "Summary");
    let _ = writeln!(s, "{}", "-".repeat(60));
    let _ = writeln!(s, "Files in folder:          {}", p.entries.len());
    let _ = writeln!(s, "Images shrunk:            {}", r.shrunk);
    let _ = writeln!(s, "Unchanged (already fit, not images, GIFs): {others}");
    let _ = writeln!(s, "Kept, shrinking made them bigger: {}", r.kept_original.len());
    let _ = writeln!(s, "Unreadable, left as-is:   {}", r.unreadable.len());
    let _ = writeln!(s, "Failed to write:          {}", r.failed.len());
    let _ = writeln!(s, "Folder size:              {} -> {}", mb(r.bytes_before), mb(r.bytes_after));
    if r.bytes_before > 0 {
        let saved = 100.0 * (1.0 - r.bytes_after as f64 / r.bytes_before as f64);
        let _ = writeln!(s, "Saved:                    {} ({saved:.0}%)", mb(r.bytes_before.saturating_sub(r.bytes_after)));
    }

    let section = |s: &mut String, title: &str, items: &[String]| {
        if items.is_empty() {
            return;
        }
        let _ = writeln!(s);
        let _ = writeln!(s, "{title} ({})", items.len());
        let _ = writeln!(s, "{}", "-".repeat(60));
        for i in items {
            let _ = writeln!(s, "{i}");
        }
    };
    section(&mut s, "Kept at original size (shrinking would have made them bigger)",
        &r.kept_original.iter().map(|p| p.display().to_string()).collect::<Vec<_>>());
    section(&mut s, "Unreadable images, left as-is",
        &r.unreadable.iter().map(|p| p.display().to_string()).collect::<Vec<_>>());
    section(&mut s, "Failed to write (originals are in the backup)",
        &r.failed.iter().map(|(p, e)| format!("{}: {e}", p.display())).collect::<Vec<_>>());
    let _ = writeln!(s);
    let _ = writeln!(s, "Full list of every file and what happened to it:");
    let _ = writeln!(s, "  {}", csv_name(&r.run_id));
    if cfg!(target_os = "android") {
        let _ = writeln!(s, "  In the FEMO app: tap the clock button (Past runs), open this run and tap Share.");
    } else {
        let _ = writeln!(s, "  In FEMO's logs folder, next to FEMO.exe. Open it in Excel or Google Sheets.");
    }
    s
}

/// README for a run that failed with an error, or was cut off (battery, crash).
pub fn problem_log(r: &RunRecord) -> String {
    let mut s = String::new();
    let interrupted = r.interrupted();
    let _ = writeln!(s, "FEMO run {}: {}", r.run_id, if interrupted { "INTERRUPTED" } else { "FAILED" });
    let _ = writeln!(s, "{}", "=".repeat(60));
    let _ = writeln!(s, "Started:     {}", r.started);
    let _ = writeln!(s, "Last update: {}", r.updated);
    let _ = writeln!(s, "Folder:      {}", r.media);
    let _ = writeln!(s, "Target:      fit inside {} px", r.target);
    let _ = writeln!(s, "Backup:      {}", r.backup.as_deref().unwrap_or("SKIPPED (chosen by you)"));
    let _ = writeln!(s);
    if interrupted {
        let _ = writeln!(s, "The run stopped without finishing (for example the battery died or the app");
        let _ = writeln!(s, "was closed). Nothing reported an error; FEMO simply stopped.");
    } else if let Some(e) = &r.error {
        let _ = writeln!(s, "Error: {e}");
    }
    let _ = writeln!(s);
    let name = &r.media_name;
    let backup_ok = matches!(r.stage, Stage::BackupComplete | Stage::Shrinking);
    let progress = if r.total > 0 { format!(" ({} of {} {})", r.done, r.total, crate::history::progress_unit(r.stage)) } else { String::new() };
    let _ = match r.stage {
        Stage::Started => writeln!(s, "Stopped before anything was copied or changed. Your {name} folder is untouched."),
        Stage::BackingUp => writeln!(s,
            "Stopped while making the backup{progress}. Your {name} folder is untouched.\n\
             The unfinished backup is marked \"(incomplete)\" and is removed on the next run."),
        Stage::BackupComplete => writeln!(s,
            "The backup was complete, and shrinking had not started. Your {name} folder is untouched."),
        Stage::Shrinking => writeln!(s,
            "Stopped while shrinking{progress}. Your {name} folder is partly shrunk.\n\
             Every image is either fully shrunk or untouched (never half-written), so the\n\
             folder is safe to use. Running FEMO again on it finishes the job."),
        Stage::Completed => writeln!(s, "The run finished."),
        Stage::Failed => writeln!(s, "Last stage reached: see the error above. If shrinking had started, every image\n\
             is either fully shrunk or untouched."),
    };
    if backup_ok || (r.stage == Stage::Failed && r.backup.is_some()) {
        if let Some(b) = &r.backup {
            let _ = writeln!(s);
            let _ = writeln!(s, "To get your originals back: delete the {name} folder at");
            let _ = writeln!(s, "{}", r.media);
            let _ = writeln!(s, "and move the {name} folder from {b} into its place.");
            let _ = writeln!(s, "(If that backup folder still ends in \"(incomplete)\", it is not a full backup.)");
        }
    }
    s
}
