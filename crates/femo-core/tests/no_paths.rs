//! Runs the engine on an in-memory `Dir` with no filesystem paths at all, the way
//! Android's folder picker (document URIs) will. If this passes, the engine doesn't
//! secretly depend on plain paths.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::sync::{Arc, Mutex};

use femo_core::{interrupted_runs, list_runs, optimize, Dir, FileMeta, Listing, OptimizeOptions, Result, Stage, Target};
use image::{ImageFormat, Rgb, RgbImage};

#[derive(Default)]
struct MemDir {
    name: String,
    files: Mutex<BTreeMap<String, Vec<u8>>>,
    dirs: Mutex<BTreeSet<String>>,
    free: u64,
    /// Shared, ordered record of every write/rename across folders.
    events: Option<Arc<Mutex<Vec<String>>>>,
    /// Simulate the battery dying: panic on this write number (1-based).
    die_on_write: Option<usize>,
    /// Simulate a write error (e.g. card removed): fail every write after this many.
    error_after_writes: Option<usize>,
    writes: std::sync::atomic::AtomicUsize,
}

impl MemDir {
    fn log(&self, e: String) {
        if let Some(ev) = &self.events {
            ev.lock().unwrap().push(e);
        }
    }
}

fn missing(rel: &str) -> femo_core::FemoError {
    femo_core::FemoError::Io { path: rel.into(), source: std::io::Error::from(std::io::ErrorKind::NotFound) }
}

impl Dir for MemDir {
    fn name(&self) -> String { self.name.clone() }
    fn location(&self) -> String { format!("content://picker/{}", self.name) }
    fn list(&self) -> Result<Listing> {
        Ok(Listing {
            files: self.files.lock().unwrap().iter().map(|(k, v)| FileMeta { rel: k.clone(), bytes: v.len() as u64 }).collect(),
            dirs: self.dirs.lock().unwrap().iter().cloned().collect(),
        })
    }
    fn read(&self, rel: &str) -> Result<Vec<u8>> {
        self.files.lock().unwrap().get(rel).cloned().ok_or_else(|| missing(rel))
    }
    fn exists(&self, rel: &str) -> bool {
        self.files.lock().unwrap().contains_key(rel) || self.dirs.lock().unwrap().contains(rel)
    }
    fn size(&self, rel: &str) -> Result<u64> { Ok(self.read(rel)?.len() as u64) }
    fn create_dir_all(&self, rel: &str) -> Result<()> {
        let mut d = self.dirs.lock().unwrap();
        let mut acc = String::new();
        for part in rel.split('/') {
            acc = if acc.is_empty() { part.to_string() } else { format!("{acc}/{part}") };
            d.insert(acc.clone());
        }
        Ok(())
    }
    fn write(&self, rel: &str, data: &[u8]) -> Result<()> {
        let n = self.writes.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        if self.die_on_write == Some(n) {
            panic!("power lost");
        }
        if self.error_after_writes.is_some_and(|max| n > max) {
            return Err(femo_core::FemoError::Io {
                path: rel.into(),
                source: std::io::Error::other("card removed"),
            });
        }
        self.log(format!("write {}:{rel}", self.name));
        self.files.lock().unwrap().insert(rel.to_string(), data.to_vec());
        Ok(())
    }
    fn rename(&self, from: &str, to: &str) -> Result<()> {
        self.log(format!("rename {}:{from} -> {to}", self.name));
        let re = |k: &String| k == from || k.starts_with(&format!("{from}/"));
        let swap = |k: &String| format!("{to}{}", &k[from.len()..]);
        let mut f = self.files.lock().unwrap();
        let moved: Vec<_> = f.keys().filter(|k| re(k)).cloned().collect();
        for k in moved { let v = f.remove(&k).unwrap(); f.insert(swap(&k), v); }
        let mut d = self.dirs.lock().unwrap();
        let moved: Vec<_> = d.iter().filter(|k| re(k)).cloned().collect();
        for k in moved { d.remove(&k); d.insert(swap(&k)); }
        Ok(())
    }
    fn remove_dir_all(&self, rel: &str) -> Result<()> {
        let p = format!("{rel}/");
        self.files.lock().unwrap().retain(|k, _| !k.starts_with(&p));
        self.dirs.lock().unwrap().retain(|k| k != rel && !k.starts_with(&p));
        Ok(())
    }
    fn available_space(&self) -> Result<u64> { Ok(self.free) }
}

fn jpeg(w: u32, h: u32) -> Vec<u8> {
    let img = RgbImage::from_fn(w, h, |x, y| Rgb([(x * 7 % 256) as u8, (y * 13 % 256) as u8, ((x ^ y) % 256) as u8]));
    let mut buf = Cursor::new(Vec::new());
    img.write_to(&mut buf, ImageFormat::Jpeg).unwrap();
    buf.into_inner()
}

