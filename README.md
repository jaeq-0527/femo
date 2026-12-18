<img src="crates/femo-gui/assets/icon/femo-256.png" width="96" alt="FEMO icon: a pixel-art femur on a blue circle">

# FEMO — Frontend Media Optimizer

Shrinks emulation frontend artwork (box art, screenshots, marquees) so it fits your
handheld's screen. Smaller art = less storage and smoother scrolling.

Works on **any user-selected folder of images** and only works on static image files. No device scanning, no frontend detection.


## Supported platforms

| Platform | Status |
|----------|--------|
| **Windows** | Supported. Portable app: a single `FEMO.exe`, double-click to run, nothing to install. |
| **Android** (handhelds) | Supported. First test build (`FEMO.apk`), Android 8.0 and up. |
| Mac | Built automatically for development and testing only. Not an official release: unsigned, so macOS blocks it by default. |
| Linux | Not supported. Linux-firmware handheld users can run FEMO on a Windows PC with their SD card. |

## How it works

Pick a folder, pick a size, preview, then choose where to **save the backup**
(Downloads is suggested, or next to the folder for an instant undo). You can also
skip the backup, after a warning, if you already have a copy or don't have room. Say you picked
`Media` (with `gba`, `snes`, ... inside):

1. FEMO copies the whole `Media` folder to `<Save to>/FEMO-original-2612061430/Media`,
   checks every file, and makes sure it's physically written to storage.
2. Only then does it shrink the images in `Media` itself. Your frontend uses them right away.

The date-time is `yymmddHHMM` (local time), so backups sort in date order. Next to the
backed-up `Media` there's a short **README.txt**: what the backup is, where it came from,
how to restore it, and a summary of the run. The full per-file list (CSV) is kept once,
in FEMO's `logs` folder (see Run logs below).

**Undo is plug and play:** delete the shrunk `Media` and move the backed-up `Media` into its
place. The backup has the exact name you picked, so there's no renaming.

### Skipping the backup

Possible, but not the default. The app shows "Skip backup" in small text, and a warning
popup where "Go back" is the highlighted choice. Without a backup, the
originals can't be restored. FEMO then only needs a little free space (one temporary image
per worker), and each image is still swapped in safely.

### Run logs

Every run is logged by FEMO itself, with or without a backup. FEMO is portable, so logs
live next to the program in a `logs` folder (if that folder can't be written, they go to
`%APPDATA%\FEMO\logs` instead; the Android app uses its private storage). Each run adds
three files named by its run ID, so they sort together:

```
logs\FEMO-run-2612132125-README.txt     the report
logs\FEMO-run-2612132125-log.csv        every file and what happened to it
logs\FEMO-run-2612132125-journal.json   progress journal (updated every 25 images)
```

- **Failed runs** (e.g. the card is removed) keep the error message.
- **Interrupted runs** (battery died, app closed) can't write a log at that moment, so the
  journal is left at the last stage reached. On the next run FEMO reports it once, explains
  what state the folder is in, and where the backup is.
- The app's **Open log** button opens that run's README.

## Rules FEMO follows

- **Preview first.** Nothing is written until you've seen the preview and confirmed.
- **Disk space is checked before starting** on the drive you're saving to. Not enough room
  = stop, nothing changed.
- **Backup first.** Not a single original is modified until the whole backup is
  copied, every file's size verified, and everything flushed to storage (not just a
  cache). This holds even if the battery dies: tested by simulating a power loss mid-run.
- **A backup is never trusted until it's finished.** It's built as `... (incomplete)` and
  only renamed when complete. A leftover `(incomplete)` folder is deleted on the next run.
- **Interrupted runs explain themselves.** Before shrinking starts, the backup gets a note
  saying it's complete. If shrinking is cut off, that note tells you how to restore; a
  finished run replaces it with the full report.
- **Crash-safe image writes.** Each shrunk image is written to a temp file, flushed, then
  swapped in, so a crash never leaves a half-written image.
- **Never overwrites a backup.** Every run gets its own dated folder (`-2`, `-3` if you run
  twice in the same minute).
- **Shrink only, never bigger.** Nothing is upscaled. If shrinking would make a file larger
  in bytes, it's left as-is and reported.
- **Re-saves no higher than the original quality.** A JPEG keeps the quality it was saved at
  (capped at 85), so shrinking never bloats an already-compressed file.
- **Palette PNGs stay palette PNGs.** If a shrunk PNG comes out bigger in full colour,
  FEMO saves it with a colour palette instead: the original's own colours when it had a
  palette, or 256 colours for logos and icons. This is a trade-off: edges and soft glows
  can be a touch less smooth when zoomed in. At handheld size we couldn't see a
  difference in testing, and it means these images actually get shrunk instead of staying
  at full size. Photo-like images (thousands of colours) never get a palette.
