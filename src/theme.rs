//! Farver, skrifter og de få byggeklodser, hele brugerfladen er lavet af.
use eframe::egui::*;
use std::sync::Arc;

pub const PAPER: Color32 = Color32::from_rgb(0x20, 0x24, 0x2b);
pub const PANEL: Color32 = Color32::from_rgb(0x18, 0x1b, 0x21);
pub const LIFT: Color32 = Color32::from_rgb(0x2c, 0x32, 0x3b);
pub const HOVER: Color32 = Color32::from_rgb(0x36, 0x3d, 0x48);
pub const LINE: Color32 = Color32::from_rgb(0x3d, 0x45, 0x50);
pub const INK: Color32 = Color32::from_rgb(0xec, 0xea, 0xe4);
pub const DIM: Color32 = Color32::from_rgb(0xa3, 0xab, 0xb5);
pub const COPPER: Color32 = Color32::from_rgb(0xe0, 0x8a, 0x5b);
pub const COPPER_LIT: Color32 = Color32::from_rgb(0xf0, 0xa1, 0x77);
pub const ON_COPPER: Color32 = Color32::from_rgb(0x25, 0x13, 0x0a);
pub const CHOSEN: Color32 = Color32::from_rgb(0x3a, 0x30, 0x2c);
pub const PATINA: Color32 = Color32::from_rgb(0x63, 0xb8, 0x9f);
pub const AMBER: Color32 = Color32::from_rgb(0xe9, 0xc4, 0x6a);
pub const RED: Color32 = Color32::from_rgb(0xf0, 0x80, 0x6a);

pub const SIZE: f32 = 14.0;

pub fn bold_family() -> FontFamily { FontFamily::Name("fed".into()) }
pub fn font(size: f32) -> FontId { FontId::monospace(size) }
pub fn bold_font(size: f32) -> FontId { FontId::new(size, bold_family()) }
pub fn bold(s: impl Into<String>) -> RichText { RichText::new(s).family(bold_family()) }
pub fn dim(s: impl Into<String>) -> RichText { RichText::new(s).color(DIM) }

pub fn apply(ctx: &Context) {
    // Windows' egen terminalskrift. Findes den ikke, bruges den indbyggede.
    let mut fonts = FontDefinitions::default();
    let dir = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or("C:\\Windows".into())).join("Fonts");
    let mut stack = fonts.families[&FontFamily::Monospace].clone();
    // Consolas har al sin ekstra linjeafstand forneden. Ryk bogstaverne ned, så de står midt på linjen.
    let tweak = FontTweak { y_offset_factor: 0.16, ..Default::default() };
    let mut add = |name: &str, file: &str| std::fs::read(dir.join(file)).map(|b| { fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(b).tweak(tweak))); }).is_ok();
    let (regular, heavy) = (add("consolas", "consola.ttf"), add("consolas-fed", "consolab.ttf"));
    let mut strong = stack.clone();
    if regular { stack.insert(0, "consolas".into()); strong.insert(0, "consolas".into()); }
    if heavy { strong.insert(0, "consolas-fed".into()); }
    fonts.families.insert(FontFamily::Monospace, stack.clone());
    fonts.families.insert(FontFamily::Proportional, stack);
    fonts.families.insert(bold_family(), strong);
    ctx.set_fonts(fonts);

    ctx.set_theme(Theme::Dark);
    ctx.style_mut_of(Theme::Dark, |s| {
        for (t, size) in [(TextStyle::Body, SIZE), (TextStyle::Button, SIZE), (TextStyle::Monospace, SIZE), (TextStyle::Small, 12.5), (TextStyle::Heading, 20.0)] { s.text_styles.insert(t, font(size)); }
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(12.0, 5.0);
        s.spacing.interact_size.y = 28.0;
        s.spacing.icon_width = 16.0;
        s.spacing.scroll = style::ScrollStyle { bar_width: 8.0, ..style::ScrollStyle::solid() };
        let v = &mut s.visuals;
        v.panel_fill = PAPER;
        v.window_fill = PAPER;
        v.extreme_bg_color = PANEL;
        v.faint_bg_color = PANEL;
        v.window_stroke = Stroke::new(1.0_f32, LINE);
        v.window_corner_radius = CornerRadius::ZERO;
        v.menu_corner_radius = CornerRadius::ZERO;
        v.popup_shadow = Shadow { offset: [4, 4], blur: 0, spread: 0, color: Color32::from_black_alpha(100) };
        v.window_shadow = Shadow { offset: [6, 6], blur: 0, spread: 0, color: Color32::from_black_alpha(110) };
        v.hyperlink_color = PATINA;
        v.selection.bg_fill = Color32::from_rgb(0x6b, 0x42, 0x2b);
        v.selection.stroke = Stroke::new(1.0_f32, INK);
        v.text_cursor.stroke = Stroke::new(2.0_f32, COPPER);
        v.override_text_color = None;
        let w = &mut v.widgets;
        for (state, fill, line) in [(&mut w.noninteractive, PAPER, LINE), (&mut w.inactive, LIFT, LINE), (&mut w.hovered, HOVER, PATINA), (&mut w.active, HOVER, COPPER), (&mut w.open, HOVER, LINE)] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::new(1.0_f32, line);
            state.fg_stroke = Stroke::new(1.5_f32, INK);
            state.corner_radius = CornerRadius::ZERO;
            state.expansion = 0.0;
        }
    });
}

