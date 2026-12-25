//! The settings window (its own process, `aurawin.exe --settings`, so it uses no memory when closed). At the top, a live
//! miniature of every display with the real light on it; below, everything that can be changed. Changes apply at once.
use crate::config::{self, ColorMode, DisplayMode, HaloMode, NotchMode, PerformanceMode, Profile, Settings};
use crate::light::{self, Light, Tile};
use crate::overlay::{monitors, Monitor};
use crate::theme::{self, Kind, CARD, FAINT, HAIR, SIDE, SOFT, TEXT};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Sense, Stroke, Ui};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Where you left off: page, display and window size/position, kept between openings.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
struct UiState {
    page: u8,
    selected: String,
    w: f32,
    h: f32,
    x: Option<f32>,
    y: Option<f32>,
}

fn ui_state_path() -> std::path::PathBuf {
    config::path().with_file_name("ui-state.json")
}

fn load_ui_state() -> UiState {
    std::fs::read_to_string(ui_state_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_ui_state(state: &UiState) {
    if let Ok(text) = serde_json::to_string(state) {
        let _ = std::fs::write(ui_state_path(), text);
    }
}

const MIN: [f32; 2] = [860.0, 620.0];

pub fn run() {
    let st = load_ui_state();
    let (w, h) = if st.w >= MIN[0] && st.h >= MIN[1] { (st.w, st.h) } else { (960.0, 780.0) };
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([w, h])
        .with_min_inner_size(MIN)
        .with_icon(theme::icon())
        .with_title("AuraWin");
    // only reopen where a display still is
    if let (Some(x), Some(y)) = (st.x, st.y) {
        let (cx, cy) = (x as i32 + 80, y as i32 + 20);
        if monitors().iter().any(|m| cx > m.x && cx < m.x + m.w && cy >= m.y && cy < m.y + m.h) {
            viewport = viewport.with_position([x, y]);
        }
    }
    let options = eframe::NativeOptions { viewport, vsync: true, ..Default::default() };
    let r = eframe::run_native(
        "AuraWin",
        options,
        Box::new(|cc| {
            theme::install(&cc.egui_ctx);
            Ok(Box::new(App::new(&cc.egui_ctx)))
        }),
    );
    if let Err(e) = r {
        crate::render::log(&format!("settings window: {e}"));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Light,
    Colour,
    Shape,
    General,
}

const PAGES: [(Page, &str); 4] = [(Page::Light, "Light"), (Page::Colour, "Colour"), (Page::Shape, "Shape & notch"), (Page::General, "General")];

struct App {
    settings: Settings,
    page: Page,
    selected: String,
    monitors: Vec<Monitor>,
    last_scan: Instant,
    copied_at: Option<Instant>,
    ui: UiState,
    ui_saved: UiState,
    last_saved: Instant,
    dirty_since: Option<Instant>,
    light: Light,
    media: crate::media::Shared,
    pictures: HashMap<String, egui::TextureHandle>,
    logo: egui::TextureHandle,
    accent: [f32; 3],
}

impl App {
    fn new(ctx: &egui::Context) -> App {
        let monitors = monitors();
        let ui = load_ui_state();
        let selected = if monitors.iter().any(|m| m.name == ui.selected) {
            ui.selected.clone()
        } else {
            monitors.first().map(|m| m.name.clone()).unwrap_or_default()
        };
        // the miniature moves to what is playing, or to a made-up beat when nothing is
        let audio = crate::audio::Capture::start();
        let mut heard = Instant::now() - Duration::from_secs(60);
        let source = move |t: f64| {
            let s = audio.snapshot();
            if s.level > 0.01 {
                heard = Instant::now();
            }
            if heard.elapsed().as_secs_f32() < 2.0 {
                s
            } else {
                light::demo(t)
            }
        };
        let repaint = ctx.clone();
        let light = Light::start(None, 60.0, source, move || repaint.request_repaint());
        App {
            settings: config::load(),
            page: PAGES.get(ui.page as usize).map(|p| p.0).unwrap_or(Page::Light),
            selected,
            monitors,
            last_scan: Instant::now(),
            copied_at: None,
            ui_saved: ui.clone(),
            ui,
            last_saved: Instant::now(),
            dirty_since: None,
            light,
            media: crate::media::start(),
            pictures: HashMap::new(),
            logo: theme::logo(ctx),
            accent: [140.0, 200.0, 255.0],
        }
    }

    fn profile(&mut self) -> &mut Profile {
        let key = self.selected.clone();
        self.settings.profile_mut(&key)
    }
}

/// Rows of settings on one card, all with the same columns.
struct Rows<'a> {
    ui: &'a mut Ui,
    accent: Color32,
    first: bool,
}

const PAD: f32 = 18.0;

impl Rows<'_> {
    fn row(&mut self, h: f32) -> Rect {
        let (r, _) = self.ui.allocate_exact_size(vec2(self.ui.available_width(), h), Sense::hover());
        if !self.first {
            self.ui.painter().hline((r.left() + PAD)..=(r.right() - PAD), r.top(), Stroke::new(1.0_f32, HAIR));
        }
        self.first = false;
        Rect::from_min_max(pos2(r.left() + PAD, r.top()), pos2(r.right() - PAD, r.bottom()))
    }

    /// Label (and what it does) on the left; returns the row's right part.
    fn labelled(&mut self, label: &str, hint: &str) -> Rect {
        let r = self.row(if hint.is_empty() { 44.0 } else { 58.0 });
        let y = r.center().y;
        if hint.is_empty() {
            theme::text(self.ui, pos2(r.left(), y), Align2::LEFT_CENTER, label, theme::body(14.0), TEXT);
        } else {
            theme::text(self.ui, pos2(r.left(), y - 9.0), Align2::LEFT_CENTER, label, theme::body(14.0), TEXT);
            theme::text(self.ui, pos2(r.left(), y + 10.0), Align2::LEFT_CENTER, hint, theme::body(12.0), FAINT);
        }
        r
    }

    fn slider(&mut self, label: &str, hint: &str, v: &mut f64, (min, max, step): (f64, f64, f64), reset: f64, fmt: impl Fn(f64) -> String) {
        let r = self.labelled(label, hint);
        let track = Rect::from_min_max(pos2(r.left() + r.width() * 0.46, r.center().y - 14.0), pos2(r.right() - 62.0, r.center().y + 14.0));
        theme::slider(self.ui, track, label, v, min, max, step, Some(reset), self.accent);
        theme::text(self.ui, pos2(r.right(), r.center().y), Align2::RIGHT_CENTER, &fmt(*v), theme::semi(13.0), SOFT);
    }

    fn percent(&mut self, label: &str, hint: &str, v: &mut f64, max: f64, reset: f64) {
        self.slider(label, hint, v, (0.0, max, 0.01), reset, |v| format!("{:.0}%", v * 100.0));
    }

    fn pixels(&mut self, label: &str, hint: &str, v: &mut f64, min: f64, max: f64, reset: f64) {
        self.slider(label, hint, v, (min, max, 1.0), reset, |v| format!("{v:.0} px"));
    }

    fn toggle(&mut self, label: &str, hint: &str, on: &mut bool) {
        let r = self.labelled(label, hint);
        let s = Rect::from_min_size(pos2(r.right() - 42.0, r.center().y - 12.0), vec2(42.0, 24.0));
        let id = self.ui.id().with(label);
        theme::switch(self.ui, s, id, on, self.accent);
    }

    fn choice<T: PartialEq + Copy>(&mut self, id: &str, v: &mut T, options: &[(T, &str)], note: &str) {
        let r = self.row(if note.is_empty() { 60.0 } else { 86.0 });
        let bar = Rect::from_min_size(pos2(r.left(), r.top() + 12.0), vec2(r.width(), 36.0));
        theme::segments(self.ui, bar, id, v, options, self.accent);
        if !note.is_empty() {
            theme::text(self.ui, pos2(r.left() + 1.0, bar.bottom() + 17.0), Align2::LEFT_CENTER, note, theme::body(12.0), FAINT);
        }
    }

    fn colour(&mut self, label: &str, hex: &mut String) {
        let r = self.labelled(label, "");
        let mut rgb = config::parse_hex(hex);
        let at = Rect::from_min_size(pos2(r.right() - 48.0, r.center().y - 13.0), vec2(48.0, 26.0));
        let mut ui = self.ui.new_child(egui::UiBuilder::new().max_rect(at).id_salt(label));
        ui.spacing_mut().interact_size = at.size();
        if ui.color_edit_button_srgb(&mut rgb).changed() {
            *hex = config::to_hex(rgb);
        }
        theme::text(self.ui, pos2(at.left() - 12.0, r.center().y), Align2::RIGHT_CENTER, &config::to_hex(rgb), theme::semi(13.0), SOFT);
    }
}

fn section(ui: &mut Ui, title: &str, accent: Color32, add: impl FnOnce(&mut Rows)) {
    if !title.is_empty() {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
        theme::text(ui, pos2(r.left() + 2.0, r.bottom() - 9.0), Align2::LEFT_BOTTOM, title, theme::head(14.0), TEXT);
    }
    egui::Frame::none().fill(CARD).rounding(egui::Rounding::same(14.0)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let mut rows = Rows { ui, accent, first: true };
        add(&mut rows);
    });
    ui.add_space(8.0);
}

