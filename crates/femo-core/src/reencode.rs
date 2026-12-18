//! Smarter re-saving, so shrunk images come out smaller than the originals more often.
//!
//! - JPEG: re-save at the original's own quality (estimated from its compression
//!   tables), capped at FEMO's normal quality. A file saved at 65 stays at 65
//!   instead of being re-saved at 85 and growing.
//! - PNG palette fallback: if the full-colour PNG comes out bigger than the
//!   original, try a palette PNG instead (see [`png_candidates`]).

use std::collections::{HashMap, HashSet};

use image::imageops::{self, ColorMap};
use image::{Rgba, RgbaImage};

// ---------------------------------------------------------------------------
// JPEG quality
// ---------------------------------------------------------------------------

/// The standard JPEG luminance table (quality 50), as in libjpeg.
const STD_LUMINANCE: [u16; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29,
    51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92, 49, 64, 78, 87, 103, 121,
    120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];

/// Estimate the quality (1–100) a JPEG was saved at, from its luminance table.
/// Same idea as ImageMagick's estimate: compare against the standard table that
/// libjpeg scales by quality. `None` if the file has no readable table.
pub fn jpeg_quality(data: &[u8]) -> Option<u8> {
    let table = luminance_table(data)?;
    let sum: u32 = table.iter().map(|&v| v as u32).sum();
    let std: u32 = STD_LUMINANCE.iter().map(|&v| v as u32).sum();
    // libjpeg: table = std * scale / 100, where scale = 5000/q (q < 50) or 200 - 2q.
    let scale = sum as f64 * 100.0 / std as f64;
    let q = if scale <= 100.0 { (200.0 - scale) / 2.0 } else { 5000.0 / scale };
    Some(q.round().clamp(1.0, 100.0) as u8)
}

/// The first quantization table with id 0 (luminance) from the DQT segments.
fn luminance_table(data: &[u8]) -> Option<[u16; 64]> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return None;
    }
    let mut i = 2;
    while i + 4 <= data.len() {
        if data[i] != 0xFF {
            return None;
        }
        let marker = data[i + 1];
        if marker == 0xD8 || (0xD0..=0xD7).contains(&marker) || marker == 0x01 || marker == 0xFF {
            i += if marker == 0xFF { 1 } else { 2 };
            continue;
        }
        if marker == 0xDA || marker == 0xD9 {
            return None; // reached image data / end without a table
        }
        let len = u16::from_be_bytes([data[i + 2], data[i + 3]]) as usize;
        let seg = data.get(i + 4..i + 2 + len)?;
        if marker == 0xDB {
            let mut j = 0;
            while j < seg.len() {
                let pq = seg[j] >> 4;
                let id = seg[j] & 0x0F;
                j += 1;
                let mut t = [0u16; 64];
                for v in t.iter_mut() {
                    *v = if pq == 0 {
                        let b = *seg.get(j)? as u16;
                        j += 1;
                        b
                    } else {
                        let b = u16::from_be_bytes([*seg.get(j)?, *seg.get(j + 1)?]);
                        j += 2;
                        b
                    };
                }
                if id == 0 {
                    return Some(t);
                }
            }
        }
        i += 2 + len;
    }
    None
}

// ---------------------------------------------------------------------------
// PNG palette fallback
// ---------------------------------------------------------------------------

/// Images with more colours than this are photo-like: a 256-colour palette could
/// show banding, so they never get one (unless the original already was one).
const LOW_COLOUR_LIMIT: usize = 4096;

/// The palette of a palette PNG (colour type 3), with transparency from tRNS.
pub fn png_palette(data: &[u8]) -> Option<Vec<[u8; 4]>> {
    if data.len() < 33 || &data[..8] != b"\x89PNG\r\n\x1a\n" || data[25] != 3 {
        return None;
    }
    let mut pal: Vec<[u8; 4]> = Vec::new();
    let mut i = 8;
    while i + 8 <= data.len() {
        let len = u32::from_be_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]) as usize;
        let kind = &data[i + 4..i + 8];
        let body = data.get(i + 8..i + 8 + len)?;
        match kind {
            b"PLTE" => pal = body.chunks_exact(3).map(|c| [c[0], c[1], c[2], 255]).collect(),
            b"tRNS" => {
                for (p, &a) in pal.iter_mut().zip(body) {
                    p[3] = a;
                }
            }
            b"IDAT" | b"IEND" => break,
            _ => {}
        }
        i = i.checked_add(12 + len)?;
    }
    (!pal.is_empty() && pal.len() <= 256).then_some(pal)
}

/// True if the image has at most `limit` distinct colours (stops counting early).
pub fn few_colours(img: &RgbaImage, limit: usize) -> bool {
    let mut seen = HashSet::new();
    for p in img.pixels() {
        if seen.insert(u32::from_le_bytes(p.0)) && seen.len() > limit {
            return false;
        }
    }
    true
}

/// Palette PNGs to try, in order of preference, when the full-colour PNG came out
/// bigger than the original:
/// 1. If the original was a palette PNG: the resized image mapped back onto the
///    original's own colours (dithered like such images usually are), so it
///    looks the way the original already did.
/// 2. If the original had few colours (logos, icons): a 256-colour palette.
///
/// Photo-like images get neither: their full-colour version is what you see.
pub fn png_candidates(original: &[u8], original_img: &RgbaImage, resized: &RgbaImage) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let source_palette = png_palette(original);
    if let Some(pal) = &source_palette {
        out.push(remap(resized, pal));
    }
    if source_palette.is_some() || few_colours(original_img, LOW_COLOUR_LIMIT) {
        out.push(quantize(resized, 256));
    }
    out.into_iter().flatten().collect()
}

