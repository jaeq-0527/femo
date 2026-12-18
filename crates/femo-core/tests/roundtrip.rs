use std::fs;
use std::path::{Path, PathBuf};

use femo_core::{optimize, scan, FemoError, LocalDir, OptimizeOptions, Target};

fn top_name(p: &Path) -> String {
    p.parent().unwrap().file_name().unwrap().to_string_lossy().into_owned()
}
use image::{ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};

fn noisy_rgb(w: u32, h: u32) -> RgbImage {
    RgbImage::from_fn(w, h, |x, y| Rgb([(x * 7 % 256) as u8, (y * 13 % 256) as u8, ((x ^ y) % 256) as u8]))
}

fn files(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    for e in fs::read_dir(root).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() { out.extend(files(&p)) } else { out.push(p) }
    }
    out
}

fn snapshot(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<_> = files(root)
        .into_iter()
        .map(|p| (p.strip_prefix(root).unwrap().display().to_string(), fs::read(&p).unwrap()))
        .collect();
    v.sort();
    v
}

fn make_media(dir: &Path) -> PathBuf {
    let media = dir.join("card/snes");
    fs::create_dir_all(media.join("covers")).unwrap();
    fs::create_dir_all(media.join("empty")).unwrap();
    noisy_rgb(1000, 1400).save(media.join("covers/a.jpg")).unwrap();
    RgbaImage::from_pixel(1200, 400, Rgba([10, 20, 30, 0])).save(media.join("covers/marquee.png")).unwrap();
    noisy_rgb(200, 200).save(media.join("covers/small.png")).unwrap();
    noisy_rgb(900, 900).save_with_format(media.join("covers/mislabeled.png"), ImageFormat::Jpeg).unwrap();
    fs::write(media.join("gamelist.xml"), "<gameList/>").unwrap();
    media
}

fn run(media: &Path, save_to: &Path, preview: bool) -> femo_core::Result<femo_core::RunReport> {
    let opts = OptimizeOptions { preview, ..Default::default() };
    let m = LocalDir::open(media)?;
    let s = LocalDir::open_or_create(save_to)?;
    // App logs live next to the Save-to folder in these tests.
    let h = LocalDir::open_or_create(&save_to.parent().unwrap().join("logs"))?;
    optimize(&m, Some(&s), Some(&h), Target::square(400), &opts, None)
}

fn scan_dir(dir: &Path) -> femo_core::ScanReport {
    scan(&LocalDir::open(dir).unwrap()).unwrap()
}

fn all_fit(dir: &Path) -> bool {
    scan_dir(dir).images.iter().all(|i| Target::square(400).fits(i.width, i.height))
}

