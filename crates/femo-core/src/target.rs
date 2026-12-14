use serde::{Deserialize, Serialize};

/// Smallest size the app will suggest. Below this, art looks mushy even as a thumbnail.
pub const MIN_SUGGESTED_SIZE: u32 = 200;

/// The box an image must fit inside. Aspect ratio is always kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub max_width: u32,
    pub max_height: u32,
}

impl Target {
    /// Square box: "longest side up to `size` px". The default shape.
    pub fn square(size: u32) -> Self {
        Self { max_width: size, max_height: size }
    }

    pub fn fits(&self, width: u32, height: u32) -> bool {
        width <= self.max_width && height <= self.max_height
    }

    /// New dimensions that fit inside the box, keeping aspect ratio.
    /// Returns the input unchanged if it already fits (never upscales).
    pub fn fit_dimensions(&self, width: u32, height: u32) -> (u32, u32) {
        if self.fits(width, height) || width == 0 || height == 0 {
            return (width, height);
        }
        let scale = f64::min(
            self.max_width as f64 / width as f64,
            self.max_height as f64 / height as f64,
        );
        let w = ((width as f64 * scale).round() as u32).clamp(1, self.max_width);
        let h = ((height as f64 * scale).round() as u32).clamp(1, self.max_height);
        (w, h)
    }
}

/// One of the multiple-choice target options shown to the user.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Suggestion {
    /// "100", "75" or "50" (percent of the screen's short edge). "Custom" is a UI option.
    pub id: String,
    pub label: String,
    pub size: u32,
    pub recommended: bool,
}

/// Suggest square target sizes from a screen resolution: 100%, 75% (recommended)
/// and 50% of the screen's short edge, so portrait/landscape reporting doesn't
/// matter. Options below `MIN_SUGGESTED_SIZE` are dropped.
pub fn suggest_targets(screen_width: u32, screen_height: u32) -> Vec<Suggestion> {
    let short = screen_width.min(screen_height);
    let mut out: Vec<Suggestion> = [100u32, 75, 50]
        .iter()
        .map(|pct| (pct, short * pct / 100))
        .filter(|(_, size)| *size >= MIN_SUGGESTED_SIZE)
        .map(|(pct, size)| Suggestion {
            id: pct.to_string(),
            label: format!("{pct}% of screen"),
            size,
            recommended: false,
        })
        .collect();
    // Recommend 75%: sharp even when a theme shows art fairly large, still a big saving.
    // (If 75% is under the minimum, recommend the largest option shown.)
    if let Some(s) = out.iter_mut().find(|s| s.id == "75") {
        s.recommended = true;
    } else if let Some(s) = out.first_mut() {
        s.recommended = true;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_aspect_and_never_upscales() {
        let t = Target::square(540);
        assert_eq!(t.fit_dimensions(1000, 1500), (360, 540));
        assert_eq!(t.fit_dimensions(1920, 1080), (540, 304));
        assert_eq!(t.fit_dimensions(300, 200), (300, 200));
        assert_eq!(t.fit_dimensions(540, 540), (540, 540));
    }

    #[test]
    fn suggestions_use_short_edge_and_drop_tiny() {
        let s = suggest_targets(1920, 1080);
        let sizes: Vec<u32> = s.iter().map(|x| x.size).collect();
        assert_eq!(sizes, vec![1080, 810, 540]);
        assert!(!s[0].recommended && s[1].recommended && !s[2].recommended);
        assert_eq!(s[1].label, "75% of screen");
        // Same answer in portrait.
        assert_eq!(suggest_targets(1080, 1920), s);
        // 640x480: all three shown (480, 360, 240).
        let small: Vec<u32> = suggest_targets(640, 480).iter().map(|x| x.size).collect();
        assert_eq!(small, vec![480, 360, 240]);
        // Tiny 320x240 screen: 50% = 120 is dropped.
        let tiny: Vec<u32> = suggest_targets(320, 240).iter().map(|x| x.size).collect();
        assert_eq!(tiny, vec![240]);
    }
}
