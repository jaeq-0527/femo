use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::{ImageFormat, ImageReader};
use rayon::prelude::*;
use serde::Serialize;

use crate::storage::Dir;
use crate::{Result, Target};

/// Extensions FEMO looks at. Anything else in the folder is ignored silently.
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "gif"];

#[derive(Debug, Clone, Serialize)]
pub struct ImageInfo {
    /// Path relative to the media folder.
    pub rel_path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    /// Format detected from the file's contents (may differ from the extension).
    pub format: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub enum SkipReason {
    /// GIFs may be animated; re-encoding would drop frames.
    UnsupportedFormat(String),
    /// Couldn't read the header (corrupt, truncated, or not really an image).
    Unreadable(String),
}

#[derive(Debug, Clone, Serialize)]
pub struct SkippedFile {
    pub rel_path: PathBuf,
    pub reason: SkipReason,
}

/// Result of reading every image header once. Use `summary` to evaluate any target
/// without rescanning, e.g. to show savings for each multiple-choice option.
#[derive(Debug, Clone, Serialize)]
pub struct ScanReport {
    pub root: String,
    pub images: Vec<ImageInfo>,
    pub skipped: Vec<SkippedFile>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScanSummary {
    pub target: Target,
    pub total_images: usize,
    pub fit_count: usize,
    pub over_count: usize,
    pub total_bytes: u64,
    pub over_bytes: u64,
    /// Rough estimate of the folder size after shrinking (pixel-count based).
    pub estimated_total_after: u64,
}

impl ScanReport {
    pub fn summary(&self, target: Target) -> ScanSummary {
        let mut s = ScanSummary {
            target,
            total_images: self.images.len(),
            fit_count: 0,
            over_count: 0,
            total_bytes: 0,
            over_bytes: 0,
            estimated_total_after: 0,
        };
        for img in &self.images {
            s.total_bytes += img.bytes;
            if target.fits(img.width, img.height) {
                s.fit_count += 1;
                s.estimated_total_after += img.bytes;
            } else {
                s.over_count += 1;
                s.over_bytes += img.bytes;
                s.estimated_total_after += estimate_bytes(img, target);
            }
        }
        s
    }
}

/// Estimate output size by scaling bytes with pixel count. Approximate by design:
/// compression doesn't scale exactly, so UIs should label this "about".
pub(crate) fn estimate_bytes(img: &ImageInfo, target: Target) -> u64 {
    let (w, h) = target.fit_dimensions(img.width, img.height);
    let ratio = (w as f64 * h as f64) / (img.width as f64 * img.height as f64).max(1.0);
    ((img.bytes as f64 * ratio).ceil() as u64).min(img.bytes)
}

pub(crate) fn is_candidate(path: &Path) -> bool {
    let name = match path.file_name().and_then(|n| n.to_str()) {
        Some(n) => n,
        None => return false,
    };
    // macOS writes "._name.png" metadata files onto exFAT/FAT SD cards. They aren't images.
    if name.starts_with("._") || name.ends_with(".femo-tmp") {
        return false;
    }
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

pub(crate) fn format_name(f: ImageFormat) -> String {
    f.extensions_str().first().copied().unwrap_or("unknown").to_string()
}

/// What a file turned out to be, from its header only.
pub(crate) enum Probe {
    NotImage,
    /// Animated (or possibly animated) image: left alone, since shrinking would
    /// keep only the first frame. The text says which kind, for the log.
    Animated(&'static str),
    Unreadable(String),
    Image { format: ImageFormat, width: u32, height: u32 },
}

/// Header bytes read first; enough for PNG/WebP/BMP and nearly all JPEGs.
const HEAD_BYTES: usize = 256 * 1024;

pub(crate) fn probe(dir: &dyn Dir, rel: &str) -> Probe {
    if !is_candidate(Path::new(rel)) {
        return Probe::NotImage;
    }
    let try_dims = |data: &[u8]| -> std::result::Result<(ImageFormat, u32, u32), String> {
        let reader = ImageReader::new(Cursor::new(data)).with_guessed_format().map_err(|e| e.to_string())?;
        let format = reader.format().ok_or_else(|| "not a recognized image".to_string())?;
        if format == ImageFormat::Gif {
            return Ok((format, 0, 0));
        }
        let (w, h) = reader.into_dimensions().map_err(|e| e.to_string())?;
        Ok((format, w, h))
    };
    let head = match dir.read_head(rel, HEAD_BYTES) {
        Ok(h) => h,
        Err(e) => return Probe::Unreadable(e.to_string()),
    };
    let result = match try_dims(&head) {
        // A JPEG with huge metadata can push its size info past the head; read it all.
        Err(_) if head.len() == HEAD_BYTES => match dir.read(rel) {
            Ok(all) => try_dims(&all),
            Err(e) => Err(e.to_string()),
        },
        r => r,
    };
    match result {
        Ok((ImageFormat::Gif, _, _)) => Probe::Animated("gif (may be animated)"),
        Ok((ImageFormat::Png, ..)) if is_animated_png(&head) => Probe::Animated("animated png"),
        Ok((ImageFormat::WebP, ..)) if is_animated_webp(&head) => Probe::Animated("animated webp"),
        Ok((format, width, height)) => Probe::Image { format, width, height },
        Err(e) => Probe::Unreadable(e),
    }
}

/// APNG: an `acTL` chunk appears before the first `IDAT`.
pub(crate) fn is_animated_png(data: &[u8]) -> bool {
    let mut i = 8; // after the PNG signature
    while i + 8 <= data.len() {
        let len = u32::from_be_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]) as usize;
        match &data[i + 4..i + 8] {
            b"acTL" => return true,
            b"IDAT" | b"IEND" => return false,
            _ => {}
        }
        i = match i.checked_add(12 + len) {
            Some(n) => n,
            None => return false,
        };
    }
    false
}

/// Animated WebP: extended header (`VP8X`) with the animation flag, or an `ANIM` chunk.
pub(crate) fn is_animated_webp(data: &[u8]) -> bool {
    if data.len() < 21 || &data[0..4] != b"RIFF" || &data[8..12] != b"WEBP" {
        return false;
    }
    if &data[12..16] == b"VP8X" && data[20] & 0x02 != 0 {
        return true;
    }
    let mut i = 12;
    while i + 8 <= data.len() {
        if &data[i..i + 4] == b"ANIM" {
            return true;
        }
        let len = u32::from_le_bytes([data[i + 4], data[i + 5], data[i + 6], data[i + 7]]) as usize;
        i = match i.checked_add(8 + len + (len & 1)) {
            Some(n) => n,
            None => return false,
        };
    }
    false
}

/// Read every image header in `dir` (recursively). Fast: pixels are not decoded.
pub fn scan(dir: &dyn Dir) -> Result<ScanReport> {
    let listing = dir.list()?;
    let results: Vec<Option<std::result::Result<ImageInfo, SkippedFile>>> = listing
        .files
        .par_iter()
        .map(|f| {
            let rel_path = PathBuf::from(&f.rel);
            match probe(dir, &f.rel) {
                Probe::NotImage => None,
                Probe::Animated(kind) => Some(Err(SkippedFile {
                    rel_path,
                    reason: SkipReason::UnsupportedFormat(kind.into()),
                })),
                Probe::Unreadable(e) => Some(Err(SkippedFile { rel_path, reason: SkipReason::Unreadable(e) })),
                Probe::Image { format, width, height } => Some(Ok(ImageInfo {
                    rel_path,
                    width,
                    height,
                    bytes: f.bytes,
                    format: format_name(format),
                })),
            }
        })
        .collect();

    let mut images = Vec::new();
    let mut skipped = Vec::new();
    for r in results.into_iter().flatten() {
        match r {
            Ok(i) => images.push(i),
            Err(s) => skipped.push(s),
        }
    }
    images.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    skipped.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok(ScanReport { root: dir.location(), images, skipped })
}

#[cfg(test)]
mod animation_tests {
    use super::*;

