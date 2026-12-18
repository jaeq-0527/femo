//! FEMO.exe: the portable Windows app. One window, four steps:
//! 1. pick the media folder, 2. pick a size, 3. choose where to save the backup
//! (or skip it, after a warning), 4. preview and run.
//!
//! All real work is done by `femo-core` on a background thread, so the window
//! stays responsive. Logs go to a `logs` folder next to FEMO.exe.

// No console window behind the app on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod theme;

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};

use eframe::egui;
use femo_core::{
    default_history_dir, default_save_to, interrupted_runs, optimize, progress_unit, scan, stage_words, suggest_targets, Dir,
    LocalDir, OptimizeOptions, RunRecord, RunReport, ScanReport, Target,
};

/// Title-bar / taskbar icon. (The icon on FEMO.exe itself is embedded by build.rs.)
fn window_icon() -> std::sync::Arc<egui::IconData> {
    let png = include_bytes!("../assets/icon/femo-256.png");
    std::sync::Arc::new(eframe::icon_data::from_png_bytes(png).unwrap_or_default())
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("FEMO: Frontend Media Optimizer")
            .with_inner_size([700.0, 820.0])
            .with_min_inner_size([480.0, 520.0])
            .with_icon(window_icon()),
        ..Default::default()
    };
    eframe::run_native("FEMO", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

/// Messages from background work to the window.
enum Msg {
    Scanned(Result<ScanReport, String>),
    Previewed(Result<RunReport, String>),
    Progress(usize, usize),
    Finished(Result<RunReport, String>),
}

#[derive(Clone, Copy, PartialEq)]
enum SizeChoice {
    Suggested(u32),
    Custom,
}

#[derive(PartialEq)]
enum Busy {
    No,
    Scanning,
    Previewing,
    Running,
}

/// What FEMO remembers between launches. Saved as FEMO-settings.json next to
/// FEMO.exe (or in AppData if that folder isn't writable), beside the logs folder.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Settings {
    #[serde(default)]
    media: Option<PathBuf>,
    #[serde(default)]
    backup: Option<PathBuf>,
    #[serde(default)]
    help_seen: bool,
}

impl Settings {
    fn path(history: &Option<PathBuf>) -> Option<PathBuf> {
        Some(history.as_ref()?.parent()?.join("FEMO-settings.json"))
    }
    fn load(history: &Option<PathBuf>) -> Self {
        Self::path(history)
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self, history: &Option<PathBuf>) {
        if let (Some(p), Ok(json)) = (Self::path(history), serde_json::to_vec_pretty(self)) {
            let _ = std::fs::write(p, json);
        }
    }
}

const HOW_IT_WORKS: [&str; 4] = [
    "Pick your frontend's media folder: box art, screenshots, logos and so on.",
    "FEMO finds images bigger than your screen needs and suggests a size.",
    "Your originals are copied to a backup first. Nothing changes until the backup is complete.",
    "Oversized images are shrunk in place, with the same names and formats, so your frontend keeps working. Images already small enough aren't touched.",
];
const UNDO_HINT: &str = "To undo: delete the shrunk folder and move the backup into its place. No renaming needed.";

struct App {
    history: Option<PathBuf>,
    settings: Settings,
    /// "How it works": opens by itself on the very first launch, then only from "?".
    show_help: bool,
    /// Past runs window; `None` = closed.
    past_runs: Option<Vec<RunRecord>>,
    interrupted: Vec<RunRecord>,

    media: Option<PathBuf>,
    scan: Option<ScanReport>,

    /// Typed into plain text boxes; empty until the user types.
    screen_w: String,
    screen_h: String,
    size: Option<SizeChoice>,
    custom_size: String,

    backup_dir: Option<PathBuf>,
    skip_backup: bool,
    show_skip_popup: bool,

    preview: Option<RunReport>,
    confirm_run: bool,
    progress: (usize, usize),
    /// Progress counts restart when the run moves from backup to shrinking.
    phase: usize,
    result: Option<Result<RunReport, String>>,
    error: Option<String>,

