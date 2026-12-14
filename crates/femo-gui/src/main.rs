//! FEMO.exe: the portable Windows app. One window, four steps:
//! 1. pick the media folder, 2. pick a size, 3. choose where to save the backup
//! (or skip it, after a warning), 4. preview and run.
//!
//! All real work is done by `femo-core` on a background thread, so the window
//! stays responsive. Logs go to a `logs` folder next to FEMO.exe.

// No console window behind the app on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};

use eframe::egui;
use femo_core::{
    default_history_dir, default_save_to, interrupted_runs, optimize, scan, stage_words, suggest_targets, Dir,
    LocalDir, OptimizeOptions, RunRecord, RunReport, ScanReport, Target,
};

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("FEMO: Frontend Media Optimizer")
            .with_inner_size([620.0, 760.0])
            .with_min_inner_size([480.0, 520.0]),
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

struct App {
    history: Option<PathBuf>,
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
        let history = default_history_dir();
        let interrupted = history
            .as_ref()
            .and_then(|h| LocalDir::open_or_create(h).ok())
            .and_then(|h| interrupted_runs(&h).ok())
            .unwrap_or_default();
        Self {
            history,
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
        }
        .with_demo(&cc.egui_ctx)
    }

    #[cfg(not(debug_assertions))]
    fn with_demo(self, _ctx: &egui::Context) -> Self {
        self
    }

    #[cfg(debug_assertions)]
    fn with_demo(mut self, ctx: &egui::Context) -> Self {
        let var = |k: &str| std::env::var(k).ok();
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
        let Some(dir) = rfd::FileDialog::new().set_title("Choose your media folder").pick_folder() else {
            return;
        };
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

fn step_header(ui: &mut egui::Ui, n: u32, title: &str, enabled: bool) {
    ui.add_space(10.0);
    let text = egui::RichText::new(format!("{n}. {title}")).heading();
    ui.add_enabled(enabled, egui::Label::new(text));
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

        egui::CentralPanel::default().show(root, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.heading("FEMO");
                ui.label("Shrink frontend artwork so it fits your handheld's screen.");

                // Runs cut off last time (battery died, app closed).
                if !self.interrupted.is_empty() {
                    ui.add_space(6.0);
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.colored_label(egui::Color32::from_rgb(220, 140, 0), "A previous run didn't finish");
                        for r in &self.interrupted {
                            ui.label(format!(
                                "{} ({}): stopped while {} ({} of {} files).",
                                r.media_name,
                                r.started,
                                stage_words(r.stage),
                                r.done,
                                r.total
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
                step_header(ui, 1, "Choose your media folder", true);
                ui.horizontal(|ui| {
                    if ui.add_enabled(idle, egui::Button::new("Choose folder…")).clicked() {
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
                        ui.colored_label(egui::Color32::from_rgb(220, 140, 0), "No images found in this folder. Is it the right one?");
                    }
                }

                // 2. Size
                let have_scan = self.scan.as_ref().is_some_and(|s| !s.images.is_empty());
                step_header(ui, 2, "Choose a size", have_scan);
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

                // 3. Backup
                let have_size = have_scan && self.target_size().is_some();
                step_header(ui, 3, "Back up your originals", have_size);
                if have_size {
                    ui.label("FEMO copies the whole folder here first, before changing anything.");
                    ui.horizontal(|ui| {
                        if ui.add_enabled(idle, egui::Button::new("Choose where to save backup…")).clicked() {
                            self.pick_backup();
                        }
                        if let (Some(b), false) = (&self.backup_dir, self.skip_backup) {
                            ui.label(b.display().to_string());
                        }
                    });
                    ui.weak("Tip: saving next to your media folder makes undo instant.");
                    if self.skip_backup {
                        ui.colored_label(egui::Color32::from_rgb(220, 60, 60), "Backup skipped: originals can't be restored.");
                        if ui.small_button("Make a backup after all").clicked() {
                            self.skip_backup = false;
                            self.invalidate();
                        }
                    } else if ui.add_enabled(idle, egui::Button::new(egui::RichText::new("Skip backup").small()).frame(false)).clicked() {
                        self.show_skip_popup = true;
                    }
                }

                // 4. Preview and run
                let have_backup_choice = have_size && (self.skip_backup || self.backup_dir.is_some());
                step_header(ui, 4, "Preview and shrink", have_backup_choice);
                if have_backup_choice {
                    if self.preview.is_none() && idle {
                        if ui.button("Preview").clicked() {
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
                                egui::Color32::from_rgb(220, 60, 60),
                                "Your folder will be shrunk WITHOUT a backup. Originals can't be restored.",
                            ),
                        };
                        if idle {
                            let big = egui::Button::new(egui::RichText::new("Shrink images").heading());
                            if ui.add(big).clicked() {
                                self.confirm_run = true;
                            }
                        }
                    }
                    if self.busy == Busy::Running {
                        let (done, total) = self.progress;
                        let backing_up = !self.skip_backup && self.phase == 0;
                        let what = if backing_up { "Backing up" } else { "Shrinking" };
                        let frac = if total > 0 { done as f32 / total as f32 } else { 0.0 };
                        ui.add(egui::ProgressBar::new(frac).text(format!("{what}: {done} of {total} files")));
                        ui.weak("Keep the device plugged in. If it's interrupted, your backup stays safe.");
                    }
                }

                // Result
                if let Some(r) = &self.result {
                    ui.add_space(12.0);
                    ui.separator();
                    match r {
                        Ok(r) => {
                            ui.heading("Done");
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
                                    egui::Color32::from_rgb(220, 60, 60),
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
                            ui.colored_label(egui::Color32::from_rgb(220, 60, 60), format!("The run failed: {e}"));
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
                    ui.colored_label(egui::Color32::from_rgb(220, 60, 60), e);
                }
            });
        });

        // "Skip backup?" warning. "Go back" is the safe, highlighted choice.
        if self.show_skip_popup {
            egui::Modal::new(egui::Id::unique("skip_backup")).show(ctx, |ui| {
                ui.set_max_width(380.0);
                ui.heading("Skip backup?");
                ui.label("Your original images will be replaced and can't be restored.");
                ui.label("Only skip if you already have a copy or don't have enough space.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let go_back = egui::Button::new(egui::RichText::new("Go back").strong()).fill(ui.visuals().selection.bg_fill);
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
                    if ui.add(egui::Button::new(egui::RichText::new("Shrink").strong())).clicked() {
                        self.confirm_run = false;
                        self.start(ctx, true);
                    }
                });
            });
        }
    }
}