impl eframe::App for App {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        config::save(&self.settings);
        save_ui_state(&self.ui);
        self.light.0.lock().unwrap().stop = true;
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let before = self.settings.clone();
        if self.last_scan.elapsed().as_secs() >= 2 {
            self.last_scan = Instant::now();
            self.monitors = monitors();
        }
        if !self.monitors.iter().any(|m| m.name == self.selected) {
            self.selected = self.monitors.first().map(|m| m.name.clone()).unwrap_or_default();
        }
        // controls take their colour from the light of the display being edited, and glide to it
        let album = self.media.lock().unwrap().palette;
        let p = self.settings.profile(&self.selected);
        let main = crate::visual::target_palette(p.color_mode, album.unwrap_or(crate::visual::FALLBACK_PALETTE), 4, config::parse_hex(&p.single_color_hex))[0];
        let goal = theme::accent([main[0] as u8, main[1] as u8, main[2] as u8]);
        let k = 1.0 - (-ctx.input(|i| i.stable_dt).min(0.1) * 5.0).exp();
        for (a, g) in self.accent.iter_mut().zip([goal.r(), goal.g(), goal.b()]) {
            *a += (g as f32 - *a) * k;
        }
        let accent = Color32::from_rgb(self.accent[0] as u8, self.accent[1] as u8, self.accent[2] as u8);

