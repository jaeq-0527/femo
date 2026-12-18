//! FEMO's look: retro/handheld flavour, blue accent, light and dark.
//!
//! - Body text: Atkinson Hyperlegible (built for readability).
//! - Headings: Press Start 2P (8-bit arcade lettering).
//! - Colours: a handheld "shell" palette (charcoal in dark mode, warm grey in
//!   light mode) with one blue accent; amber for warnings, red only for risk.
//! - Follows the Windows light/dark setting; a switch in the header overrides it.
//!
//! Fonts are SIL Open Font License; licenses are in assets/fonts.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke, TextStyle,
};

const HEADING: &str = "heading";
const BOLD: &str = "bold";

struct Palette {
    bg: Color32,
    card: Color32,
    card_stroke: Color32,
    field: Color32,
    text: Color32,
    weak: Color32,
    accent: Color32,
    accent_hover: Color32,
    accent_soft: Color32,
}

const DARK: Palette = Palette {
    bg: Color32::from_rgb(0x15, 0x17, 0x1D),
    card: Color32::from_rgb(0x1F, 0x22, 0x2B),
    card_stroke: Color32::from_rgb(0x2E, 0x33, 0x40),
    field: Color32::from_rgb(0x12, 0x14, 0x19),
    text: Color32::from_rgb(0xE6, 0xE8, 0xEE),
    weak: Color32::from_rgb(0x8C, 0x92, 0xA3),
    accent: Color32::from_rgb(0x4C, 0x8D, 0xFF),
    accent_hover: Color32::from_rgb(0x6E, 0xA4, 0xFF),
    accent_soft: Color32::from_rgb(0x22, 0x33, 0x55),
};

const LIGHT: Palette = Palette {
    bg: Color32::from_rgb(0xE6, 0xE3, 0xDC),
    card: Color32::from_rgb(0xF8, 0xF7, 0xF3),
    card_stroke: Color32::from_rgb(0xD2, 0xCE, 0xC4),
    field: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    text: Color32::from_rgb(0x1C, 0x1F, 0x26),
    weak: Color32::from_rgb(0x66, 0x6B, 0x76),
    accent: Color32::from_rgb(0x25, 0x63, 0xEB),
    accent_hover: Color32::from_rgb(0x1D, 0x4F, 0xC4),
    accent_soft: Color32::from_rgb(0xDB, 0xE6, 0xFF),
};

fn pal(ui: &egui::Ui) -> &'static Palette {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
}

pub fn accent(ui: &egui::Ui) -> Color32 {
    pal(ui).accent
}
pub fn warn(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(0xF2, 0xB3, 0x4C) } else { Color32::from_rgb(0xB4, 0x6A, 0x00) }
}
pub fn danger(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(0xFF, 0x6B, 0x6B) } else { Color32::from_rgb(0xC6, 0x28, 0x28) }
}
pub fn ok(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(0x5F, 0xD0, 0x8A) } else { Color32::from_rgb(0x1E, 0x8E, 0x4E) }
}