fn media() -> MemDir {
    let m = MemDir { name: "Media".into(), free: u64::MAX, ..Default::default() };
    m.create_dir_all("snes/covers").unwrap();
    m.write("snes/covers/big.jpg", &jpeg(1000, 1400)).unwrap();
    m.write("snes/covers/small.jpg", &jpeg(200, 200)).unwrap();
    m.write("snes/gamelist.xml", b"<gameList/>").unwrap();
    m
}

#[test]
fn in_place_works_without_paths() {
    let media = media();
    let before = media.files.lock().unwrap().clone();
    let save_to = MemDir { name: "Download".into(), free: u64::MAX, ..Default::default() };
    let opts = OptimizeOptions { preview: false, ..Default::default() };
    let r = optimize(&media, Some(&save_to), None, Target::square(400), &opts, None).unwrap();

    let top = &r.plan.backup.as_ref().unwrap().top;
    let out = save_to.files.lock().unwrap();
    for (k, v) in &before {
        assert_eq!(&out[&format!("{top}/Media/{k}")], v, "backup differs: {k}");
    }
    assert!(out.contains_key(&format!("{top}/README.txt")));
    assert!(!out.contains_key(&format!("{top}/FEMO-run-{}-log.csv", r.run_id)), "CSV belongs in the logs only");
    assert!(out.keys().all(|k| !k.contains("incomplete")));
    let now = media.files.lock().unwrap();
    assert!(now["snes/covers/big.jpg"].len() < before["snes/covers/big.jpg"].len());
    assert_eq!(now["snes/covers/small.jpg"], before["snes/covers/small.jpg"]);
}

#[test]
fn not_enough_space_changes_nothing() {
    let media = media();
    let save_to = MemDir { name: "Download".into(), free: 1024, ..Default::default() };
    let opts = OptimizeOptions { preview: false, ..Default::default() };
    let e = optimize(&media, Some(&save_to), None, Target::square(400), &opts, None);
    assert!(matches!(e, Err(femo_core::FemoError::NotEnoughSpace { .. })));
    assert!(save_to.files.lock().unwrap().is_empty());
}

#[test]
fn backup_is_finished_before_any_original_is_touched() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let media = media();
    let media = MemDir { events: Some(events.clone()), ..media };
    let save_to = MemDir { name: "Download".into(), free: u64::MAX, events: Some(events.clone()), ..Default::default() };
    let r = optimize(&media, Some(&save_to), None, Target::square(400), &OptimizeOptions { preview: false, ..Default::default() }, None).unwrap();
    assert_eq!(r.shrunk, 1);

    let ev = events.lock().unwrap();
    let pos = |pred: &dyn Fn(&String) -> bool| ev.iter().position(|e| pred(e));
    let backup_named = pos(&|e| e.starts_with("rename Download:") && e.contains("(incomplete) -> FEMO-original-")).expect("backup renamed");
    let note_written = pos(&|e| e.starts_with("write Download:") && e.ends_with("/README.txt")).expect("interim note");
    let first_original = pos(&|e| e.starts_with("write Media:")).expect("an original was shrunk");
    // Every backup file was written before the backup got its final name.
    let last_backup_file = ev.iter().rposition(|e| e.starts_with("write Download:") && e.contains("(incomplete)/")).unwrap();
    assert!(last_backup_file < backup_named, "{ev:#?}");
    assert!(backup_named < note_written && note_written < first_original, "{ev:#?}");
}