        egui::SidePanel::left("nav").exact_width(196.0).resizable(false).show_separator_line(false).frame(egui::Frame::none().fill(SIDE)).show(ctx, |ui| {
            self.sidebar(ui, accent)
        });
        egui::CentralPanel::default().frame(egui::Frame::none().fill(theme::BG)).show(ctx, |ui| {
            let full = ui.max_rect();
            let top = Rect::from_min_size(full.min, vec2(full.width(), 246.0));
            self.displays(ui, top, accent, album);
            let rest = Rect::from_min_max(pos2(full.left(), top.bottom()), full.max);
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rest), |ui| {
                egui::ScrollArea::vertical().id_salt(self.page as u8).auto_shrink([false, false]).show(ui, |ui| {
                    egui::Frame::none().inner_margin(egui::Margin { left: 28.0, right: 28.0, top: 10.0, bottom: 20.0 }).show(ui, |ui| match self.page {
                        Page::Light => self.page_light(ui, accent),
                        Page::Colour => self.page_colour(ui, accent),
                        Page::Shape => self.page_shape(ui, accent),
                        Page::General => self.page_general(ui, accent),
                    });
                });
            });
            // rows fade out under the display strip instead of being cut
            let mut m = egui::Mesh::default();
            for (y, c) in [(rest.top(), theme::BG), (rest.top() + 14.0, Color32::TRANSPARENT)] {
                m.colored_vertex(pos2(rest.left(), y), c);
                m.colored_vertex(pos2(rest.right() - 10.0, y), c);
            }
            m.add_triangle(0, 1, 2);
            m.add_triangle(1, 3, 2);
            ui.painter().add(egui::Shape::mesh(m));
        });

        // save a moment after the last change (not on every frame of a drag), and at once when the mouse is released
        if self.settings != before {
            self.dirty_since.get_or_insert_with(Instant::now);
        }
        let pointer_down = ctx.input(|i| i.pointer.any_down());
        if let Some(t) = self.dirty_since {
            if !pointer_down || t.elapsed().as_millis() > 250 {
                config::save(&self.settings);
                self.dirty_since = None;
            }
        }
        // remember where you left off
        let (minimized, inner, outer) = ctx.input(|i| (i.viewport().minimized.unwrap_or(false), i.viewport().inner_rect, i.viewport().outer_rect));
        self.light.0.lock().unwrap().paused = minimized;
        self.ui.page = PAGES.iter().position(|p| p.0 == self.page).unwrap_or(0) as u8;
        self.ui.selected = self.selected.clone();
        if !minimized {
            if let Some(r) = inner {
                (self.ui.w, self.ui.h) = (r.width(), r.height());
            }
            if let Some(r) = outer {
                (self.ui.x, self.ui.y) = (Some(r.min.x), Some(r.min.y));
            }
        }
        if self.ui != self.ui_saved && self.last_saved.elapsed().as_millis() > 400 && !pointer_down {
            save_ui_state(&self.ui);
            self.ui_saved = self.ui.clone();
            self.last_saved = Instant::now();
        }
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

