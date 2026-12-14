# FEMO — Frontend Media Optimizer

Shrinks emulation frontend artwork (box art, screenshots, marquees) so it fits your
handheld's screen. Smaller art = less storage and smoother scrolling.

Works on **any folder of images you pick**. No device scanning, no frontend detection.


## Supported platforms

| Platform | Status |
|----------|--------|
| **Windows** | Supported. Portable app: a single `FEMO.exe`, double-click to run, nothing to install. |
| **Android** (handhelds) | Supported. APK in development. |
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
backed-up `Media` you also get:

- **README.txt**: date, run ID, target, how to read the folder name, how to undo,
  summary counts and sizes, and the files that were kept, unreadable or failed.
- **FEMO-run-2612061430-log.csv**: the same readme on top (one line per row), then a table
  of *every* file: status (`shrunk`, `unchanged`, `kept_bigger`, `unreadable`, `failed`),
  dimensions and bytes before/after. About 1 MB per 10,000 files.

**Undo is plug and play:** delete the shrunk `Media` and move the backed-up `Media` into its
place. The backup has the exact name you picked, so there's no renaming.

### Skipping the backup

Possible, but not the default. The app shows "Skip backup" in small text, and a warning
popup where "Go back" is the highlighted choice. Without a backup, the
originals can't be restored. FEMO then only needs a little free space (one temporary image
per worker), and each image is still swapped in safely.

### Run logs

Every run is logged by FEMO itself, with or without a backup. FEMO is portable, so logs
live next to the program in `FEMO\logs` (if that folder can't be written, they go to
`%APPDATA%\FEMO\logs` instead; the Android app uses its private storage). Each run gets a
folder named by its run ID with `README.txt`, the CSV log and `run.json`, a journal
updated at each stage and every 25 images.

- **Failed runs** (e.g. the card is removed) keep the error message.
- **Interrupted runs** (battery died, app closed) can't write a log at that moment, so the
  journal is left at the last stage reached. On the next run FEMO reports it once, explains
  what state the folder is in, and where the backup is.
- The app's **Open log** button jumps straight to a run's folder.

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
- **Same name, same format.** FEMO writes the format the file *actually* contains: a JPEG
  saved as `.png` by a scraper stays a JPEG.
- GIFs (may be animated), corrupt images and macOS `._` files are left as-is.
- Run it again on any folder you like; that folder is simply the new source.

## The target

A square box: "longest side up to N pixels". Aspect ratio is always kept.

Enter your handheld's screen size and FEMO suggests four choices from its **short edge**,
each with the estimated savings for your folder:

| Option      | Size         | Good for                         |
|-------------|--------------|----------------------------------|
| Full screen | short edge   | art shown full screen            |
| Half        | short edge/2 | most list/grid themes (recommended) |
| Third       | short edge/3 | small thumbnails                 |
| Custom      | any          |                                  |

Options under 200 px are hidden.

## Using FEMO

1. Double-click `FEMO.exe`.
2. **Choose folder…**: your frontend's media folder (copy it to the PC first, or use the
   SD card in a card reader).
3. Enter your handheld's screen size and pick a size (Half is recommended).
4. **Choose where to save backup…** (or "Skip backup", after the warning).
5. **Preview** shows what will change and checks free space, then **Shrink images**.
6. When it's done: **Open backup** / **Open log**.

The first time, Windows may show "Windows protected your PC" because FEMO isn't
code-signed: click **More info → Run anyway**.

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
tools/             make_sample_media.py: builds a test folder with tricky cases
```

## Known limitations

- **Palette PNGs** (256-colour) come back as full colour, which is often bigger, so they
  are kept as-is. Fix later: re-quantize to a palette when the source was one.
- **Size estimates** before a run are based on pixel count and are rough. They can be
  well off for PNGs. Label them "about" in any UI.
- **Save-to needs room for a full copy of the folder.** On Android, Downloads is usually
  internal storage; saving next to the folder on the SD card avoids that.
- **Leftover temp files after a crash.** If power dies mid-write, a `*.femo-tmp` file can be
  left next to an image. It's ignored by FEMO and the frontend, but isn't cleaned up yet.

## Roadmap

1. ~~Engine~~ and ~~portable Windows app~~ (this)
2. Android APK: folder picker for the media folder and for Save-to (no all-files
   permission), each wrapped in an Android `Dir` implementation,
   suggested targets from the screen, guided approve-each-step flow, profiles + quick run.
   First task: test how fast the folder picker can scan a few thousand files.
3. Mac stays a development build unless there's demand (would need Apple notarization).
4. Community `devices.json` for the desktop device search