#[derive(Clone, Copy, PartialEq)]
/// `Primary` er den ene fyldte knap på skærmen. `Accent` er sidens egen vigtigste handling.
pub enum Look { Plain, Primary, Accent, Danger }

/// En knap i launcherens stil. Kan bruges med tastatur ligesom egui's egne.
pub fn button(ui: &mut Ui, text: &str, look: Look, enabled: bool) -> Response { sized_button(ui, text, look, enabled, SIZE, Vec2::ZERO) }

pub fn sized_button(ui: &mut Ui, text: &str, look: Look, enabled: bool, size: f32, min: Vec2) -> Response {
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        let mut rich = RichText::new(text).size(size);
        match look {
            Look::Primary if enabled => {
                rich = rich.family(bold_family()).color(ON_COPPER);
                for (s, fill) in [(&mut w.inactive, COPPER), (&mut w.hovered, COPPER_LIT), (&mut w.active, COPPER_LIT)] { s.weak_bg_fill = fill; s.bg_stroke.color = fill; }
            }
            Look::Accent if enabled => {
                rich = rich.family(bold_family()).color(COPPER_LIT);
                for s in [&mut w.inactive, &mut w.hovered, &mut w.active] { s.bg_stroke.color = COPPER; }
                w.inactive.weak_bg_fill = CHOSEN;
            }
            Look::Danger if enabled => { rich = rich.color(RED); w.hovered.weak_bg_fill = Color32::from_rgb(0x46, 0x26, 0x1f); }
            _ => {}
        }
        let b = Button::new(rich).min_size(min);
        // En knap med fast størrelse får teksten i midten, uanset hvad den står i.
        let r = if min == Vec2::ZERO { ui.add_enabled(enabled, b) } else {
            let size = vec2(min.x, min.y.max(ui.spacing().interact_size.y));
            ui.allocate_ui_with_layout(size, Layout::centered_and_justified(Direction::TopDown), |ui| ui.add_enabled(enabled, b)).inner
        };
        focus_ring(ui, &r);
        r.on_hover_cursor(CursorIcon::PointingHand)
    }).inner
}

/// Tydelig ramme om det, tastaturet står på.
pub fn focus_ring(ui: &Ui, r: &Response) { if r.has_focus() { ui.painter().rect_stroke(r.rect.expand(2.0), 0.0, Stroke::new(2.0_f32, PATINA), StrokeKind::Outside); } }

pub fn link(ui: &mut Ui, text: &str) -> Response { ui.add(Label::new(RichText::new(text).color(PATINA).underline()).sense(Sense::click())).on_hover_cursor(CursorIcon::PointingHand) }

/// "# Overskrift"
pub fn heading(ui: &mut Ui, text: &str, color: Color32) {
    ui.horizontal(|ui| { ui.spacing_mut().item_spacing.x = 0.0; ui.label(bold("# ").color(if color == INK { PATINA } else { color })); ui.label(bold(text).color(color)); });
}

pub fn hint(ui: &mut Ui, text: &str) { if !text.is_empty() { ui.add(Label::new(dim(text)).wrap()); } }

pub fn hline(ui: &Ui, rect: Rect) { ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0_f32, LINE)); }

