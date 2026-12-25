//! The look shared by the settings window and the installer: fonts, colours and controls. The windows are plain and dark on
//! purpose: the light, and an accent taken from it, are the only colour in them.
use eframe::egui::{self, Align2, Color32, FontFamily, FontId, Pos2, Rect, Response, Sense, Stroke, Ui};

pub const BG: Color32 = Color32::from_rgb(12, 13, 17);
pub const SIDE: Color32 = Color32::from_rgb(8, 9, 12);
pub const CARD: Color32 = Color32::from_rgb(21, 23, 29);
pub const FIELD: Color32 = Color32::from_rgb(34, 37, 46);
pub const HAIR: Color32 = Color32::from_rgb(34, 37, 46);
pub const TEXT: Color32 = Color32::from_rgb(236, 239, 245);
pub const SOFT: Color32 = Color32::from_rgb(160, 167, 182);
pub const FAINT: Color32 = Color32::from_rgb(120, 127, 143);
pub const INK: Color32 = Color32::from_rgb(10, 12, 18);

pub fn body(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
pub fn semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semi".into()))
}
pub fn head(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("head".into()))
}
#[allow(dead_code)]
pub fn heavy(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("heavy".into()))
}

pub fn install(ctx: &egui::Context) {
    let mut f = egui::FontDefinitions::empty();
    let fonts: [(&str, &'static [u8]); 4] = [
        ("body", include_bytes!("../assets/fonts/Inter-Regular.ttf")),
        ("semi", include_bytes!("../assets/fonts/Inter-SemiBold.ttf")),
        ("head", include_bytes!("../assets/fonts/Poppins-SemiBold.ttf")),
        ("heavy", include_bytes!("../assets/fonts/Poppins-ExtraBold.ttf")),
    ];
    for (name, data) in fonts {
        f.font_data.insert(name.into(), egui::FontData::from_static(data));
        f.families.insert(FontFamily::Name(name.into()), vec![name.into(), "body".into()]);
    }
    f.families.insert(FontFamily::Proportional, vec!["body".into()]);
    f.families.insert(FontFamily::Monospace, vec!["body".into()]);
    ctx.set_fonts(f);
    // always dark, also when Windows itself is set to light
    ctx.set_theme(egui::Theme::Dark);
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.window_stroke = Stroke::new(1.0_f32, HAIR);
    v.menu_rounding = egui::Rounding::same(10.0);
    v.extreme_bg_color = FIELD;
    v.override_text_color = Some(TEXT);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, HAIR);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.rounding = egui::Rounding::same(8.0);
        w.bg_fill = FIELD;
        w.weak_bg_fill = FIELD;
        w.expansion = 0.0;
    }
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    ctx.set_visuals_of(egui::Theme::Dark, v);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        s.spacing.item_spacing = egui::vec2(8.0, 0.0);
        s.spacing.scroll = egui::style::ScrollStyle { bar_width: 6.0, floating: true, ..egui::style::ScrollStyle::floating() };
        s.interaction.selectable_labels = false;
        s.interaction.tooltip_delay = 0.4;
    });
}

/// The window icon.
pub fn icon() -> egui::IconData {
    let (w, h, rgba) = logo_pixels();
    egui::IconData { rgba, width: w, height: h }
}

fn logo_pixels() -> (u32, u32, Vec<u8>) {
    match image::load_from_memory(include_bytes!("../assets/logo-96.png")) {
        Ok(i) => {
            let i = i.to_rgba8();
            (i.width(), i.height(), i.into_raw())
        }
        Err(_) => (1, 1, vec![0; 4]),
    }
}

pub fn logo(ctx: &egui::Context) -> egui::TextureHandle {
    let (w, h, rgba) = logo_pixels();
    let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
    ctx.load_texture("logo", img, egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR })
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t.clamp(0.0, 1.0)) as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// A colour of the light made calm and bright enough to be used for controls, with dark text on it.
pub fn accent(c: [u8; 3]) -> Color32 {
    let (h, _, s) = crate::visual::rgb_to_hls(c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0);
    let (r, g, b) = crate::visual::hls_to_rgb(h, 0.74, s.min(0.85));
    Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8)
}

pub fn text(ui: &Ui, pos: Pos2, align: Align2, s: &str, font: FontId, color: Color32) -> Rect {
    ui.painter().text(pos, align, s, font, color)
}

fn hand(ui: &Ui, r: &Response) {
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}

fn focus_ring(ui: &Ui, r: &Response, rect: Rect, round: f32, color: Color32) {
    if r.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.5), egui::Rounding::same(round + 2.5), Stroke::new(1.5_f32, color));
    }
}

/// The switch itself, painted in `rect`.
pub fn switch(ui: &mut Ui, rect: Rect, id: egui::Id, on: &mut bool, accent: Color32) -> bool {
    let r = ui.interact(rect, id, Sense::click());
    let flipped = r.clicked();
    if flipped {
        *on = !*on;
    }
    let t = ui.ctx().animate_bool_with_time(id, *on, 0.14);
    let off = if r.hovered() { Color32::from_rgb(70, 75, 90) } else { Color32::from_rgb(56, 60, 73) };
    ui.painter().rect_filled(rect, egui::Rounding::same(rect.height() / 2.0), mix(off, accent, t));
    let k = rect.height() / 2.0;
    let x = rect.left() + k + t * (rect.width() - 2.0 * k);
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), k - 3.5, mix(Color32::from_rgb(214, 218, 228), INK, t));
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *on, ""));
    focus_ring(ui, &r, rect, k, accent);
    hand(ui, &r);
    flipped
}