/// A fixed palette with nearest-colour lookup (cached), for dithering.
struct Palette {
    colours: Vec<[u8; 4]>,
    cache: std::cell::RefCell<HashMap<u32, usize>>,
}

impl Palette {
    fn new(colours: &[[u8; 4]]) -> Self {
        Self { colours: colours.to_vec(), cache: Default::default() }
    }
    fn nearest(&self, c: [u8; 4]) -> usize {
        let key = u32::from_le_bytes(c);
        if let Some(&i) = self.cache.borrow().get(&key) {
            return i;
        }
        let i = if c[3] == 0 {
            // Fully transparent: any fully transparent entry will do.
            self.colours.iter().position(|p| p[3] == 0).unwrap_or_else(|| self.closest(c))
        } else {
            self.closest(c)
        };
        self.cache.borrow_mut().insert(key, i);
        i
    }
    fn closest(&self, c: [u8; 4]) -> usize {
        let d = |p: &[u8; 4]| -> i32 {
            (0..4).map(|k| { let x = p[k] as i32 - c[k] as i32; x * x }).sum()
        };
        (0..self.colours.len()).min_by_key(|&i| d(&self.colours[i])).unwrap_or(0)
    }
}

impl ColorMap for Palette {
    type Color = Rgba<u8>;
    fn index_of(&self, color: &Rgba<u8>) -> usize {
        self.nearest(color.0)
    }
    fn lookup(&self, index: usize) -> Option<Rgba<u8>> {
        self.colours.get(index).map(|&c| Rgba(c))
    }
    fn has_lookup(&self) -> bool {
        true
    }
    fn map_color(&self, color: &mut Rgba<u8>) {
        *color = Rgba(self.colours[self.nearest(color.0)]);
    }
}

/// Map onto the original's palette with Floyd–Steinberg dithering.
fn remap(img: &RgbaImage, colours: &[[u8; 4]]) -> Option<Vec<u8>> {
    let pal = Palette::new(colours);
    let mut work = img.clone();
    imageops::dither(&mut work, &pal);
    let idx: Vec<u8> = work.pixels().map(|p| pal.nearest(p.0) as u8).collect();
    write_indexed(img.width(), img.height(), colours, &idx)
}

/// Pick the best `n` colours for this image (NeuQuant) and map to them, no dithering
/// (flat logos stay clean).
fn quantize(img: &RgbaImage, n: usize) -> Option<Vec<u8>> {
    let nq = color_quant::NeuQuant::new(5, n, img.as_raw());
    let colours: Vec<[u8; 4]> = nq.color_map_rgba().chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
    let idx: Vec<u8> = img.as_raw().chunks_exact(4).map(|p| nq.index_of(p) as u8).collect();
    write_indexed(img.width(), img.height(), &colours, &idx)
}

fn write_indexed(w: u32, h: u32, colours: &[[u8; 4]], idx: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(png::ColorType::Indexed);
        e.set_depth(png::BitDepth::Eight);
        e.set_palette(colours.iter().flat_map(|c| [c[0], c[1], c[2]]).collect::<Vec<u8>>());
        if colours.iter().any(|c| c[3] != 255) {
            // tRNS only needs entries up to the last non-opaque one.
            let last = colours.iter().rposition(|c| c[3] != 255).unwrap_or(0);
            e.set_trns(colours[..=last].iter().map(|c| c[3]).collect::<Vec<u8>>());
        }
        e.set_compression(png::Compression::High);
        e.set_filter(png::Filter::NoFilter);
        let mut w = e.write_header().ok()?;
        w.write_image_data(idx).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::jpeg::JpegEncoder;

    fn jpeg_at(q: u8) -> Vec<u8> {
        let img = image::RgbImage::from_fn(64, 64, |x, y| image::Rgb([x as u8 * 4, y as u8 * 4, 128]));
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, q).encode_image(&img).unwrap();
        out
    }

    #[test]
    fn estimates_jpeg_quality() {
        for q in [40u8, 65, 75, 85, 95] {
            let est = jpeg_quality(&jpeg_at(q)).unwrap();
            assert!((est as i32 - q as i32).abs() <= 2, "saved at {q}, estimated {est}");
        }
        assert_eq!(jpeg_quality(b"not a jpeg"), None);
    }

    #[test]
    fn palette_png_round_trip() {
        let colours = [[255, 0, 0, 255], [0, 128, 0, 255], [0, 0, 0, 0]];
        let img = RgbaImage::from_fn(40, 40, |x, y| Rgba(colours[((x / 10 + y / 10) % 3) as usize]));
        let png = remap(&img, &colours).unwrap();
        assert_eq!(png_palette(&png).unwrap(), colours.to_vec());
        let back = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(back, img, "flat colours on the palette survive exactly");
    }

    #[test]
    fn photo_like_images_get_no_palette() {
        let photo = RgbaImage::from_fn(100, 100, |x, y| Rgba([x as u8 * 2, y as u8 * 2, (x + y) as u8, 255]));
        assert!(!few_colours(&photo, LOW_COLOUR_LIMIT));
        let png = {
            let mut b = Vec::new();
            image::DynamicImage::ImageRgba8(photo.clone())
                .write_to(&mut std::io::Cursor::new(&mut b), image::ImageFormat::Png)
                .unwrap();
            b
        };
        assert!(png_candidates(&png, &photo, &photo).is_empty());
    }
}