#[test]
fn battery_dies_mid_shrink_backup_is_complete() {
    let media = media();
    media.write("snes/covers/big2.jpg", &jpeg(1200, 1200)).unwrap();
    media.write("snes/covers/big3.jpg", &jpeg(1300, 900)).unwrap();
    let before = media.files.lock().unwrap().clone();
    let writes_so_far = media.writes.load(std::sync::atomic::Ordering::SeqCst);
    // Power dies on the second image FEMO tries to shrink.
    let media = MemDir { die_on_write: Some(writes_so_far + 2), ..media };
    let save_to = MemDir { name: "Download".into(), free: u64::MAX, ..Default::default() };
    let opts = OptimizeOptions { preview: false, threads: 1, ..Default::default() };

    let history = MemDir { name: "history".into(), free: u64::MAX, ..Default::default() };
    let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        optimize(&media, Some(&save_to), Some(&history), Target::square(400), &opts, None)
    }));
    assert!(crashed.is_err(), "expected the simulated power loss");

    // The backup has its final name, every original byte-for-byte, and the note.
    let out = save_to.files.lock().unwrap();
    let top = out.keys().find_map(|k| k.split('/').next().filter(|t| t.starts_with("FEMO-original-"))).unwrap().to_string();
    assert!(!top.contains("incomplete"));
    for (k, v) in &before {
        assert_eq!(&out[&format!("{top}/Media/{k}")], v, "missing from backup: {k}");
    }
    let note = String::from_utf8(out[&format!("{top}/README.txt")].clone()).unwrap();
    assert!(note.contains("THIS BACKUP IS COMPLETE"));

    // The app's history shows the run as interrupted while shrinking...
    let runs = list_runs(&history).unwrap();
    assert_eq!(runs.len(), 1);
    assert!(runs[0].interrupted());
    assert_eq!(runs[0].stage, Stage::Shrinking);
    assert!(runs[0].backup.as_deref().unwrap().contains("FEMO-original-"));

    // ...and on next launch it's reported once, with a README explaining it.
    let found = interrupted_runs(&history).unwrap();
    assert_eq!(found.len(), 1);
    let readme = String::from_utf8(history.read(&format!("FEMO-run-{}-README.txt", found[0].run_id)).unwrap()).unwrap();
    assert!(readme.contains("INTERRUPTED"), "{readme}");
    assert!(readme.contains("partly shrunk"), "{readme}");
    assert!(readme.contains("To get your originals back"), "{readme}");
    assert!(interrupted_runs(&history).unwrap().is_empty(), "reported twice");
    let after = list_runs(&history).unwrap();
    assert_eq!(after[0].stage, Stage::Failed);
    assert!(after[0].error.as_deref().unwrap().contains("Interrupted while shrinking images"));
}

#[test]
fn skipped_backup_still_logs_to_app_history() {
    let media = media();
    let before = media.files.lock().unwrap().clone();
    let history = MemDir { name: "history".into(), free: u64::MAX, ..Default::default() };
    let opts = OptimizeOptions { preview: false, ..Default::default() };
    let r = optimize(&media, None, Some(&history), Target::square(400), &opts, None).unwrap();

    assert_eq!(r.shrunk, 1);
    assert!(r.plan.backup.is_none());
    assert!(media.files.lock().unwrap()["snes/covers/big.jpg"].len() < before["snes/covers/big.jpg"].len());
    // Space needed is only temp room (largest image x threads + margin), not a full copy.
    let largest = before["snes/covers/big.jpg"].len() as u64;
    assert_eq!(r.plan.space_needed, largest * opts.threads as u64 + 20 * 1024 * 1024);

    let runs = list_runs(&history).unwrap();
    assert_eq!(runs[0].stage, Stage::Completed);
    assert!(runs[0].backup.is_none());
    let id = &runs[0].run_id;
    let readme = String::from_utf8(history.read(&format!("FEMO-run-{id}-README.txt")).unwrap()).unwrap();
    assert!(readme.contains("Backup:      SKIPPED"), "{readme}");
    assert!(history.exists(&format!("FEMO-run-{id}-log.csv")));
    assert!(history.exists(&format!("FEMO-run-{id}-journal.json")));
    // Flat: no per-run subfolders in the logs folder.
    assert!(history.list().unwrap().files.iter().all(|f| !f.rel.contains('/')));
}

#[test]
fn failed_run_keeps_its_error_and_leaves_folder_untouched() {
    let media = media();
    let before = media.files.lock().unwrap().clone();
    // The backup drive fails part-way (e.g. card removed).
    let save_to = MemDir { name: "Download".into(), free: u64::MAX, error_after_writes: Some(1), ..Default::default() };
    let history = MemDir { name: "history".into(), free: u64::MAX, ..Default::default() };
    let opts = OptimizeOptions { preview: false, threads: 1, ..Default::default() };
    let e = optimize(&media, Some(&save_to), Some(&history), Target::square(400), &opts, None);
    assert!(e.is_err());

    assert_eq!(*media.files.lock().unwrap(), before, "originals changed after a failed backup");
    assert!(save_to.files.lock().unwrap().keys().all(|k| !k.contains("incomplete")), "partial backup left");
    let runs = list_runs(&history).unwrap();
    assert_eq!(runs[0].stage, Stage::Failed);
    assert!(runs[0].error.as_deref().unwrap().contains("card removed"));
    let readme = String::from_utf8(history.read(&format!("FEMO-run-{}-README.txt", runs[0].run_id)).unwrap()).unwrap();
    assert!(readme.contains("FAILED") && readme.contains("card removed"), "{readme}");
    assert!(interrupted_runs(&history).unwrap().is_empty());
}