#[allow(dead_code)]
pub enum Kind {
    Primary,
    Quiet,
}

/// A button with its text in the middle.
pub fn button(ui: &mut Ui, rect: Rect, label: &str, kind: Kind, accent: Color32, size: f32) -> bool {
    let r = ui.interact(rect, ui.id().with(("btn", label)), Sense::click());
    let h = ui.ctx().animate_bool_with_time(r.id, r.hovered(), 0.12);
    let (fill, ink) = match kind {
        Kind::Primary => (mix(accent, Color32::WHITE, h * 0.28), INK),
        Kind::Quiet => (mix(FIELD, Color32::from_rgb(56, 60, 74), h), TEXT),
    };
    let round = if matches!(kind, Kind::Primary) { rect.height() / 2.0 } else { 9.0 };
    let rect = if r.is_pointer_button_down_on() { rect.shrink(1.0) } else { rect };
    ui.painter().rect_filled(rect, egui::Rounding::same(round), fill);
    let font = if matches!(kind, Kind::Primary) { head(size) } else { semi(size) };
    text(ui, rect.center(), Align2::CENTER_CENTER, label, font, ink);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    focus_ring(ui, &r, rect, round, accent);
    hand(ui, &r);
    r.clicked()
}

/// One of a few choices, side by side in one bar; the marker slides to the picked one.
pub fn segments<T: PartialEq + Copy>(ui: &mut Ui, rect: Rect, id: &str, value: &mut T, options: &[(T, &str)], accent: Color32) -> bool {
    let id = ui.id().with(id);
    ui.painter().rect_filled(rect, egui::Rounding::same(10.0), FIELD);
    let w = (rect.width() - 6.0) / options.len() as f32;
    let picked = options.iter().position(|o| o.0 == *value).unwrap_or(0);
    let at = ui.ctx().animate_value_with_time(id, picked as f32, 0.16);
    let mark = Rect::from_min_size(egui::pos2(rect.left() + 3.0 + at * w, rect.top() + 3.0), egui::vec2(w, rect.height() - 6.0));
    ui.painter().rect_filled(mark, egui::Rounding::same(7.5), accent);
    let mut changed = false;
    for (i, (v, label)) in options.iter().enumerate() {
        let cell = Rect::from_min_size(egui::pos2(rect.left() + 3.0 + i as f32 * w, rect.top() + 3.0), egui::vec2(w, rect.height() - 6.0));
        let r = ui.interact(cell, id.with(i), Sense::click());
        let near = (1.0 - (at - i as f32).abs()).clamp(0.0, 1.0);
        let idle = if r.hovered() { TEXT } else { SOFT };
        text(ui, cell.center(), Align2::CENTER_CENTER, label, semi(13.0), mix(idle, INK, near));
        r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, i == picked, *label));
        focus_ring(ui, &r, cell, 7.5, accent);
        hand(ui, &r);
        if r.clicked() && *value != *v {
            *value = *v;
            changed = true;
        }
    }
    changed
}

/// A slider across the whole of `rect`. Drag or click anywhere on it, arrow keys when focused, double-click for `reset`.
pub fn slider(ui: &mut Ui, rect: Rect, id: &str, value: &mut f64, min: f64, max: f64, step: f64, reset: Option<f64>, accent: Color32) {
    let id = ui.id().with(id);
    let r = ui.interact(rect, id, Sense::click_and_drag());
    let pad = 8.0;
    let (x0, x1) = (rect.left() + pad, rect.right() - pad);
    let snap = |v: f64| if step > 0.0 { (((v - min) / step).round() * step + min).clamp(min, max) } else { v.clamp(min, max) };
    if r.double_clicked() {
        if let Some(d) = reset {
            *value = d.clamp(min, max);
        }
    } else if r.dragged() || r.clicked() {
        if let Some(p) = r.interact_pointer_pos() {
            *value = snap(min + (max - min) * ((p.x - x0) / (x1 - x0)).clamp(0.0, 1.0) as f64);
        }
        r.request_focus();
    }
    if r.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { horizontal_arrows: true, ..Default::default() }));
        let d = ui.input(|i| i.num_presses(egui::Key::ArrowRight) as f64 - i.num_presses(egui::Key::ArrowLeft) as f64);
        if d != 0.0 {
            *value = snap(*value + d * if step > 0.0 { step } else { (max - min) / 100.0 });
        }
    }
    let hot = ui.ctx().animate_bool_with_time(id, r.hovered() || r.dragged(), 0.12);
    let y = rect.center().y;
    let x = x0 + (x1 - x0) * (((*value - min) / (max - min)).clamp(0.0, 1.0)) as f32;
    let rail = |a: f32, b: f32| Rect::from_min_max(egui::pos2(a, y - 2.0), egui::pos2(b, y + 2.0));
    ui.painter().rect_filled(rail(x0 - 2.0, x1 + 2.0), egui::Rounding::same(2.0), Color32::from_rgb(50, 54, 66));
    ui.painter().rect_filled(rail(x0 - 2.0, x), egui::Rounding::same(2.0), accent);
    ui.painter().circle_filled(egui::pos2(x, y), 11.0, accent.gamma_multiply(0.22 * hot));
    ui.painter().circle_filled(egui::pos2(x, y), 6.5 + hot, Color32::WHITE);
    let v = *value;
    r.widget_info(|| egui::WidgetInfo::slider(true, v, ""));
    hand(ui, &r);
}
