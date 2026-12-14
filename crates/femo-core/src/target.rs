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
    /// "full", "half" or "third". "Custom" is a UI option, not produced here.
    pub id: String,
    pub label: String,
    pub size: u32,
    pub recommended: bool,
}

/// Suggest square target sizes from a screen resolution.
/// Based on the screen's short edge, so portrait/landscape reporting doesn't matter.
/// Options below `MIN_SUGGESTED_SIZE` are dropped.
pub fn suggest_targets(screen_width: u32, screen_height: u32) -> Vec<Suggestion> {
    let short = screen_width.min(screen_height);
    let options = [
        ("full", "Full screen", short),
        ("half", "Half", short / 2),
        ("third", "Third", short / 3),
    ];
    let mut out: Vec<Suggestion> = options
        .iter()
        .filter(|(_, _, size)| *size >= MIN_SUGGESTED_SIZE)
        .map(|(id, label, size)| Suggestion {
            id: id.to_string(),
            label: label.to_string(),
            size: *size,
            recommended: false,
        })
        .collect();
    // Recommend "half" when available (safe for most list/grid themes), otherwise full screen.
    if let Some(s) = out.iter_mut().find(|s| s.id == "half") {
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
        assert_eq!(sizes, vec![1080, 540, 360]);
        assert!(s[1].recommended);
        // Same answer in portrait.
        assert_eq!(suggest_targets(1080, 1920), s);
        // 640x480: third = 160 is dropped.
        let small: Vec<u32> = suggest_targets(640, 480).iter().map(|x| x.size).collect();
        assert_eq!(small, vec![480, 240]);
    }
}