    busy: Busy,
    rx: Option<Receiver<Msg>>,
    /// Development builds only: pre-fill steps from FEMO_DEMO_* env vars so the
    /// window can be screenshotted without clicking through file dialogs.
    demo_preview: bool,
    pending_preview: bool,
    demo_run: bool,
    pending_run: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::install(&cc.egui_ctx);
        let history = default_history_dir();
        let interrupted = history
            .as_ref()
            .and_then(|h| LocalDir::open_or_create(h).ok())
            .and_then(|h| interrupted_runs(&h).ok())
            .unwrap_or_default();
        let settings = Settings::load(&history);
        let show_help = !settings.help_seen;
        let mut app = Self {
            history,
            settings,
            show_help,
            past_runs: None,
            interrupted,
            media: None,
            scan: None,
            screen_w: String::new(),
            screen_h: String::new(),
            size: None,
            custom_size: String::new(),
            backup_dir: None,
            skip_backup: false,
            show_skip_popup: false,
            preview: None,
            confirm_run: false,
            progress: (0, 0),
            phase: 0,
            result: None,
            error: None,
            busy: Busy::No,
            rx: None,
            demo_preview: false,
            pending_preview: false,
            demo_run: false,
            pending_run: false,
        };
        // Bring back the folders from last time, if they still exist.
        if let Some(m) = app.settings.media.clone().filter(|m| m.is_dir()) {
            app.open_media(m, &cc.egui_ctx);
        }
        app.backup_dir = app.settings.backup.clone().filter(|b| b.is_dir());
        app.with_demo(&cc.egui_ctx)
    }

    #[cfg(not(debug_assertions))]
    fn with_demo(self, _ctx: &egui::Context) -> Self {
        self
    }

    #[cfg(debug_assertions)]
    fn with_demo(mut self, ctx: &egui::Context) -> Self {
        let var = |k: &str| std::env::var(k).ok();
        if var("FEMO_DEMO_MEDIA").is_some() {
            self.show_help = var("FEMO_DEMO_HELP").is_some();
        }
        if let Some(m) = var("FEMO_DEMO_MEDIA") {
            self.media = Some(PathBuf::from(&m));
            self.busy = Busy::Scanning;
            let (tx, rx) = channel();
            self.rx = Some(rx);
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let r = LocalDir::open(std::path::Path::new(&m)).and_then(|d| scan(&d)).map_err(|e| e.to_string());
                let _ = tx.send(Msg::Scanned(r));
                ctx.request_repaint();
            });
        }
        if let Some((w, h)) = var("FEMO_DEMO_SCREEN").and_then(|s| s.split_once('x').map(|(a, b)| (a.parse().ok(), b.parse().ok()))) {
            self.screen_w = w.map(|v: u32| v.to_string()).unwrap_or_default();
            self.screen_h = h.map(|v: u32| v.to_string()).unwrap_or_default();
        }
        if let Some(size) = var("FEMO_DEMO_SIZE").and_then(|s| s.parse().ok()) {
            self.size = Some(SizeChoice::Suggested(size));
        }
        self.backup_dir = var("FEMO_DEMO_BACKUP").map(PathBuf::from);
        self.skip_backup = var("FEMO_DEMO_SKIP").is_some();
        self.show_skip_popup = var("FEMO_DEMO_SKIP_POPUP").is_some();
        self.demo_preview = var("FEMO_DEMO_PREVIEW").is_some();
        self.demo_run = var("FEMO_DEMO_RUN").is_some();
        if var("FEMO_DEMO_PAST").is_some() {
            let mut runs = self
                .history
                .as_ref()
                .and_then(|h| LocalDir::open_or_create(h).ok())
                .and_then(|h| femo_core::list_runs(&h).ok())
                .unwrap_or_default();
            runs.sort_by(|a, b| b.run_id.cmp(&a.run_id));
            self.past_runs = Some(runs);
        }
        self
    }

    fn target_size(&self) -> Option<u32> {
        match self.size? {
            SizeChoice::Suggested(s) => Some(s),
            SizeChoice::Custom => parse_px(&self.custom_size).filter(|&v| v >= 16),
        }
    }

    /// Anything changed: the old preview and result no longer apply.
    fn invalidate(&mut self) {
        self.preview = None;
        self.confirm_run = false;
        self.result = None;
        self.error = None;
    }

    fn pick_media(&mut self, ctx: &egui::Context) {
        let mut dlg = rfd::FileDialog::new().set_title("Choose your media folder");
        if let Some(parent) = self.media.as_ref().and_then(|m| m.parent()) {
            dlg = dlg.set_directory(parent);
        }
        let Some(dir) = dlg.pick_folder() else {
            return;
        };
        self.settings.media = Some(dir.clone());
        self.settings.save(&self.history);
        self.open_media(dir, ctx);
    }

    /// Show a media folder and read its image sizes in the background.
    fn open_media(&mut self, dir: PathBuf, ctx: &egui::Context) {
        self.media = Some(dir.clone());
        self.scan = None;
        self.invalidate();
        self.busy = Busy::Scanning;
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = LocalDir::open(&dir).and_then(|d| scan(&d)).map_err(|e| e.to_string());
            let _ = tx.send(Msg::Scanned(r));
            ctx.request_repaint();
        });
    }

    fn pick_backup(&mut self) {
        let mut dlg = rfd::FileDialog::new().set_title("Choose where to save the backup");
        if let Some(d) = self.backup_dir.clone().or_else(default_save_to) {
            dlg = dlg.set_directory(d);
        }
        if let Some(dir) = dlg.pick_folder() {
            self.settings.backup = Some(dir.clone());
            self.settings.save(&self.history);
            self.backup_dir = Some(dir);
            self.skip_backup = false;
            self.invalidate();
        }
    }

    /// Preview (`run == false`) or run, on a background thread.
    fn start(&mut self, ctx: &egui::Context, run: bool) {
        let (Some(media), Some(size)) = (self.media.clone(), self.target_size()) else { return };
        let backup = if self.skip_backup { None } else { self.backup_dir.clone() };
        let history = self.history.clone();
        let (tx, rx) = channel();
        self.rx = Some(rx);
        self.error = None;
        self.busy = if run { Busy::Running } else { Busy::Previewing };
        self.progress = (0, 0);
        self.phase = 0;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let work = || -> Result<RunReport, String> {
                let m = LocalDir::open(&media).map_err(|e| e.to_string())?;
                let b = match &backup {
                    Some(p) if run => Some(LocalDir::open_or_create(p).map_err(|e| e.to_string())?),
                    Some(p) => Some(LocalDir::open(p).map_err(|e| e.to_string())?),
                    None => None,
                };
                let h = if run { history.as_ref().and_then(|h| LocalDir::open_or_create(h).ok()) } else { None };
                let opts = OptimizeOptions { preview: !run, ..Default::default() };
                let tx2 = tx.clone();
                let ctx2 = ctx.clone();
                let progress = move |done: usize, total: usize| {
                    if done % 25 == 0 || done == total {
                        let _ = tx2.send(Msg::Progress(done, total));
                        ctx2.request_repaint();
                    }
                };
                let progress = std::sync::Mutex::new(progress);
                let cb = |d: usize, t: usize| (progress.lock().unwrap())(d, t);
                optimize(
                    &m,
                    b.as_ref().map(|d| d as &dyn Dir),
                    h.as_ref().map(|d| d as &dyn Dir),
                    Target::square(size),
                    &opts,
                    Some(&cb),
                )
                .map_err(|e| e.to_string())
            };
            let r = work();
            let _ = tx.send(if run { Msg::Finished(r) } else { Msg::Previewed(r) });
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        let Some(rx) = &self.rx else { return };
        while let Ok(msg) = rx.try_recv() {
            match msg {
                Msg::Scanned(r) => {
                    self.busy = Busy::No;
                    match r {
                        Ok(s) => self.scan = Some(s),
                        Err(e) => self.error = Some(e),
                    }
                    if std::mem::take(&mut self.demo_preview) {
                        self.pending_preview = true;
                    }
                }
                Msg::Previewed(r) => {
                    self.busy = Busy::No;
                    match r {
                        Ok(p) => self.preview = Some(p),
                        Err(e) => self.error = Some(e),
                    }
                    if std::mem::take(&mut self.demo_run) {
                        self.pending_run = true;
                    }
                }
                Msg::Progress(done, total) => {
                    if done < self.progress.0 {
                        self.phase += 1;
                    }
                    self.progress = (done, total);
                }
                Msg::Finished(r) => {
                    self.busy = Busy::No;
                    self.confirm_run = false;
                    self.preview = None;
                    // The folder changed; rescan figures would be stale.
                    self.scan = None;
                    self.result = Some(r);
                }
            }
        }
    }
}