/// Load fonts, text sizes and both colour themes. Call once at startup.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let add = |fonts: &mut FontDefinitions, name: &str, bytes: &'static [u8]| {
        fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    };
    add(&mut fonts, "atkinson", include_bytes!("../assets/fonts/AtkinsonHyperlegible-Regular.ttf"));
    add(&mut fonts, "atkinson-bold", include_bytes!("../assets/fonts/AtkinsonHyperlegible-Bold.ttf"));
    add(&mut fonts, "pixel", include_bytes!("../assets/fonts/PressStart2P-Regular.ttf"));
    // egui's built-in fonts stay as fallbacks for symbols our fonts don't have.
    let defaults = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let with = |first: &str, also: &[&str]| {
        let mut v = vec![first.to_owned()];
        v.extend(also.iter().map(|s| s.to_string()));
        v.extend(defaults.iter().cloned());
        v
    };
    fonts.families.insert(FontFamily::Proportional, with("atkinson", &[]));
    fonts.families.insert(FontFamily::Name(HEADING.into()), with("pixel", &["atkinson"]));
    fonts.families.insert(FontFamily::Name(BOLD.into()), with("atkinson-bold", &["atkinson"]));
    ctx.set_fonts(fonts);

    // Press Start 2P is very wide and blocky, so it's set smaller than a normal
    // font; sizes are multiples of 8 px-ish where possible so pixels stay crisp.
    ctx.all_styles_mut(|style| {
        use FontFamily::Proportional as P;
        style.text_styles = [
            (TextStyle::Heading, FontId::new(14.0, FontFamily::Name(HEADING.into()))),
            (TextStyle::Name("title".into()), FontId::new(28.0, FontFamily::Name(HEADING.into()))),
            (TextStyle::Name("tagline".into()), FontId::new(10.0, FontFamily::Name(HEADING.into()))),
            (TextStyle::Name("bold".into()), FontId::new(16.0, FontFamily::Name(BOLD.into()))),
            (TextStyle::Body, FontId::new(16.0, P)),
            (TextStyle::Button, FontId::new(16.0, P)),
            (TextStyle::Small, FontId::new(13.0, P)),
            (TextStyle::Monospace, FontId::new(14.0, FontFamily::Monospace)),
        ]
        .into();
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = 30.0;
    });

    ctx.set_visuals_of(egui::Theme::Dark, visuals(egui::Visuals::dark(), &DARK));
    ctx.set_visuals_of(egui::Theme::Light, visuals(egui::Visuals::light(), &LIGHT));
    ctx.options_mut(|o| o.theme_preference = egui::ThemePreference::System);
    // Development builds: FEMO_DEMO_THEME=light|dark for screenshots.
    #[cfg(debug_assertions)]
    if let Ok(t) = std::env::var("FEMO_DEMO_THEME") {
        ctx.set_theme(if t == "light" { egui::Theme::Light } else { egui::Theme::Dark });
    }
}

fn visuals(mut v: egui::Visuals, p: &Palette) -> egui::Visuals {
    let r = CornerRadius::same(8);
    v.panel_fill = p.bg;
    v.window_fill = p.card;
    v.window_stroke = Stroke::new(1.0, p.card_stroke);
    v.window_corner_radius = CornerRadius::same(12);
    v.extreme_bg_color = p.field; // text boxes, progress bar track
    v.faint_bg_color = p.card;
    v.weak_text_color = Some(p.weak);
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.accent;
    v.selection.stroke = Stroke::new(1.5, Color32::WHITE); // text on the blue selection
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = r;
    }
    v.widgets.noninteractive.corner_radius = r;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.card_stroke);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.inactive.weak_bg_fill = p.accent_soft;
    v.widgets.inactive.bg_fill = p.accent_soft;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.card_stroke);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.hovered.weak_bg_fill = p.accent_soft;
    v.widgets.hovered.bg_fill = p.accent_soft;
    v.widgets.hovered.bg_stroke = Stroke::new(1.5, p.accent);
    v.widgets.hovered.fg_stroke = Stroke::new(1.5, p.text);
    v.widgets.active.weak_bg_fill = p.accent;
    v.widgets.active.bg_fill = p.accent;
    v.widgets.active.fg_stroke = Stroke::new(2.0, Color32::WHITE);
    v
}

/// Which header button was clicked.
#[derive(Default)]
pub struct HeaderClicks {
    pub history: bool,
    pub help: bool,
}

/// "FEMO" title with a small tagline, the Past runs (clock) button and the "?" button.
/// (Light/dark follows Windows.)
pub fn header(ui: &mut egui::Ui) -> HeaderClicks {
    let mut clicks = HeaderClicks::default();
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(egui::RichText::new("FEMO").text_style(TextStyle::Name("title".into())).color(accent(ui)));
            ui.label(
                egui::RichText::new("FRONTEND MEDIA OPTIMIZER")
                    .text_style(TextStyle::Name("tagline".into()))
                    .color(pal(ui).weak),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
            // Right to left: "?" at the far right, the clock to its left.
            clicks.help = help_button(ui);
            ui.add_space(4.0);
            clicks.history = history_button(ui);
        });
    });
    ui.label(egui::RichText::new("Shrink frontend artwork so it fits your handheld's screen.").color(pal(ui).weak));
    clicks
}