#[test]
fn in_place_keeps_full_dropin_backup() {
    let tmp = tempfile::tempdir().unwrap();
    let media = make_media(tmp.path());
    let out = tmp.path().join("Downloads");
    let before = snapshot(&media);

    let r = run(&media, &out, false).unwrap();
    assert_eq!(r.shrunk, 3);
    assert!(all_fit(&media));

    // Backup is a complete copy whose inner folder has the exact original name.
    let backup = &r.plan.backup.as_ref().unwrap().folder;
    assert_eq!(backup.file_name().unwrap(), "snes");
    assert!(top_name(backup).starts_with("FEMO-original-"), "{}", top_name(backup));
    assert_eq!(backup.parent().unwrap().parent().unwrap(), dunce::canonicalize(&out).unwrap());
    assert!(backup.join("empty").is_dir());
    assert_eq!(snapshot(backup), before);

    // Only README.txt sits next to the backup (not inside it); the CSV is in the logs.
    let readme = fs::read_to_string(backup.parent().unwrap().join("README.txt")).unwrap();
    assert!(readme.contains("FULL BACKUP of the snes folder"));
    assert!(readme.contains("Images shrunk:            3"));
    assert!(readme.contains(&format!("FEMO-run-{}-log.csv", r.run_id)));
    assert!(readme.contains("In FEMO's logs folder, next to FEMO.exe"));
    let mut beside: Vec<_> = fs::read_dir(backup.parent().unwrap()).unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    beside.sort();
    assert_eq!(beside, vec!["README.txt".to_string(), "snes".to_string()]);
    let logs = tmp.path().join("logs");
    let csv = fs::read_to_string(logs.join(format!("FEMO-run-{}-log.csv", r.run_id))).unwrap();
    assert!(csv.starts_with("FEMO (Frontend Media Optimizer) run report"));
    assert!(csv.contains("Reading the backup folder name"));
    let table = csv.split("\n\nfile,status,").nth(1).expect("table after blank row");
    assert!(table.contains("covers/a.jpg,shrunk,1000,1400,286,400,"));
    assert!(table.contains("covers/small.png,unchanged,"));
    assert_eq!(table.lines().count(), 1 + 5); // rest of header line + every file
    assert!(!backup.join("README.txt").exists());

    // Plug-and-play swap back: delete the shrunk folder, move the backup in. No renaming.
    fs::remove_dir_all(&media).unwrap();
    fs::rename(backup, &media).unwrap();
    assert_eq!(snapshot(&media), before);
}

#[test]
fn second_run_gets_its_own_backup_and_keeps_formats() {
    let tmp = tempfile::tempdir().unwrap();
    let media = make_media(tmp.path());
    let out = tmp.path().join("Downloads");
    let r = run(&media, &out, false).unwrap();
    let mis = scan_dir(&media).images.into_iter().find(|i| i.rel_path.ends_with("mislabeled.png")).unwrap();
    assert_eq!(mis.format, "jpg", "JPEG named .png must stay JPEG");

    // Running again in the same minute: a new dated folder; the first backup is untouched.
    let first = snapshot(&r.plan.backup.as_ref().unwrap().folder);
    let r2 = run(&media, &out, false).unwrap();
    assert_ne!(r2.plan.backup.as_ref().unwrap().folder, r.plan.backup.as_ref().unwrap().folder);
    assert_eq!(r2.plan.backup.as_ref().unwrap().folder.file_name().unwrap(), "snes");
    assert_eq!(snapshot(&r.plan.backup.as_ref().unwrap().folder), first);
    assert_eq!(r2.shrunk, 0, "already shrunk");
}

#[test]
fn preview_writes_nothing_and_output_inside_media_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let media = make_media(tmp.path());
    let out = tmp.path().join("Downloads");
    let r = run(&media, &out, true).unwrap();
    assert_eq!(r.plan.shrink_count(), 3);
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0, "preview wrote into Save-to");

    let inside = media.join("out");
    let e = run(&media, &inside, false);
    assert!(matches!(e, Err(FemoError::OutputInsideMedia(_))));
    assert_eq!(fs::read_dir(&inside).unwrap().count(), 0);
}

#[test]
fn read_only_originals_are_backed_up_and_shrunk() {
    // Files copied off a handheld or SD card are often marked read-only.
    let tmp = tempfile::tempdir().unwrap();
    let media = make_media(tmp.path());
    let before = snapshot(&media);
    for f in files(&media) {
        let mut perm = fs::metadata(&f).unwrap().permissions();
        perm.set_readonly(true);
        fs::set_permissions(&f, perm).unwrap();
    }
    let out = tmp.path().join("Downloads");
    let r = run(&media, &out, false).unwrap();
    assert_eq!(r.shrunk, 3);
    assert!(r.failed.is_empty(), "{:?}", r.failed);
    let backup = &r.plan.backup.as_ref().unwrap().folder;
    assert_eq!(snapshot(backup), before);
    // Backup copies are ordinary writable files (so they can be flushed and deleted).
    assert!(files(backup).iter().all(|f| !fs::metadata(f).unwrap().permissions().readonly()));
}