fn mb(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1_073_741_824.0 {
        format!("{:.1} GB", b / 1_073_741_824.0)
    } else if b >= 100.0 * 1_048_576.0 {
        format!("{:.0} MB", b / 1_048_576.0)
    } else if b >= 1_048_576.0 {
        format!("{:.1} MB", b / 1_048_576.0)
    } else {
        format!("{:.0} KB", (b / 1024.0).max(1.0))
    }
}

/// A plain text box for a whole number of pixels. Non-digits are dropped as you type.
fn number_box(ui: &mut egui::Ui, value: &mut String, hint: &str) -> egui::Response {
    let r = ui.add(egui::TextEdit::singleline(value).hint_text(hint).desired_width(120.0));
    if r.changed() {
        value.retain(|c| c.is_ascii_digit());
        value.truncate(5);
    }
    r
}

/// Parse a typed pixel count; `None` if empty or zero.
fn parse_px(s: &str) -> Option<u32> {
    s.trim().parse().ok().filter(|&v: &u32| v > 0)
}

/// "1 image", "2 images".
fn n(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}


fn open_in_file_manager(path: &std::path::Path) {
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll();
        let ctx = &root.ctx().clone();
        if std::mem::take(&mut self.pending_preview) {
            self.start(ctx, false);
        }
        if std::mem::take(&mut self.pending_run) {
            self.start(ctx, true);
        }
        let idle = self.busy == Busy::No;
        use theme::StepState::{Active, Done, Locked};
        let scanned = self.scan.as_ref().is_some_and(|s| !s.images.is_empty());
        let sized = scanned && self.target_size().is_some();
        let backup_chosen = sized && (self.skip_backup || self.backup_dir.is_some());
        let finished = matches!(self.result, Some(Ok(_)));
        let s1 = if scanned || finished { Done } else { Active };
        let s2 = if finished || sized { Done } else if scanned { Active } else { Locked };
        let s3 = if finished || backup_chosen { Done } else if sized { Active } else { Locked };
        let s4 = if finished { Done } else if backup_chosen { Active } else { Locked };

        egui::CentralPanel::default().show(root, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                let clicks = theme::header(ui);
                if clicks.help {
                    self.show_help = true;
                }
                if clicks.history {
                    let mut runs = self
                        .history
                        .as_ref()
                        .and_then(|h| LocalDir::open_or_create(h).ok())
                        .and_then(|h| femo_core::list_runs(&h).ok())
                        .unwrap_or_default();
                    runs.sort_by(|a, b| b.run_id.cmp(&a.run_id));
                    self.past_runs = Some(runs);
                }

                // Runs cut off last time (battery died, app closed).
                if !self.interrupted.is_empty() {
                    ui.add_space(6.0);
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.colored_label(theme::warn(ui), "A previous run didn't finish");
                        for r in &self.interrupted {
                            ui.label(format!(
                                "{} ({}): stopped while {} ({} of {} {}).",
                                r.media_name,
                                r.started,
                                stage_words(r.stage),
                                r.done,
                                r.total,
                                progress_unit(r.stage)
                            ));
                            if let Some(b) = &r.backup {
                                ui.label(format!("Your full backup is in: {b}"));
                            }
                        }
                        ui.horizontal(|ui| {
                            if let Some(h) = &self.history {
                                if ui.button("Open logs").clicked() {
                                    open_in_file_manager(h);
                                }
                            }
                            if ui.button("Dismiss").clicked() {
                                self.interrupted.clear();
                            }
                        });
                    });
                }

                // 1. Folder
                theme::step_card(ui, 1, "Choose your media folder", s1, |ui| {
                ui.horizontal(|ui| {
                    if ui.add_enabled(idle, egui::Button::new(if self.media.is_some() { "Change folder…" } else { "Choose folder…" })).clicked() {
                        self.pick_media(ctx);
                    }
                    if let Some(m) = &self.media {
                        ui.label(m.display().to_string());
                    }
                });
                if self.busy == Busy::Scanning {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Reading image sizes…");
                    });
                }
                if let Some(s) = &self.scan {
                    let total: u64 = s.images.iter().map(|i| i.bytes).sum();
                    ui.label(format!("Found {} ({}).", n(s.images.len(), "image", "images"), mb(total)));
                    if s.images.is_empty() {
                        ui.colored_label(theme::warn(ui), "No images found in this folder. Is it the right one?");
                    }
                }
                });

                // 2. Size
                let have_scan = self.scan.as_ref().is_some_and(|s| !s.images.is_empty());
                theme::step_card(ui, 2, "Choose a size", s2, |ui| {
                if have_scan {
                    ui.label("Type your handheld's screen resolution:");
                    ui.horizontal(|ui| {
                        let w = number_box(ui, &mut self.screen_w, "width, e.g. 1280");
                        ui.label("by");
                        let h = number_box(ui, &mut self.screen_h, "height, e.g. 720");
                        ui.label("pixels");
                        if w.changed() || h.changed() {
                            self.size = None;
                            self.invalidate();
                        }
                    });
                    ui.weak("Images are shrunk to fit inside a square box; their shape is kept.");
                    // Borrow the scan out of `self` while the widgets below edit other fields.
                    let scan = self.scan.take().unwrap();
                    let mut new_size = self.size;
                    match (parse_px(&self.screen_w), parse_px(&self.screen_h)) {
                        (Some(w), Some(h)) => {
                            for s in suggest_targets(w, h) {
                                let sum = scan.summary(Target::square(s.size));
                                let label = format!(
                                    "{} ({} px){}   {} to shrink, {} to an ESTIMATED {}",
                                    s.label,
                                    s.size,
                                    if s.recommended { ", recommended" } else { "" },
                                    sum.over_count,
                                    mb(sum.total_bytes),
                                    mb(sum.estimated_total_after)
                                );
                                ui.radio_value(&mut new_size, Some(SizeChoice::Suggested(s.size)), label);
                            }
                        }
                        _ => {
                            ui.weak("Suggested sizes appear here once you type both numbers. Or enter your own size below.");
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut new_size, Some(SizeChoice::Custom), "Custom:");
                        let r = number_box(ui, &mut self.custom_size, "e.g. 480");
                        ui.label("pixels");
                        if r.changed() {
                            new_size = Some(SizeChoice::Custom);
                            self.invalidate();
                        }
                        if new_size == Some(SizeChoice::Custom) {
                            if let Some(px) = parse_px(&self.custom_size).filter(|&v| v >= 16) {
                                let sum = scan.summary(Target::square(px));
                                ui.label(format!(
                                    "{} to shrink, {} to an ESTIMATED {}",
                                    sum.over_count,
                                    mb(sum.total_bytes),
                                    mb(sum.estimated_total_after)
                                ));
                            }
                        }
                    });
                    self.scan = Some(scan);
                    if new_size != self.size {
                        self.size = new_size;
                        self.invalidate();
                    }
                    ui.weak("Sizes after shrinking are estimates; the real result is shown when it's done.");
                    ui.weak("Smaller saves more space; art may look soft if shown full-screen.");
                }
                });

                // 3. Backup
                let have_size = have_scan && self.target_size().is_some();
                theme::step_card(ui, 3, "Back up your originals", s3, |ui| {
                if have_size {
                    ui.label("FEMO copies the whole folder here first, before changing anything.");
                    ui.horizontal(|ui| {
                        if ui.add_enabled(idle, egui::Button::new(if self.backup_dir.is_some() { "Change backup location…" } else { "Choose backup location…" })).clicked() {
                            self.pick_backup();
                        }
                        if let (Some(b), false) = (&self.backup_dir, self.skip_backup) {
                            ui.label(b.display().to_string());
                        }
                    });
                    ui.weak("Tip: saving next to your media folder makes undo instant.");
                    if self.skip_backup {
                        ui.colored_label(theme::danger(ui), "Backup skipped: originals can't be restored.");
                        if ui.small_button("Make a backup after all").clicked() {
                            self.skip_backup = false;
                            self.invalidate();
                        }
                    } else if ui.add_enabled(idle, egui::Button::new(egui::RichText::new("Skip backup").small()).frame(false)).clicked() {
                        self.show_skip_popup = true;
                    }
                }
                });

                // 4. Preview and run
                let have_backup_choice = have_size && (self.skip_backup || self.backup_dir.is_some());
                theme::step_card(ui, 4, "Preview and shrink", s4, |ui| {
                if have_backup_choice {
                    if self.preview.is_none() && idle {
                        if ui.add(theme::primary_button(ui, "Preview")).clicked() {
                            self.start(ctx, false);
                        }
                    }
                    if self.busy == Busy::Previewing {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Checking every file and the free space…");
                        });
                    }
                    if let Some(p) = &self.preview {
                        let plan = &p.plan;
                        ui.label(format!(
                            "{} will be shrunk; {} stay as they are.",
                            n(plan.shrink_count(), "image", "images"),
                            n(plan.entries.len() - plan.shrink_count(), "other file", "other files")
                        ));
                        ui.label(format!(
                            "Folder: {} now, ESTIMATED {} after.",
                            mb(plan.total_bytes()),
                            mb(plan.estimated_output_bytes())
                        ));
                        ui.label(format!("Free space: {} needed, {} available. OK", mb(plan.space_needed), mb(plan.space_available)));
                        ui.add_space(6.0);
                        match &plan.backup {
                            Some(b) => ui.label(format!(
                                "Your folder will be shrunk. A full backup is saved first to:\n{}",
                                b.folder.display()
                            )),
                            None => ui.colored_label(
                                theme::danger(ui),
                                "Your folder will be shrunk WITHOUT a backup. Originals can't be restored.",
                            ),
                        };
                        if idle {
                            if ui.add(theme::primary_button(ui, "Shrink images")).clicked() {
                                self.confirm_run = true;
                            }
                        }
                    }
                    if self.busy == Busy::Running {
                        let (done, total) = self.progress;
                        let backing_up = !self.skip_backup && self.phase == 0;
                        let what = if backing_up { "Backing up" } else { "Shrinking" };
                        let frac = if total > 0 { done as f32 / total as f32 } else { 0.0 };
                        ui.add(egui::ProgressBar::new(frac).text(format!("{what}: {done} of {total} {}", if backing_up { "files" } else { "images" })));
                        ui.weak("Keep the device plugged in. If it's interrupted, your backup stays safe.");
                    }
                }
                });

                // Result
                if let Some(r) = &self.result {
                    ui.add_space(12.0);
                    ui.separator();
                    match r {
                        Ok(r) => {
                            ui.label(egui::RichText::new("Done").heading().color(theme::ok(ui)));
                            ui.label(format!(
                                "Shrunk {}. Folder: {} to {} (actual).",
                                n(r.shrunk, "image", "images"),
                                mb(r.bytes_before),
                                mb(r.bytes_after)
                            ));
                            if !r.kept_original.is_empty() {
                                ui.label(format!(
                                    "{} kept at original size (shrinking would have made {} bigger).",
                                    n(r.kept_original.len(), "image", "images"),
                                    if r.kept_original.len() == 1 { "it" } else { "them" }
                                ));
                            }
                            if !r.unreadable.is_empty() {
                                ui.label(format!(
                                    "{} couldn't be read and {} left as is.",
                                    n(r.unreadable.len(), "image", "images"),
                                    if r.unreadable.len() == 1 { "was" } else { "were" }
                                ));
                            }
                            if !r.failed.is_empty() {
                                ui.colored_label(
                                    theme::danger(ui),
                                    format!("{} couldn't be written. See the log.", n(r.failed.len(), "image", "images")),
                                );
                            }
                            match &r.plan.backup {
                                Some(b) => {
                                    ui.label(format!("Backup: {}", b.folder.display()));
                                    ui.weak("To undo: delete the shrunk folder and move the backup into its place. No renaming needed.");
                                }
                                None => {
                                    ui.label("No backup was made.");
                                }
                            }
                            ui.horizontal(|ui| {
                                if let Some(b) = &r.plan.backup {
                                    if ui.button("Open backup").clicked() {
                                        open_in_file_manager(b.folder.parent().unwrap_or(&b.folder));
                                    }
                                }
                                if let Some(h) = &self.history {
                                    if ui.button("Open log").clicked() {
                                        open_in_file_manager(&h.join(femo_core::readme_name(&r.run_id)));
                                    }
                                }
                            });
                        }
                        Err(e) => {
                            ui.colored_label(theme::danger(ui), format!("The run failed: {e}"));
                            if let Some(h) = &self.history {
                                if ui.button("Open logs").clicked() {
                                    open_in_file_manager(h);
                                }
                            }
                        }
                    }
                }

                if let Some(e) = &self.error {
                    ui.add_space(8.0);
                    ui.colored_label(theme::danger(ui), e);
                }
            });
        });

        // Past runs (clock button): newest first, each with its log.
        if let Some(runs) = &self.past_runs {
            let mut close = false;
            egui::Modal::new(egui::Id::unique("past_runs")).show(ctx, |ui| {
                ui.set_max_width(520.0);
                ui.heading("Past runs");
                ui.add_space(6.0);
                if runs.is_empty() {
                    ui.label("No runs yet. Each run's log shows up here.");
                }
                egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                    for r in runs {
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(egui::RichText::new(format!("{}  ·  {}", &r.started[..r.started.len().min(16)], r.media_name)).strong().color(ui.visuals().text_color()));
                            if r.interrupted() {
                                ui.colored_label(theme::warn(ui), format!("Didn't finish (stopped while {}).", stage_words(r.stage)));
                            } else if let Some(e) = &r.error {
                                ui.colored_label(theme::danger(ui), format!("Failed: {e}"));
                            } else {
                                ui.label(r.result.clone().unwrap_or_else(|| "Completed.".into()));
                            }
                            ui.weak(if r.backup.is_some() { "Backup made" } else { "No backup" });
                            if let Some(h) = &self.history {
                                if ui.button("Open log").clicked() {
                                    open_in_file_manager(&h.join(femo_core::readme_name(&r.run_id)));
                                }
                            }
                        });
                        ui.add_space(4.0);
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(theme::primary_button(ui, "Close")).clicked() {
                        close = true;
                    }
                    if let Some(h) = &self.history {
                        if ui.button("Open logs folder").clicked() {
                            open_in_file_manager(h);
                        }
                    }
                });
            });
            if close {
                self.past_runs = None;
            }
        }

        // "How it works" (first launch, and the "?" button).
        if self.show_help {
            egui::Modal::new(egui::Id::unique("how_it_works")).show(ctx, |ui| {
                ui.set_max_width(440.0);
                ui.heading("How it works");
                ui.add_space(6.0);
                for (i, line) in HOW_IT_WORKS.iter().enumerate() {
                    ui.horizontal_top(|ui| {
                        ui.label(egui::RichText::new(format!("{}", i + 1)).strong().color(theme::accent(ui)));
                        ui.add(egui::Label::new(*line).wrap());
                    });
                    ui.add_space(4.0);
                }
                ui.weak(UNDO_HINT);
                ui.add_space(8.0);
                if ui.add(theme::primary_button(ui, "Got it")).clicked() {
                    self.show_help = false;
                    if !self.settings.help_seen {
                        self.settings.help_seen = true;
                        self.settings.save(&self.history);
                    }
                }
            });
        }

        // "Skip backup?" warning. "Go back" is the safe, highlighted choice.
        if self.show_skip_popup {
            egui::Modal::new(egui::Id::unique("skip_backup")).show(ctx, |ui| {
                ui.set_max_width(380.0);
                ui.heading("Skip backup?");
                ui.label("Your original images will be replaced and can't be restored.");
                ui.label("Only skip if you already have a copy or don't have enough space.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let go_back = theme::primary_button(ui, "Go back");
                    if ui.add(go_back).clicked() {
                        self.show_skip_popup = false;
                    }
                    if ui.button("Skip anyway").clicked() {
                        self.show_skip_popup = false;
                        self.skip_backup = true;
                        self.invalidate();
                    }
                });
            });
        }

        // Final confirmation before changing anything.
        if self.confirm_run {
            let msg = match self.preview.as_ref().and_then(|p| p.plan.backup.as_ref()) {
                Some(b) => format!("A full backup is saved to\n{}\nand then your folder is shrunk.", b.folder.display()),
                None => "Your folder will be shrunk without a backup.".to_string(),
            };
            egui::Modal::new(egui::Id::unique("confirm_run")).show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.heading("Shrink images now?");
                ui.label(msg);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        self.confirm_run = false;
                    }
                    if ui.add(theme::primary_button(ui, "Shrink")).clicked() {
                        self.confirm_run = false;
                        self.start(ctx, true);
                    }
                });
            });
        }
    }
}