/// Tekst på én linje, der bliver afkortet med "…". Returnerer bredden.
pub fn line(ui: &Ui, rect: Rect, text: &str, font: FontId, color: Color32) -> f32 {
    let mut job = text::LayoutJob::simple_singleline(text.into(), font, color);
    job.wrap = text::TextWrapping::truncate_at_width(rect.width().max(0.0));
    let g = ui.painter().layout_job(job);
    let w = g.size().x;
    ui.painter().galley(pos2(rect.left(), rect.center().y - g.size().y / 2.0), g, color);
    w
}

/// Et felt, hvor hele fladen kan trykkes på.
pub fn hit(ui: &mut Ui, size: Vec2, label: &str, selected: Option<bool>) -> (Rect, Response) {
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    let text = label.to_string();
    r.widget_info(|| match selected { Some(s) => WidgetInfo::selected(WidgetType::SelectableLabel, true, s, &text), None => WidgetInfo::labeled(WidgetType::Button, true, &text) });
    focus_ring(ui, &r);
    (rect, r.on_hover_cursor(CursorIcon::PointingHand))
}

/* ---------- Pixelkunst: hver instans får sin egen blok ud fra sit id ---------- */

const BIOMES: [[u32; 3]; 5] = [[0x6fae4c, 0x8a6242, 0xe9b44c], [0xe7cd8d, 0xc9a45f, 0x4fb3a5], [0xdfe9ec, 0x7d6a5c, 0x6fd3e3], [0xa33a34, 0x7a2828, 0xffb347], [0x4fa08c, 0x4a4a58, 0xc58bea]];

/// Samme talrække som i den gamle udgave, så ens instanser beholder deres blok.
fn random(seed: &str) -> impl FnMut() -> f64 {
    let mut h: u32 = 2166136261;
    for c in seed.encode_utf16() { h = (h ^ c as u32).wrapping_mul(16777619); }
    move || {
        h = h.wrapping_add(0x6d2b79f5);
        let mut t = (h ^ (h >> 15)).wrapping_mul(1 | h);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        (t ^ (t >> 14)) as f64 / 4294967296.0
    }
}

pub fn block(id: &str) -> ColorImage {
    let b = BIOMES[(random(id)() * 5.0) as usize];
    let mut r = random(&format!("{id}blok"));
    let mut px = vec![];
    for y in 0..9 {
        for _ in 0..9 {
            let grass = y < 2 + r().round() as i32;
            let c = if grass { b[0] } else if r() > 0.93 { b[2] } else { b[1] };
            let by = (r() * 4.0) as i32 * 7 - 12;
            let f = |shift: u32| (((c >> shift) & 255) as i32 + by).clamp(0, 255) as u8;
            px.push(Color32::from_rgb(f(16), f(8), f(0)));
        }
    }
    ColorImage { size: [9, 9], pixels: px }
}

pub fn meter(part: f64, width: usize) -> String { let n = (part.clamp(0.0, 1.0) * width as f64).round() as usize; format!("[{}{}]", "#".repeat(n), ".".repeat(width - n)) }

pub fn mb(bytes: u64) -> String {
    let n = ((bytes as f64) / 1048576.0).round().to_string();
    let mut out = String::new();
    for (i, c) in n.chars().enumerate() { if i > 0 && (n.len() - i) % 3 == 0 { out.push('.'); } out.push(c); }
    out + " MB"
}

/// Til filer, der både kan være meget små og store.
pub fn size(bytes: u64) -> String {
    match bytes as f64 / 1048576.0 { m if m < 0.95 => format!("{} KB", bytes.div_ceil(1024)), m if m < 99.95 => format!("{m:.1} MB").replace('.', ","), _ => mb(bytes) }
}

pub fn date(ms: i64) -> String {
    use chrono::{Local, TimeZone};
    Local.timestamp_millis_opt(ms).single().filter(|_| ms > 0).map(|t| t.format("%d-%m-%Y").to_string()).unwrap_or_default()
}

pub fn ago(ms: i64) -> String {
    use chrono::{Datelike, Local, TimeZone};
    const MONTHS: [&str; 12] = ["januar", "februar", "marts", "april", "maj", "juni", "juli", "august", "september", "oktober", "november", "december"];
    let Some(t) = Local.timestamp_millis_opt(ms).single() else { return String::new() };
    match (Local::now().date_naive() - t.date_naive()).num_days() {
        d if d <= 0 => format!("i dag {}", t.format("%H.%M")),
        1 => format!("i går {}", t.format("%H.%M")),
        d if d < 7 => format!("for {d} dage siden"),
        _ => format!("{}. {} {}", t.day(), MONTHS[t.month0() as usize], t.year()),
    }
}
