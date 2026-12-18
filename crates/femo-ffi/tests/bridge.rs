//! Runs the Android bridge end to end against a fake `Tree` that behaves like
//! Android's folder picker: no overwriting, no rename-over, detached fds.

use std::fs;
use std::os::fd::IntoRawFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use femo_ffi::*;

struct FakeTree {
    root: PathBuf,
    label: String,
}

fn err(m: impl std::fmt::Display) -> FemoFfiError {
    FemoFfiError::Failed { reason: m.to_string() }
}

impl FakeTree {
    fn new(root: &Path, label: &str) -> Arc<dyn Tree> {
        fs::create_dir_all(root).unwrap();
        Arc::new(FakeTree { root: root.to_path_buf(), label: label.into() })
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

impl Tree for FakeTree {
    fn name(&self) -> String {
        self.root.file_name().unwrap().to_string_lossy().into()
    }
    fn location(&self) -> String {
        self.label.clone()
    }
    fn list(&self) -> Result<TreeListing, FemoFfiError> {
        let mut l = TreeListing::default();
        fn walk(base: &Path, dir: &Path, l: &mut TreeListing) {
            for e in fs::read_dir(dir).unwrap() {
                let e = e.unwrap();
                let rel = e.path().strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
                if e.file_type().unwrap().is_dir() {
                    l.dirs.push(rel);
                    walk(base, &e.path(), l);
                } else {
                    l.files.push(TreeFile { rel, bytes: e.metadata().unwrap().len() });
                }
            }
        }
        walk(&self.root, &self.root, &mut l);
        Ok(l)
    }
    fn exists(&self, rel: String) -> bool {
        self.p(&rel).exists()
    }
    fn size(&self, rel: String) -> Result<u64, FemoFfiError> {
        fs::metadata(self.p(&rel)).map(|m| m.len()).map_err(err)
    }
    fn open_read(&self, rel: String) -> Result<i32, FemoFfiError> {
        Ok(fs::File::open(self.p(&rel)).map_err(err)?.into_raw_fd())
    }
    fn create_file(&self, rel: String) -> Result<i32, FemoFfiError> {
        let f = fs::OpenOptions::new().write(true).create_new(true).open(self.p(&rel)).map_err(err)?;
        Ok(f.into_raw_fd())
    }
    fn create_dir_all(&self, rel: String) -> Result<(), FemoFfiError> {
        fs::create_dir_all(self.p(&rel)).map_err(err)
    }
    fn delete(&self, rel: String) -> Result<(), FemoFfiError> {
        let p = self.p(&rel);
        if p.is_dir() { fs::remove_dir_all(p) } else { fs::remove_file(p) }.map_err(err)
    }
    fn rename(&self, rel: String, new_name: String) -> Result<(), FemoFfiError> {
        let from = self.p(&rel);
        let to = from.parent().unwrap().join(&new_name);
        if to.exists() {
            return Err(err(format!("{new_name} already exists")));
        }
        fs::rename(from, to).map_err(err)
    }
    fn available_space(&self) -> Result<u64, FemoFfiError> {
        Ok(10 * 1024 * 1024 * 1024)
    }
}

struct Progress(Mutex<Vec<(RunStage, u64, u64)>>);
impl ProgressListener for Progress {
    fn on_progress(&self, stage: RunStage, done: u64, total: u64) {
        self.0.lock().unwrap().push((stage, done, total));
    }
}

fn make_media(root: &Path) {
    fs::create_dir_all(root.join("snes/covers")).unwrap();
    for i in 0..6 {
        let img = image::RgbImage::from_fn(900, 1200, |x, y| image::Rgb([(x % 255) as u8, (y % 255) as u8, (i * 40) as u8]));
        img.save(root.join(format!("snes/covers/game{i}.jpg"))).unwrap();
    }
    image::RgbImage::new(100, 100).save(root.join("snes/small.png")).unwrap();
    fs::write(root.join("snes/gamelist.xml"), "<gameList/>").unwrap();
    fs::create_dir_all(root.join("empty")).unwrap();
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("femo-ffi-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    d
}

#[test]
fn sizes_are_100_75_50() {
    let s = suggest_sizes(1280, 720);
    assert_eq!(s.iter().map(|o| o.size).collect::<Vec<_>>(), vec![720, 540, 360]);
    assert!(s[1].recommended);
}

#[test]
fn full_run_with_backup() {
    let base = tmp("backup");
    make_media(&base.join("media"));
    let originals: Vec<_> = (0..6).map(|i| fs::read(base.join(format!("media/snes/covers/game{i}.jpg"))).unwrap()).collect();
    let media = FakeTree::new(&base.join("media"), "Internal storage/media");
    let save = FakeTree::new(&base.join("Download"), "Internal storage/Download");
    let history = base.join("app/logs");

    let scanned = scan_folder(media.clone()).unwrap();
    assert_eq!(scanned.image_count(), 7);
    assert_eq!(scanned.summary(540).over_count, 6);

    let p = preview(media.clone(), Some(save.clone()), history.to_string_lossy().into(), 540).unwrap();
    assert_eq!(p.shrink_count, 6);
    assert!(p.has_space);
    assert!(!base.join("Download").read_dir().unwrap().any(|_| true), "preview must write nothing");

    let prog = Arc::new(Progress(Mutex::new(vec![])));
    let r = run(media.clone(), Some(save.clone()), history.to_string_lossy().into(), 540, prog.clone()).unwrap();
    assert_eq!(r.shrunk, 6);
    assert!(r.bytes_after < r.bytes_before);

    // Backup is a complete drop-in copy with the originals byte-for-byte.
    let backup = base.join("Download").join(r.backup_folder.clone().unwrap());
    for (i, orig) in originals.iter().enumerate() {
        assert_eq!(&fs::read(backup.join(format!("snes/covers/game{i}.jpg"))).unwrap(), orig);
    }
    assert!(backup.join("snes/gamelist.xml").exists() && backup.join("empty").is_dir());

    // Shrunk in place, same names, no temp files left.
    for i in 0..6 {
        let (w, h) = image::image_dimensions(base.join(format!("media/snes/covers/game{i}.jpg"))).unwrap();
        assert!(w <= 540 && h <= 540, "{w}x{h}");
    }
    let leftovers: Vec<_> = walk(&base).into_iter().filter(|p| p.to_string_lossy().ends_with(".femo-tmp")).collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    // Logs in the app's history folder.
    assert!(history.join(&r.readme_name).exists() && history.join(&r.csv_name).exists());
    let runs = past_runs(history.to_string_lossy().into()).unwrap();
    assert_eq!(runs.len(), 1);
    assert!(runs[0].result.as_deref().unwrap_or("").starts_with("Shrunk 6 images"), "{:?}", runs[0].result);
    assert!(interrupted_runs(history.to_string_lossy().into()).unwrap().is_empty());

    // Backup finished before shrinking started.
    let events = prog.0.lock().unwrap();
    let first_shrink = events.iter().position(|e| e.0 == RunStage::Shrinking).unwrap();
    assert!(events[..first_shrink].iter().all(|e| e.0 == RunStage::BackingUp));
    assert!(events[first_shrink - 1].1 == events[first_shrink - 1].2, "backup reached 100% first");
    // Shrink progress counts only the 6 images being shrunk, not all 9 files.
    assert!(events[first_shrink..].iter().all(|e| e.2 == 6), "{:?}", &events[first_shrink..]);
    assert_eq!(events.last().unwrap().1, 6);
}

#[test]
fn skip_backup_and_refuse_backup_inside_media() {
    let base = tmp("skip");
    make_media(&base.join("media"));
    let media = FakeTree::new(&base.join("media"), "Internal storage/media");
    let inside = FakeTree::new(&base.join("media/snes"), "Internal storage/media/snes");
    let history = base.join("logs").to_string_lossy().to_string();

    let e = preview(media.clone(), Some(inside), history.clone(), 540).unwrap_err();
    assert!(e.to_string().to_lowercase().contains("inside"), "{e}");

    let prog = Arc::new(Progress(Mutex::new(vec![])));
    let r = run(media, None, history, 540, prog.clone()).unwrap();
    assert_eq!(r.shrunk, 6);
    assert!(r.backup_folder.is_none());
    assert!(prog.0.lock().unwrap().iter().all(|e| e.0 == RunStage::Shrinking));
}

fn walk(d: &Path) -> Vec<PathBuf> {
    let mut v = vec![];
    for e in fs::read_dir(d).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() { v.extend(walk(&p)) } else { v.push(p) }
    }
    v
}