    fn chunk(kind: &[u8], data: &[u8]) -> Vec<u8> {
        let mut v = (data.len() as u32).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend_from_slice(data);
        v.extend_from_slice(&[0; 4]);
        v
    }

    #[test]
    fn spots_apng_but_not_plain_png() {
        let sig = b"\x89PNG\r\n\x1a\n".to_vec();
        let ihdr = chunk(b"IHDR", &[0; 13]);
        let mut plain = sig.clone();
        plain.extend(&ihdr);
        plain.extend(chunk(b"IDAT", &[0; 4]));
        let mut apng = sig;
        apng.extend(&ihdr);
        apng.extend(chunk(b"acTL", &[0; 8]));
        apng.extend(chunk(b"IDAT", &[0; 4]));
        assert!(!is_animated_png(&plain));
        assert!(is_animated_png(&apng));
    }

    #[test]
    fn spots_animated_webp_but_not_still_webp() {
        let mut still = b"RIFF\0\0\0\0WEBPVP8 ".to_vec();
        still.extend_from_slice(&[4, 0, 0, 0, 1, 2, 3, 4]);
        let mut anim = b"RIFF\0\0\0\0WEBPVP8X".to_vec();
        anim.extend_from_slice(&[10, 0, 0, 0, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(!is_animated_webp(&still));
        assert!(is_animated_webp(&anim));
    }
}