/// Round clock-with-arrow button (like a browser's history) that opens Past runs.
fn history_button(ui: &mut egui::Ui) -> bool {
    let p = pal(ui);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::click());
    let resp = resp.on_hover_text("Past runs");
    let col = if resp.hovered() { p.accent_hover } else { p.accent };
    let painter = ui.painter();
    let c = rect.center();
    painter.circle(c, 15.0, p.accent_soft, Stroke::new(2.0, col));
    // Clock face as an arc with a gap at the upper left (angles: 0 = 3 o'clock, clockwise).
    let r = 7.5;
    let w = 1.8;
    let pt = |deg: f32| c + egui::vec2(deg.to_radians().cos(), deg.to_radians().sin()) * r;
    let arc: Vec<egui::Pos2> = (0..=30).map(|i| pt(240.0 + 300.0 * i as f32 / 30.0)).collect();
    painter.add(egui::Shape::line(arc, Stroke::new(w, col)));
    // Arrowhead at the 240° end, pointing back in time (anticlockwise).
    let a = 240f32.to_radians();
    let tip = pt(240.0);
    let dir = egui::vec2(a.sin(), -a.cos());
    let side = egui::vec2(-dir.y, dir.x);
    painter.add(egui::Shape::convex_polygon(
        vec![tip + dir * 2.6, tip - dir * 1.8 + side * 2.6, tip - dir * 1.8 - side * 2.6],
        col,
        Stroke::NONE,
    ));
    // Hands.
    painter.line_segment([c, c + egui::vec2(0.0, -4.2)], Stroke::new(w, col));
    painter.line_segment([c, c + egui::vec2(3.0, 1.9)], Stroke::new(w, col));
    resp.clicked()
}

/// Round "?" button that opens "How it works".
fn help_button(ui: &mut egui::Ui) -> bool {
    let p = pal(ui);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::click());
    let resp = resp.on_hover_text("How it works");
    let ring = if resp.hovered() { p.accent_hover } else { p.accent };
    ui.painter().circle(rect.center(), 15.0, p.accent_soft, Stroke::new(2.0, ring));
    ui.painter().text(
        rect.center() + egui::vec2(1.0, 1.0),
        egui::Align2::CENTER_CENTER,
        "?",
        egui::FontId::new(14.0, egui::FontFamily::Name(HEADING.into())),
        ring,
    );
    resp.clicked()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StepState {
    Locked,
    Active,
    Done,
}

/// One numbered step as a card. Locked steps show only their dimmed header.
pub fn step_card(ui: &mut egui::Ui, n: u32, title: &str, state: StepState, add: impl FnOnce(&mut egui::Ui)) {
    let p = pal(ui);
    let stroke = match state {
        StepState::Active => Stroke::new(1.5, p.accent),
        _ => Stroke::new(1.0, p.card_stroke),
    };
    ui.add_space(4.0);
    egui::Frame::new()
        .fill(p.card)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                badge(ui, n, state);
                let mut t = egui::RichText::new(title).heading();
                if state == StepState::Locked {
                    t = t.color(p.weak);
                }
                ui.label(t);
            });
            if state != StepState::Locked {
                ui.add_space(4.0);
                add(ui);
            }
        });
}

/// Numbered circle: outline when locked, accent when active, filled when done.
fn badge(ui: &mut egui::Ui, n: u32, state: StepState) {
    let p = pal(ui);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::hover());
    let c = rect.center();
    let (fill, stroke, text) = match state {
        StepState::Locked => (Color32::TRANSPARENT, Stroke::new(1.5, p.weak), p.weak),
        StepState::Active => (p.accent_soft, Stroke::new(2.0, p.accent), p.accent),
        StepState::Done => (p.accent, Stroke::new(2.0, p.accent), Color32::WHITE),
    };
    ui.painter().circle(c, 13.0, fill, stroke);
    ui.painter().text(
        c,
        egui::Align2::CENTER_CENTER,
        n.to_string(),
        FontId::new(15.0, FontFamily::Name(BOLD.into())),
        text,
    );
}

/// The main call-to-action button: filled accent, white text.
pub fn primary_button(ui: &egui::Ui, text: &str) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(text.to_owned()).text_style(TextStyle::Name("bold".into())).color(Color32::WHITE))
        .fill(pal(ui).accent)
        .min_size(egui::vec2(0.0, 36.0))
}

#[allow(dead_code)]
pub fn accent_hover(ui: &egui::Ui) -> Color32 {
    pal(ui).accent_hover
}