- **Same name, same format.** FEMO writes the format the file *actually* contains: a JPEG
  saved as `.png` by a scraper stays a JPEG.
- **File types shrunk:** PNG, JPEG, WebP and BMP (still images only). Anything else in the
  folder (videos, SVG, TIFF, AVIF, HEIC, .txt, .xml…) is ignored and never touched.
- **Left as-is:** GIFs (may be animated), animated PNGs and animated WebPs (shrinking would keep
  only the first frame), corrupt images and macOS `._` files.
- Run it again on any folder you like; that folder is simply the new source.

## The target

A square box: "longest side up to N pixels". Aspect ratio is always kept.

Enter your handheld's screen size and FEMO suggests three sizes from its **short edge**, plus Custom,
each with the estimated savings for your folder:

| Option | Size | Good for |
|--------|------|----------|
| 100% of screen | short edge | art shown full screen; least space saved |
| **75% of screen** (recommended) | 0.75 × short edge | sharp even when a theme shows art large |
| 50% of screen | 0.5 × short edge | list/grid themes and thumbnails; most space saved |
| Custom | any | |

Options under 200 px are hidden.

## Using FEMO

1. Double-click `FEMO.exe`.
2. **Choose folder…**: your frontend's media folder (copy it to the PC first, or use the
   SD card in a card reader).
3. Type your handheld's screen resolution and pick a size (75% is recommended).
4. **Choose backup location…** (or "Skip backup", after the warning).
5. **Preview** shows what will change and checks free space, then **Shrink images**.
6. When it's done: **Open backup** / **Open log**.

The first time, Windows may show "Windows protected your PC" because FEMO isn't
code-signed: click **More info → Run anyway**.

FEMO remembers your media folder and backup location for next time (Windows:
`FEMO-settings.json` next to `FEMO.exe`). The **?** button at the top shows how it
works, and the **clock** button lists past runs with their logs. Light or dark follows
your system setting.

**Android:** install `FEMO.apk`, then the same steps. The screen resolution is filled in
from the device, and **Choose backup location…** opens in `Download/FEMO backups`:
tap **Use this folder**.

## Releases

Publishing a release on GitHub (Releases → Draft a new release → new tag like `v0.3.0`
→ Publish) starts a build that attaches `FEMO.exe` and `FEMO.apk` to that release after
about 15–20 minutes. Bump `version` in `Cargo.toml` first: every app reads its version
from there.

## Getting the executable

- **From GitHub:** push this repo; the `build` workflow produces `FEMO.exe` (Windows),
  plus Mac builds for development, under the run's Artifacts.
- **Build locally (Mac or Windows):** install Rust from https://rustup.rs, then `cargo build --release`.
  The app is `target/release/FEMO` (`FEMO.exe` on Windows).

## Repo layout

```
crates/femo-core   the engine (scan, plan, optimize); shared by every app.
                   All file access goes through the `Dir` trait (storage.rs):
                   LocalDir for desktop; Android implements it over the folder picker.
crates/femo-gui    FEMO.exe: the portable Windows app (egui)
crates/femo-ffi    bridge from the engine to the Android app (UniFFI)
android/           the Android app (Kotlin + Jetpack Compose); see android/README.md
tools/             make_sample_media.py: builds a test folder with tricky cases
```

## Known limitations

- **Size estimates** before a run are based on pixel count and are rough. They can be
  well off for PNGs. Label them "about" in any UI.
- **Save-to needs room for a full copy of the folder.** On Android, Downloads is usually
  internal storage; saving next to the folder on the SD card avoids that.
- **Android folder picker limits (Android 11+):** apps can't pick the Download folder
  itself, the top of internal storage or of the SD card (pick or create a folder inside
  instead), or anything under `Android/data`.
- **Android runs in the foreground.** Keep FEMO open while it works (the screen stays on).
  If Android stops it, the backup is safe and the next launch reports the interrupted run.
- **Leftover temp files after a crash.** If power dies mid-write, a `*.femo-tmp` file can be
  left next to an image. It's ignored by FEMO and the frontend, but isn't cleaned up yet.

## Roadmap

1. ~~Engine~~ and ~~portable Windows app~~ (this)
2. Android APK: ~~same steps as Windows~~ (first test build); next: test on real
   handhelds, then profiles + quick run, restore, and a background run that survives
   leaving the app.
3. Mac stays a development build unless there's demand (would need Apple notarization).
4. Community `devices.json` for the desktop device search
5. Animated images: shrink animated GIF, PNG and WebP while keeping every frame, timing,
   looping and transparency (still the same format, still never bigger). Main use: an
   animated wallpaper sized to the screen so it plays smoothly on a handheld.
   GIF first, then WebP and PNG.