impl App {
    fn sidebar(&mut self, ui: &mut Ui, accent: Color32) {
        let full = ui.max_rect();
        let mark = Rect::from_min_size(full.min + vec2(20.0, 22.0), vec2(34.0, 34.0));
        ui.painter().image(self.logo.id(), mark, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        theme::text(ui, pos2(mark.right() + 11.0, mark.center().y + 1.0), Align2::LEFT_CENTER, "AuraWin", theme::head(19.0), TEXT);
        let mut y = full.top() + 84.0;
        for (page, name) in PAGES {
            let r = Rect::from_min_size(pos2(full.left() + 12.0, y), vec2(full.width() - 24.0, 38.0));
            let resp = ui.interact(r, ui.id().with(name), Sense::click());
            let on = self.page == page;
            let t = ui.ctx().animate_bool_with_time(resp.id, on, 0.14);
            let base = if resp.hovered() { Color32::from_rgb(20, 22, 28) } else { SIDE };
            ui.painter().rect_filled(r, egui::Rounding::same(10.0), theme::mix(base, Color32::from_rgb(29, 32, 40), t));
            icon(ui, page, pos2(r.left() + 20.0, r.center().y), theme::mix(FAINT, accent, t));
            let font = if on { theme::semi(14.0) } else { theme::body(14.0) };
            theme::text(ui, pos2(r.left() + 40.0, r.center().y), Align2::LEFT_CENTER, name, font, theme::mix(SOFT, TEXT, t));
            resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, name));
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                self.page = page;
            }
            y += 42.0;
        }
        theme::text(ui, pos2(full.left() + 22.0, full.bottom() - 22.0), Align2::LEFT_BOTTOM, concat!("Version ", env!("CARGO_PKG_VERSION")), theme::body(12.0), FAINT);
    }

    /// The strip at the top: every display in its place with its light running, and what can be done to the picked one.
    fn displays(&mut self, ui: &mut Ui, area: Rect, accent: Color32, album: Option<[[u8; 3]; 4]>) {
        let area = Rect::from_min_max(area.min + vec2(28.0, 24.0), area.max - vec2(28.0, 12.0));
        let info_w = 204.0;
        let map = Rect::from_min_max(area.min, pos2(area.right() - info_w - 24.0, area.bottom()));
        let ms = self.monitors.clone();
        if ms.is_empty() {
            theme::text(ui, map.center(), Align2::CENTER_CENTER, "No display found", theme::body(14.0), SOFT);
            return;
        }
        let x0 = ms.iter().map(|m| m.x).min().unwrap() as f32;
        let y0 = ms.iter().map(|m| m.y).min().unwrap() as f32;
        let x1 = ms.iter().map(|m| m.x + m.w).max().unwrap() as f32;
        let y1 = ms.iter().map(|m| m.y + m.h).max().unwrap() as f32;
        let s = (map.width() / (x1 - x0)).min(map.height() / (y1 - y0));
        let off = vec2(0.0, (map.height() - (y1 - y0) * s) / 2.0);
        let ppp = ui.ctx().pixels_per_point();
        let gap = if ms.len() > 1 { 4.0 } else { 0.0 };
        let mut tiles = Vec::new();
        let mut pick = None;
        for (i, m) in ms.iter().enumerate() {
            let r = Rect::from_min_size(map.min + off + vec2((m.x as f32 - x0) * s, (m.y as f32 - y0) * s), vec2(m.w as f32 * s, m.h as f32 * s)).shrink(gap);
            let picked = m.name == self.selected;
            let profile = self.settings.profile(&m.name);
            let resp = ui.interact(r, ui.id().with(("display", i)), Sense::click());
            screen(ui, r);
            if profile.enabled {
                if let Some(t) = self.pictures.get(&m.name) {
                    ui.painter().image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
            }
            pill(ui, r, s, &profile);
            let number = config::display_number(&m.name, i).to_string();
            if ms.len() > 1 {
                theme::text(ui, r.center(), Align2::CENTER_CENTER, &number, theme::head((r.height() * 0.24).clamp(14.0, 40.0)), if picked { TEXT } else { FAINT });
            }
            if !profile.enabled {
                theme::text(ui, r.center() + vec2(0.0, if ms.len() > 1 { r.height() * 0.24 } else { 0.0 }), Align2::CENTER_CENTER, "Light off", theme::body(12.0), FAINT);
            }
            let line = if picked && ms.len() > 1 { Stroke::new(2.0_f32, accent) } else { Stroke::new(1.0_f32, Color32::from_rgb(48, 52, 64)) };
            ui.painter().rect_stroke(r.expand(if ms.len() > 1 { 3.0 } else { 0.5 }), egui::Rounding::same(if ms.len() > 1 { 5.0 } else { 2.0 }), line);
            if resp.hovered() && ms.len() > 1 {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                pick = Some(m.name.clone());
            }
            // drawn a little larger than shown, so the line keeps its true softness
            let k = (840.0 / (r.width() * ppp)).clamp(1.0, 2.0);
            let (w, h) = ((r.width() * ppp * k) as u32 / 8 * 8, (r.height() * ppp * k) as u32 / 8 * 8);
            if profile.enabled && w > 16 && h > 16 {
                let mut profile = profile.clone();
                // a real display is far bigger than its picture: thin the line, or it would look several times too thick
                profile.halo_thickness *= 0.62;
                profile.halo_haze *= 0.75;
                tiles.push(Tile { id: m.name.clone(), w: w.min(1200), h: h.min(1200), real_w: m.w as f32, profile, length: None });
            }
        }
        if let Some(p) = pick {
            self.selected = p;
        }
        {
            let mut st = self.light.0.lock().unwrap();
            st.tiles = tiles;
            st.album = album;
            st.samples = self.settings.color_sample_count;
            for (id, f) in st.frames.drain() {
                let img = egui::ColorImage::from_rgba_premultiplied([f.w, f.h], &f.rgba);
                match self.pictures.get_mut(&id) {
                    Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                    None => {
                        self.pictures.insert(id.clone(), ui.ctx().load_texture(id, img, egui::TextureOptions::LINEAR));
                    }
                }
            }
        }

        // right side
        let i = ms.iter().position(|m| m.name == self.selected).unwrap_or(0);
        let m = &ms[i];
        let x = (map.left() + (x1 - x0) * s + 28.0).min(area.right() - info_w);
        theme::text(ui, pos2(x, area.top() + 2.0), Align2::LEFT_TOP, &format!("Display {}", config::display_number(&m.name, i)), theme::head(20.0), TEXT);
        let main = if m.x == 0 && m.y == 0 { ", main" } else { "" };
        theme::text(ui, pos2(x, area.top() + 32.0), Align2::LEFT_TOP, &format!("{} × {}{main}", m.w, m.h), theme::body(13.0), SOFT);
        let mut on = self.settings.profile(&m.name).enabled;
        let sw = Rect::from_min_size(pos2(x, area.top() + 66.0), vec2(42.0, 24.0));
        let id = ui.id().with("enabled");
        if theme::switch(ui, sw, id, &mut on, accent) {
            self.profile().enabled = on;
        }
        theme::text(ui, pos2(sw.right() + 11.0, sw.center().y), Align2::LEFT_CENTER, if on { "Light on" } else { "Light off" }, theme::body(14.0), TEXT);
        let many = ms.len() > 1;
        let bw = if many { (info_w - 8.0) * 0.36 } else { 130.0 };
        let y = area.bottom() - 34.0;
        let reset = Rect::from_min_size(pos2(x, y), vec2(bw, 34.0));
        if theme::button(ui, reset, if many { "Reset" } else { "Reset look" }, Kind::Quiet, accent, 13.0) {
            let enabled = self.profile().enabled;
            *self.profile() = Profile { enabled, ..Profile::default() };
        }
        if many {
            let copied = self.copied_at.map(|t| t.elapsed().as_millis() < 1600).unwrap_or(false);
            let r = Rect::from_min_max(pos2(reset.right() + 8.0, y), pos2(x + info_w, y + 34.0));
            if theme::button(ui, r, if copied { "Copied ✓" } else { "Copy to all" }, Kind::Quiet, accent, 13.0) {
                let source = self.profile().clone();
                let names: Vec<String> = ms.iter().map(|m| m.name.clone()).filter(|n| *n != self.selected).collect();
                for n in names {
                    self.settings.profile_mut(&n).copy_look_from(&source);
                }
                self.settings.template.copy_look_from(&source);
                self.copied_at = Some(Instant::now());
            }
        }
    }

    fn page_light(&mut self, ui: &mut Ui, accent: Color32) {
        let d = Profile::default();
        let p = self.profile();
        section(ui, "", accent, |r| {
            let note = if p.halo_mode == HaloMode::Ring { "Runs all the way round: bass at the bottom, high notes at the top." } else { "One piece of light that travels, stretches and slows with the music." };
            r.choice("mode", &mut p.halo_mode, &[(HaloMode::OneStretch, "One stretch"), (HaloMode::Ring, "Full ring")], note);
            if p.halo_mode == HaloMode::OneStretch {
                r.percent("Longest stretch", "", &mut p.halo_length, 1.0, d.halo_length);
                r.percent("Pull back", "Slows and slips back a little when the music calms down", &mut p.halo_pull_back, 1.0, d.halo_pull_back);
            }
            r.toggle("Sparkles", "Small glints on top of the light", &mut p.halo_shimmer);
        });
        section(ui, "Line", accent, |r| {
            r.slider("Thickness", "", &mut p.halo_thickness, (1.5, 16.0, 0.5), d.halo_thickness, |v| format!("{v:.1} px"));
            r.percent("Soft edge", "", &mut p.halo_roundness, 1.0, d.halo_roundness);
            r.percent("Haze", "How far the light spreads into the screen", &mut p.halo_haze, 1.0, d.halo_haze);
            r.percent("Glow", "", &mut p.glow, 1.0, d.glow);
            r.percent("Lowest brightness", "What stays lit in the quiet parts", &mut p.halo_idle, 0.9, d.halo_idle);
        });
        section(ui, "Movement", accent, |r| {
            r.percent("Reaction to the music", "", &mut p.reactivity, 1.0, d.reactivity);
            r.percent("Wave height", "", &mut p.halo_bumps, 1.0, d.halo_bumps);
            r.percent("Speed", "", &mut p.halo_speed, 1.0, d.halo_speed);
            r.percent("Beat punch", "How hard each beat hits", &mut p.halo_beat_punch, 1.0, d.halo_beat_punch);
            r.percent("Beat sensitivity", "", &mut p.bass_sensitivity, 1.0, d.bass_sensitivity);
            r.percent("Vocals", "", &mut p.vocal_sensitivity, 1.0, d.vocal_sensitivity);
        });
    }

    fn page_colour(&mut self, ui: &mut Ui, accent: Color32) {
        let d = Profile::default();
        let p = self.profile();
        section(ui, "", accent, |r| {
            use ColorMode::*;
            let note = match p.color_mode {
                AlbumArtGradient => "Several colours from the cover of the song that is playing.",
                AlbumArtSolid => "The strongest colour of the cover.",
                Rainbow => "Every colour, whatever is playing.",
                SingleColor => "One colour that you choose.",
            };
            r.choice("colour", &mut p.color_mode, &[(AlbumArtGradient, "Album colours"), (AlbumArtSolid, "Main colour"), (Rainbow, "Rainbow"), (SingleColor, "My colour")], note);
            if p.color_mode == SingleColor {
                r.colour("Colour", &mut p.single_color_hex);
            }
            r.percent("Colour strength", "", &mut p.saturation, 2.5, d.saturation);
        });
        section(ui, "Bass", accent, |r| {
            r.toggle("Flash on bass", "Turns towards another colour on every bass hit", &mut p.bass_flash_on);
            if p.bass_flash_on {
                r.colour("Flash colour", &mut p.bass_flash_hex);
                r.percent("Flash strength", "", &mut p.bass_flash_strength, 1.0, d.bass_flash_strength);
            }
        });
        if self.settings.profile(&self.selected).color_mode == ColorMode::AlbumArtGradient {
            let s = &mut self.settings;
            section(ui, "Every display", accent, |r| {
                r.choice("samples", &mut s.color_sample_count, &[(3, "3 album colours"), (4, "4 album colours")], "");
            });
        }
    }

    fn page_shape(&mut self, ui: &mut Ui, accent: Color32) {
        let d = Profile::default();
        let p = self.profile();
        section(ui, "", accent, |r| {
            r.slider("Rounded corners", "For rounded displays and tools like Rounder", &mut p.corner_radius, (0.0, 300.0, 1.0), 0.0, |v| if v < 0.5 { "Square".into() } else { format!("{v:.0} px") });
            r.pixels("Distance from the edge", "", &mut p.edge_inset, 0.0, 120.0, 0.0);
        });
        section(ui, "Notch or pill at the top", accent, |r| {
            use NotchMode::*;
            let note = match p.notch_mode {
                Off => "The light runs straight along the top.",
                Auto => "Finds the pill of an app like Fenn and follows it as it changes size.",
                Manual => "A shape of your own in the middle of the top edge. It never moves.",
            };
            r.choice("notch", &mut p.notch_mode, &[(Off, "None"), (Auto, "Find it"), (Manual, "Fixed shape")], note);
            if p.notch_mode == Manual {
                r.pixels("Width", "", &mut p.notch_width, 40.0, 900.0, d.notch_width);
                r.pixels("Height", "", &mut p.notch_height, 0.0, 200.0, d.notch_height);
                r.pixels("Distance from the top", "0 is a notch, more is a floating pill", &mut p.notch_top, 0.0, 100.0, d.notch_top);
            }
            if p.notch_mode == Auto {
                r.toggle("Go behind it", "The light passes behind the pill instead of round it", &mut p.notch_behind);
            }
            if p.notch_mode == Manual || (p.notch_mode == Auto && !p.notch_behind) {
                r.pixels("Roundness", "", &mut p.notch_radius, 0.0, 80.0, d.notch_radius);
                r.pixels("Space around it", "", &mut p.notch_gap, 0.0, 40.0, d.notch_gap);
            }
            if p.notch_mode == Auto {
                let row = r.labelled("App name", "Leave empty for Fenn");
                let at = Rect::from_min_size(pos2(row.right() - 200.0, row.center().y - 16.0), vec2(200.0, 32.0));
                r.ui.new_child(egui::UiBuilder::new().max_rect(at)).put(at, egui::TextEdit::singleline(&mut p.notch_app_name).hint_text("Fenn").font(theme::body(14.0)).margin(egui::Margin::symmetric(10.0, 7.0)).vertical_align(egui::Align::Center));
            }
        });
    }

    fn page_general(&mut self, ui: &mut Ui, accent: Color32) {
        let s = &mut self.settings;
        section(ui, "When to show the light", accent, |r| {
            r.choice("when", &mut s.display_mode, &[(DisplayMode::OnlyWhilePlaying, "While music plays"), (DisplayMode::Always, "Whenever there is sound")], "");
            r.toggle("Start with Windows", "", &mut s.launch_at_login);
            r.toggle("Show in recordings and screen sharing", "", &mut s.show_in_capture);
        });
        section(ui, "Performance", accent, |r| {
            use PerformanceMode::*;
            let note = match s.performance {
                Smooth | Balanced => "Uses the frame rate below.",
                Saver => "Never more than 30 frames a second.",
            };
            r.choice("perf", &mut s.performance, &[(Balanced, "Normal"), (Saver, "Saver")], note);
            let mut fps = s.frame_rate as f64;
            let hint = if s.frame_rate > 60 { "Above 60 uses noticeably more of the graphics card" } else { "" };
            r.slider("Frame rate", hint, &mut fps, (10.0, 240.0, 1.0), 60.0, |v| format!("{v:.0} fps"));
            s.frame_rate = fps.round() as i32;
            r.toggle("Use the faster graphics card", "If there are two. Restart AuraWin after changing it", &mut s.prefer_high_performance_gpu);
        });
        theme::text(ui, ui.cursor().min + vec2(2.0, 8.0), Align2::LEFT_TOP, "These apply to every display.", theme::body(12.0), FAINT);
    }
}

/// Where the notch or pill is, in the miniature.
fn pill(ui: &Ui, r: Rect, s: f32, p: &Profile) {
    let (w, top, h, round) = match p.notch_mode {
        NotchMode::Off => return,
        NotchMode::Auto => (330.0, 8.0, 38.0, 19.0),
        NotchMode::Manual => (p.notch_width as f32, p.notch_top as f32, p.notch_height as f32, p.notch_radius as f32),
    };
    let at = Rect::from_min_size(pos2(r.center().x - w * s / 2.0, r.top() + top * s), vec2(w * s, h * s));
    let k = round.min(h / 2.0) * s;
    let corners = if top < 0.5 { egui::Rounding { nw: 0.0, ne: 0.0, sw: k, se: k } } else { egui::Rounding::same(k) };
    ui.painter().rect(at, corners, Color32::from_rgb(30, 33, 42), Stroke::NONE);
}

/// An empty desktop for the miniature.
fn screen(ui: &Ui, r: Rect) {
    let mut m = egui::Mesh::default();
        for (y, c) in [(r.top(), Color32::from_rgb(16, 18, 25)), (r.bottom(), Color32::from_rgb(6, 7, 10))] {
        m.colored_vertex(pos2(r.left(), y), c);
        m.colored_vertex(pos2(r.right(), y), c);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(1, 3, 2);
    ui.painter().add(egui::Shape::mesh(m));
}

fn icon(ui: &Ui, page: Page, c: egui::Pos2, col: Color32) {
    let p = ui.painter();
    let st = Stroke::new(1.6_f32, col);
    match page {
        Page::Light => {
            p.rect_stroke(Rect::from_center_size(c, vec2(16.0, 12.0)), egui::Rounding::same(3.0), st);
            p.line_segment([c + vec2(-4.0, 9.0), c + vec2(4.0, 9.0)], st);
        }
        Page::Colour => {
            for (d, a) in [(vec2(0.0, -3.5), 0.95), (vec2(-3.6, 2.8), 0.6), (vec2(3.6, 2.8), 0.6)] {
                p.circle(c + d, 4.8, col.gamma_multiply(0.18), Stroke::new(1.4_f32, col.gamma_multiply(a)));
            }
        }
        Page::Shape => {
            p.rect_stroke(Rect::from_center_size(c, vec2(16.0, 14.0)), egui::Rounding::same(3.0), st);
            p.rect_filled(Rect::from_center_size(c + vec2(0.0, -4.5), vec2(7.0, 4.0)), egui::Rounding::same(1.5), col);
        }
        Page::General => {
            for (dy, dx) in [(-5.0, 3.0), (0.0, -3.0), (5.0, 1.0)] {
                p.line_segment([c + vec2(-8.0, dy), c + vec2(8.0, dy)], st);
                p.circle_filled(c + vec2(dx, dy), 2.6, col);
            }
        }
    }
}
