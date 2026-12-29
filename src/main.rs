#![windows_subsystem = "windows"]
mod api;

use api::{Cmd, Instance, Torrent, Worker};
use eframe::egui::{self, pos2, vec2, Color32, RichText, Sense, Stroke};
use egui_extras::{Column, TableBuilder};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::mpsc;
use std::time::{Duration, Instant};

type Theme = BTreeMap<String, String>;
const THEME_URL: &str = "https://themebd.puls3.workers.dev/themes/all";
const FILTERS: [&str; 7] = ["All", "Downloading", "Uploading", "Stalled", "Paused", "Error", "Checking"];
const COLS: [(&str, f32); 11] = [
    ("Name", 340.0), ("Size", 75.0), ("Progress", 100.0), ("Status", 90.0), ("Seeds", 50.0),
    ("Peers", 50.0), ("Down", 85.0), ("Up", 85.0), ("ETA", 60.0), ("Uploaded", 80.0), ("Ratio", 50.0),
];

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Config {
    instances: Vec<Instance>,
    refresh_ms: u64,
    theme: String,
    colors: Theme,
}

impl Default for Config {
    fn default() -> Self {
        Self { instances: vec![], refresh_ms: 2000, theme: "Default".into(), colors: Theme::new() }
    }
}

fn config_path() -> std::path::PathBuf {
    let dir = std::env::var_os("APPDATA").map(std::path::PathBuf::from).unwrap_or_default();
    dir.join("qbit-viewer").join("config.json")
}

fn bytes(b: i64) -> String {
    let mut v = b.max(0) as f64;
    let mut i = 0;
    while v >= 1024.0 && i < 4 {
        v /= 1024.0;
        i += 1;
    }
    format!("{v:.*} {}", if i == 0 { 0 } else { 2 }, ["B", "KiB", "MiB", "GiB", "TiB"][i])
}

fn speed(b: i64) -> String {
    format!("{}/s", bytes(b))
}

fn eta(s: i64) -> String {
    match s {
        s if s <= 0 || s >= 8_640_000 => "∞".into(),
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86400 => format!("{}h {}m", s / 3600, s % 3600 / 60),
        s => format!("{}d", s / 86400),
    }
}

fn classify(s: &str) -> (&'static str, &'static str) {
    match s {
        "uploading" | "forcedUP" => ("Uploading", "Uploading"),
        "downloading" | "forcedDL" => ("Downloading", "Downloading"),
        "metaDL" => ("Downloading", "Metadata"),
        "stalledDL" => ("Downloading", "Stalled ↓"),
        "stalledUP" => ("Stalled", "Stalled ↑"),
        "queuedDL" | "queuedUP" => ("Queued", "Queued"),
        "pausedDL" | "pausedUP" | "stoppedDL" | "stoppedUP" => ("Paused", "Paused"),
        "error" => ("Error", "Error"),
        "missingFiles" => ("Error", "Missing"),
        s if s.starts_with("checking") => ("Checking", "Checking"),
        _ => ("Stalled", "Unknown"),
    }
}

fn color(t: &Theme, key: &str, fallback: &str) -> Color32 {
    let hex = t.get(key).map(String::as_str).unwrap_or(fallback);
    Color32::from_hex(hex).unwrap_or(Color32::GRAY)
}

#[derive(Clone, Copy)]
struct Pal { bg: Color32, side: Color32, card: Color32, line: Color32, hover: Color32, text: Color32, dim: Color32, accent: Color32, down: Color32, up: Color32, red: Color32 }

fn pal(t: &Theme) -> Pal {
    let c = |k: &str, f: &str| color(t, k, f);
    let text = c("text", "#f2f2f3");
    let bg = c("base", "#111113");
    Pal {
        bg, text,
        side: c("crust", "#161618"),
        card: c("mantle", "#1b1b1e"),
        line: c("surface0", "#26262b"),
        hover: c("surface1", "#33333a"),
        dim: mix(text, bg, 0.42),
        accent: c("blue", "#2563eb"),
        down: c("teal", "#5b9bff"),
        up: c("peach", "#3ecf8e"),
        red: c("red", "#f87171"),
    }
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 * (1.0 - t) + y as f32 * t) as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

fn apply_theme(ctx: &egui::Context, t: &Theme) {
    let p = pal(t);
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = vec2(8.0, 8.0);
    style.spacing.button_padding = vec2(10.0, 5.0);
    style.spacing.interact_size.y = 26.0;
    for (kind, size) in [(egui::TextStyle::Body, 13.0), (egui::TextStyle::Button, 13.0), (egui::TextStyle::Heading, 20.0), (egui::TextStyle::Small, 12.0)] {
        style.text_styles.insert(kind, egui::FontId::proportional(size));
    }
    let v = &mut style.visuals;
    *v = egui::Visuals::dark();
    v.panel_fill = p.bg;
    v.window_fill = p.card;
    v.faint_bg_color = mix(p.bg, p.card, 0.6);
    v.extreme_bg_color = p.side;
    v.override_text_color = Some(p.text);
    v.selection.bg_fill = mix(p.bg, p.accent, 0.28);
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.window_stroke = Stroke::new(1.0, p.line);
    v.window_rounding = 14.0.into();
    v.menu_rounding = 10.0.into();
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    for (w, fill) in [(&mut v.widgets.inactive, p.line), (&mut v.widgets.hovered, p.hover), (&mut v.widgets.active, p.hover), (&mut v.widgets.open, p.hover)] {
        w.weak_bg_fill = fill;
        w.bg_fill = fill;
        w.bg_stroke = Stroke::NONE;
        w.rounding = 6.0.into();
        w.expansion = 0.0;
    }
    ctx.set_style(style);
}

fn load_font(ctx: &egui::Context) {
    if let Ok(data) = std::fs::read("C:\\Windows\\Fonts\\segoeui.ttf") {
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("segoe".into(), egui::FontData::from_owned(data));
        fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "segoe".into());
        ctx.set_fonts(fonts);
    }
}

fn card(p: Pal) -> egui::Frame {
    egui::Frame::none().fill(p.card).stroke(Stroke::new(1.0, p.line)).rounding(8.0).inner_margin(14.0)
}

fn primary(p: Pal, text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(Color32::WHITE).strong()).fill(p.accent)
}

fn item(ui: &mut egui::Ui, p: Pal, on: bool, label: &str, count: Option<String>, dot: Option<Color32>) -> bool {
    let (r, res) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
    if on {
        ui.painter().rect(r.shrink(0.5), 6.0, p.line, Stroke::new(1.0, p.hover));
    } else if res.hovered() {
        ui.painter().rect_filled(r, 6.0, p.card);
    }
    let font = egui::FontId::proportional(13.0);
    let mut x = r.left() + 9.0;
    if let Some(c) = dot {
        ui.painter().circle_filled(pos2(x + 3.0, r.center().y), 3.5, c);
        x += 15.0;
    }
    let mut end = r.right() - 9.0;
    if let Some(n) = count {
        end = ui.painter().text(pos2(end, r.center().y), egui::Align2::RIGHT_CENTER, n, egui::FontId::proportional(11.5), p.dim).left() - 6.0;
    }
    let clip = egui::Rect::from_min_max(r.min, pos2(end, r.bottom()));
    ui.painter().with_clip_rect(clip).text(pos2(x, r.center().y), egui::Align2::LEFT_CENTER, label, font, p.text);
    res.clicked()
}

fn section(ui: &mut egui::Ui, p: Pal, title: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(title).size(11.5).color(p.dim));
}

fn bar(p: Pal) -> egui::Frame {
    egui::Frame::none().fill(p.side).inner_margin(egui::Margin::symmetric(10.0, 6.0))
}

fn numeric(col: usize) -> bool {
    col == 1 || col >= 4
}

fn aligned(ui: &mut egui::Ui, right: bool, add: impl FnOnce(&mut egui::Ui)) {
    let layout = if right { egui::Layout::right_to_left(egui::Align::Center) } else { egui::Layout::left_to_right(egui::Align::Center) };
    ui.with_layout(layout, |ui| {
        ui.add_space(8.0);
        add(ui);
    });
}

fn rate(b: i64) -> String {
    if b > 0 { speed(b) } else { String::new() }
}

fn state_color(p: Pal, state: &str) -> Color32 {
    match classify(state).1 {
        "Downloading" | "Metadata" => p.down,
        "Uploading" => p.up,
        "Error" | "Missing" => p.red,
        "Checking" => p.accent,
        _ => p.dim,
    }
}

fn progress(ui: &mut egui::Ui, p: Pal, value: f32, fill: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2((ui.available_width() - 8.0).max(0.0), 20.0), Sense::hover());
    let bar = egui::Rect::from_min_max(pos2(r.left(), r.center().y - 2.0), pos2((r.right() - 42.0).max(r.left()), r.center().y + 2.0));
    ui.painter().rect_filled(bar, 3.0, p.line);
    let mut done = bar;
    done.set_width(bar.width() * value.clamp(0.0, 1.0));
    ui.painter().rect_filled(done, 3.0, fill);
    ui.painter().text(r.right_center(), egui::Align2::RIGHT_CENTER, format!("{:.0}%", value * 100.0), egui::FontId::proportional(12.0), p.dim);
}

/// Live throughput: download and upload share one scale.
fn graph(ui: &mut egui::Ui, p: Pal, hist: &VecDeque<(f32, f32)>, height: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let max = hist.iter().fold(1024.0_f32, |m, h| m.max(h.0).max(h.1)) * 1.15;
    for i in 0..4 {
        ui.painter().hline(r.x_range(), r.top() + height * i as f32 / 3.0, Stroke::new(1.0, p.line));
    }
    let step = r.width() / (HISTORY - 1) as f32;
    let start = HISTORY - hist.len();
    for (up, col) in [(false, p.down), (true, p.up)] {
        let pts: Vec<_> = hist.iter().enumerate().map(|(i, h)| {
            let v = if up { h.1 } else { h.0 };
            pos2(r.left() + (start + i) as f32 * step, r.bottom() - v / max * height)
        }).collect();
        for w in pts.windows(2) {
            let quad = vec![w[0], w[1], pos2(w[1].x, r.bottom()), pos2(w[0].x, r.bottom())];
            ui.painter().add(egui::Shape::convex_polygon(quad, col.gamma_multiply(0.10), Stroke::NONE));
        }
        ui.painter().add(egui::Shape::line(pts, Stroke::new(2.0, col)));
    }
    ui.painter().text(r.left_top() + vec2(0.0, 3.0), egui::Align2::LEFT_TOP, speed((max / 1.15) as i64), egui::FontId::proportional(11.0), p.dim);
}

const HISTORY: usize = 90;

struct App {
    cfg: Config,
    workers: Vec<Worker>,
    current: Option<usize>,
    selected: HashSet<String>,
    search: String,
    filter: &'static str,
    category: String,
    tag: String,
    sort: (usize, bool),
    settings: bool,
    draft: Vec<Instance>,
    confirm: Option<Vec<String>>,
    delete_files: bool,
    limits: [String; 2],
    themes: BTreeMap<String, Theme>,
    theme_rx: Option<mpsc::Receiver<BTreeMap<String, Theme>>>,
    history: VecDeque<(f32, f32)>,
    sampled: Instant,
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        let cfg: Config = std::fs::read_to_string(config_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        load_font(&cc.egui_ctx);
        apply_theme(&cc.egui_ctx, &cfg.colors);
        let mut app = Self {
            settings: cfg.instances.is_empty(),
            draft: cfg.instances.clone(),
            cfg,
            workers: vec![],
            current: None,
            selected: HashSet::new(),
            search: String::new(),
            filter: "All",
            category: String::new(),
            tag: String::new(),
            sort: (usize::MAX, false),
            confirm: None,
            delete_files: false,
            limits: Default::default(),
            themes: BTreeMap::new(),
            theme_rx: None,
            history: VecDeque::new(),
            sampled: Instant::now(),
        };
        app.restart(&cc.egui_ctx);
        app
    }

    fn restart(&mut self, ctx: &egui::Context) {
        let every = Duration::from_millis(self.cfg.refresh_ms.max(500));
        self.workers = self.cfg.instances.iter().map(|i| {
            let c = ctx.clone();
            api::spawn(i.clone(), every, move || c.request_repaint())
        }).collect();
        self.current = None;
        self.selected.clear();
    }

    fn save(&self) {
        let p = config_path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(s) = serde_json::to_string_pretty(&self.cfg) {
            let _ = std::fs::write(p, s);
        }
    }

    fn send(&self, cmd: Cmd) {
        if let Some(w) = self.current.and_then(|i| self.workers.get(i)) {
            let _ = w.tx.send(cmd);
        }
    }

    fn open(&mut self, page: Option<usize>) {
        self.settings = false;
        if self.current != page {
            self.current = page;
            self.selected.clear();
            self.category.clear();
            self.tag.clear();
        }
    }

    fn sidebar(&mut self, ui: &mut egui::Ui, p: Pal) {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new("qBit Viewer").size(15.0).strong());
        ui.add_space(8.0);
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            if item(ui, p, self.settings, "Settings", None, None) && !self.settings {
                self.draft = self.cfg.instances.clone();
                self.settings = true;
            }
            ui.add_space(6.0);
            graph(ui, p, &self.history, 70.0);
            let (d, u) = self.history.back().copied().unwrap_or_default();
            ui.horizontal(|ui| {
                ui.colored_label(p.down, format!("↓ {}", speed(d as i64)));
                ui.colored_label(p.up, format!("↑ {}", speed(u as i64)));
            });
            ui.separator();
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.nav(ui, p));
            });
        });
    }

    fn nav(&mut self, ui: &mut egui::Ui, p: Pal) {
        if item(ui, p, !self.settings && self.current.is_none(), "Overview", None, None) {
            self.open(None);
        }
        section(ui, p, "Clients");
        let mut go = None;
        for (i, (inst, worker)) in self.cfg.instances.iter().zip(&self.workers).enumerate() {
            let s = worker.state.lock().unwrap().clone();
            let (count, dot) = if s.error.is_some() {
                ("offline".to_string(), p.red)
            } else if !s.loaded {
                ("…".to_string(), p.dim)
            } else {
                (s.torrents.len().to_string(), p.up)
            };
            if item(ui, p, !self.settings && self.current == Some(i), &inst.name, Some(count), Some(dot)) {
                go = Some(i);
            }
        }
        if let Some(i) = go {
            self.open(Some(i));
        }
        let Some(w) = self.current.filter(|_| !self.settings).and_then(|i| self.workers.get(i)) else { return };
        let snap = w.state.lock().unwrap().clone();

        section(ui, p, "Status");
        for f in FILTERS {
            let n = snap.torrents.values().filter(|t| f == "All" || classify(&t.state).0 == f).count();
            let dot = match f {
                "All" => p.text,
                "Downloading" => p.down,
                "Uploading" => p.up,
                "Error" => p.red,
                "Checking" => p.accent,
                _ => p.dim,
            };
            if item(ui, p, self.filter == f, f, Some(n.to_string()), Some(dot)) {
                self.filter = f;
            }
        }

        let mut cats = BTreeMap::<&str, usize>::new();
        let mut tags = BTreeMap::<&str, usize>::new();
        for t in snap.torrents.values() {
            if !t.category.is_empty() {
                *cats.entry(&t.category).or_default() += 1;
            }
            for tag in t.tags.split(',').map(str::trim).filter(|x| !x.is_empty()) {
                *tags.entry(tag).or_default() += 1;
            }
        }
        for (title, value, options) in [("Categories", &mut self.category, cats), ("Tags", &mut self.tag, tags)] {
            if options.is_empty() {
                continue;
            }
            section(ui, p, title);
            for (name, n) in options {
                let on = value.as_str() == name;
                if item(ui, p, on, name, Some(n.to_string()), None) {
                    *value = if on { String::new() } else { name.to_string() };
                }
            }
        }
    }

    fn dashboard(&mut self, ui: &mut egui::Ui, p: Pal) {
        let snaps: Vec<_> = self.workers.iter().map(|w| w.state.lock().unwrap().clone()).collect();
        let total = |f: fn(&api::Snapshot) -> i64| snaps.iter().map(|s| f(s)).sum::<i64>();
        ui.heading("Overview");
        if snaps.is_empty() {
            ui.label("No clients yet. Add one to see its torrents here.");
            if ui.add(primary(p, "Add client")).clicked() {
                self.settings = true;
            }
            return;
        }
        card(p).show(ui, |ui| {
            ui.horizontal(|ui| {
                for (label, value, col) in [("Download", total(|s| s.server_state.dl_info_speed), p.down), ("Upload", total(|s| s.server_state.up_info_speed), p.up)] {
                    ui.vertical(|ui| {
                        ui.set_width(220.0);
                        ui.label(RichText::new(label).color(col));
                        ui.label(RichText::new(speed(value)).size(34.0).strong());
                    });
                }
                ui.vertical(|ui| {
                    let count: usize = snaps.iter().map(|s| s.torrents.len()).sum();
                    ui.label(RichText::new(format!("{count} torrents")).size(18.0));
                    ui.label(RichText::new(format!("{} total size", bytes(total(|s| s.torrents.values().map(|t| t.size).sum())))).color(p.dim));
                });
            });
            graph(ui, p, &self.history, 150.0);
        });
        let mut go = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (i, (inst, s)) in self.cfg.instances.iter().zip(&snaps).enumerate() {
                let st = &s.server_state;
                card(p).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&inst.name).size(17.0).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Open").clicked() {
                                go = Some(i);
                            }
                        });
                    });
                    if let Some(e) = &s.error {
                        ui.colored_label(p.red, e);
                    } else if !s.loaded {
                        ui.colored_label(p.dim, "Connecting…");
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            let ratio = st.alltime_ul as f64 / st.alltime_dl.max(1) as f64;
                            for (label, value) in [("Down", speed(st.dl_info_speed)), ("Up", speed(st.up_info_speed)), ("Free space", bytes(st.free_space_on_disk)), ("Downloaded", bytes(st.alltime_dl)), ("Uploaded", bytes(st.alltime_ul)), ("Ratio", format!("{ratio:.2}"))] {
                                ui.vertical(|ui| {
                                    ui.set_width(105.0);
                                    ui.label(RichText::new(label).small().color(p.dim));
                                    ui.label(value);
                                });
                            }
                        });
                    }
                });
            }
        });
        if let Some(i) = go {
            self.open(Some(i));
        }
    }

    fn instance(&mut self, ui: &mut egui::Ui, p: Pal, idx: usize) {
        let snap = self.workers[idx].state.lock().unwrap().clone();
        let needle = self.search.to_lowercase();
        let mut rows: Vec<(&String, &Torrent)> = snap.torrents.iter().filter(|(_, t)| {
            (self.filter == "All" || classify(&t.state).0 == self.filter)
                && t.name.to_lowercase().contains(&needle)
                && (self.category.is_empty() || t.category == self.category)
                && (self.tag.is_empty() || t.tags.split(',').any(|x| x.trim() == self.tag))
        }).collect();
        let (col, asc) = self.sort;
        rows.sort_by(|(ha, a), (hb, b)| {
            let o = match col {
                0 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                1 => a.size.cmp(&b.size),
                2 => a.progress.total_cmp(&b.progress),
                3 => a.state.cmp(&b.state),
                4 => a.num_seeds.cmp(&b.num_seeds),
                5 => a.num_leechs.cmp(&b.num_leechs),
                6 => a.dlspeed.cmp(&b.dlspeed),
                7 => a.upspeed.cmp(&b.upspeed),
                8 => a.eta.cmp(&b.eta),
                9 => a.uploaded.cmp(&b.uploaded),
                10 => a.ratio.total_cmp(&b.ratio),
                _ => a.added_on.cmp(&b.added_on),
            };
            if asc { o } else { o.reverse() }.then_with(|| ha.cmp(hb))
        });

        let mut action: Option<&'static str> = None;
        let actions = [("Resume", "start"), ("Pause", "stop"), ("Reannounce", "reannounce"), ("Recheck", "recheck"), ("Delete", "delete")];
        egui::TopBottomPanel::top("tools").frame(bar(p)).show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!self.selected.is_empty(), |ui| {
                    for (label, a) in actions {
                        let text = if a == "delete" { RichText::new(label).color(p.red) } else { RichText::new(label) };
                        if ui.add(egui::Button::new(text).fill(Color32::TRANSPARENT)).clicked() {
                            action = Some(a);
                        }
                    }
                });
                if !self.selected.is_empty() {
                    ui.separator();
                    ui.colored_label(p.dim, format!("{} selected", self.selected.len()));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search torrents").desired_width(220.0));
                });
            });
            if let Some(e) = &snap.error {
                ui.colored_label(p.red, e);
            }
        });

        let st = &snap.server_state;
        egui::TopBottomPanel::bottom("status").frame(bar(p)).show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                for (i, (arrow, now, limit)) in [("↓", st.dl_info_speed, st.dl_rate_limit), ("↑", st.up_info_speed, st.up_rate_limit)].into_iter().enumerate() {
                    let cap = if limit > 0 { speed(limit) } else { "∞".into() };
                    ui.colored_label(if i == 0 { p.down } else { p.up }, format!("{arrow} {}", speed(now)));
                    ui.colored_label(p.dim, format!("limit {cap}"));
                    ui.add(egui::TextEdit::singleline(&mut self.limits[i]).hint_text("KiB/s").desired_width(60.0));
                    if ui.button("Set limit").clicked() {
                        let kib: i64 = self.limits[i].trim().parse().unwrap_or(0);
                        self.send(Cmd::Limit(i == 0, kib.max(0) * 1024));
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.colored_label(p.dim, format!("{} free", bytes(st.free_space_on_disk))));
            });
        });

        egui::ScrollArea::horizontal().show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            ui.visuals_mut().widgets.hovered.bg_fill = p.card;
            let mut table = TableBuilder::new(ui)
                .sense(egui::Sense::click())
                .min_scrolled_height(0.0)
                .max_scroll_height(f32::INFINITY)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
            for (_, w) in COLS {
                table = table.column(Column::initial(w).resizable(true).clip(true));
            }
            table.header(28.0, |mut header| {
                for (i, (name, _)) in COLS.iter().enumerate() {
                    header.col(|ui| {
                        let mark = if self.sort.0 != i { "" } else if self.sort.1 { " ⏶" } else { " ⏷" };
                        aligned(ui, numeric(i), |ui| {
                            if ui.add(egui::Button::new(RichText::new(format!("{name}{mark}")).color(p.dim)).frame(false)).clicked() {
                                self.sort = (i, self.sort.0 == i && !self.sort.1);
                            }
                        });
                    });
                }
            }).body(|body| {
                body.rows(28.0, rows.len(), |mut row| {
                    let (hash, t) = rows[row.index()];
                    row.set_selected(self.selected.contains(hash));
                    let cells = [
                        t.name.clone(), bytes(t.size), String::new(), classify(&t.state).1.into(),
                        t.num_seeds.to_string(), t.num_leechs.to_string(), rate(t.dlspeed),
                        rate(t.upspeed), eta(t.eta), bytes(t.uploaded), format!("{:.2}", t.ratio),
                    ];
                    for (i, text) in cells.into_iter().enumerate() {
                        row.col(|ui| {
                            if i == 2 {
                                ui.add_space(8.0);
                                progress(ui, p, t.progress as f32, state_color(p, &t.state));
                            } else {
                                let col = match i { 0 => p.text, 3 => state_color(p, &t.state), 6 if t.dlspeed > 0 => p.down, 7 if t.upspeed > 0 => p.up, _ => p.dim };
                                aligned(ui, numeric(i), |ui| {
                                    ui.add(egui::Label::new(RichText::new(text).color(col)).selectable(false).truncate());
                                });
                            }
                        });
                    }
                    let res = row.response();
                    if res.clicked() {
                        if res.ctx.input(|i| i.modifiers.ctrl) {
                            if !self.selected.remove(hash) {
                                self.selected.insert(hash.clone());
                            }
                        } else {
                            self.selected = HashSet::from([hash.clone()]);
                        }
                    }
                    if res.secondary_clicked() && !self.selected.contains(hash) {
                        self.selected = HashSet::from([hash.clone()]);
                    }
                    res.context_menu(|ui| {
                        for (label, a) in actions {
                            if ui.button(label).clicked() {
                                action = Some(a);
                                ui.close_menu();
                            }
                        }
                    });
                });
            });
        });

        let hashes: Vec<String> = self.selected.iter().cloned().collect();
        match action {
            Some("delete") => {
                self.delete_files = false;
                self.confirm = Some(hashes);
            }
            Some(a) => self.send(Cmd::Action(a, hashes)),
            None => {}
        }
    }

    fn settings_page(&mut self, ui: &mut egui::Ui, p: Pal) {
        let ctx = ui.ctx().clone();
        ui.heading("Settings");
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.set_max_width(560.0);
            let mut remove = None;
            for (i, inst) in self.draft.iter_mut().enumerate() {
                card(p).show(ui, |ui| {
                    egui::Grid::new(i).num_columns(2).spacing(vec2(16.0, 8.0)).show(ui, |ui| {
                        for (label, value, secret) in [("Name", &mut inst.name, false), ("URL", &mut inst.url, false), ("Username", &mut inst.user, false), ("Password", &mut inst.pass, true)] {
                            ui.colored_label(p.dim, label);
                            ui.add(egui::TextEdit::singleline(value).password(secret).desired_width(380.0).margin(vec2(10.0, 6.0)));
                            ui.end_row();
                        }
                    });
                    if ui.button(RichText::new("Remove client").color(p.red)).clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                self.draft.remove(i);
            }
            if ui.button("Add client").clicked() {
                self.draft.push(Instance { name: "qBittorrent".into(), url: "http://localhost:8080".into(), ..Default::default() });
            }
            card(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Slider::new(&mut self.cfg.refresh_ms, 500..=10000).text("Refresh (ms)"));
                let before = self.cfg.theme.clone();
                ui.horizontal(|ui| {
                    egui::ComboBox::from_label("Theme").selected_text(&before).show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.cfg.theme, "Default".into(), "Default");
                        for name in self.themes.keys() {
                            ui.selectable_value(&mut self.cfg.theme, name.clone(), name);
                        }
                    });
                    if ui.button("Load online themes").clicked() {
                        let (tx, rx) = mpsc::channel();
                        let c = ctx.clone();
                        std::thread::spawn(move || {
                            if let Some(t) = ureq::get(THEME_URL).call().ok().and_then(|r| r.into_json().ok()) {
                                let _ = tx.send(t);
                                c.request_repaint();
                            }
                        });
                        self.theme_rx = Some(rx);
                    }
                });
                if before != self.cfg.theme {
                    self.cfg.colors = self.themes.get(&self.cfg.theme).cloned().unwrap_or_default();
                    apply_theme(&ctx, &self.cfg.colors);
                    self.save();
                }
            });
            if ui.add(primary(p, "Save changes")).clicked() {
                self.cfg.instances = self.draft.clone();
                self.save();
                self.restart(&ctx);
                self.history.clear();
                self.settings = false;
            }
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if let Some(t) = self.theme_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.themes = t;
        }
        let every = Duration::from_millis(self.cfg.refresh_ms.max(500));
        if !self.workers.is_empty() && self.sampled.elapsed() >= every {
            let total = self.workers.iter().fold((0.0, 0.0), |a, w| {
                let s = w.state.lock().unwrap();
                (a.0 + s.server_state.dl_info_speed as f32, a.1 + s.server_state.up_info_speed as f32)
            });
            self.history.push_back(total);
            if self.history.len() > HISTORY {
                self.history.pop_front();
            }
            self.sampled = Instant::now();
        }
        ctx.request_repaint_after(every);
        let p = pal(&self.cfg.colors);
        egui::SidePanel::left("side").exact_width(214.0).resizable(false)
            .frame(egui::Frame::none().fill(p.side).inner_margin(10.0))
            .show(ctx, |ui| self.sidebar(ui, p));
        let pad = if self.current.is_some() && !self.settings { 0.0 } else { 20.0 };
        egui::CentralPanel::default().frame(egui::Frame::none().fill(p.bg).inner_margin(pad)).show(ctx, |ui| {
            ui.add_enabled_ui(self.confirm.is_none(), |ui| match self.current {
                _ if self.settings => self.settings_page(ui, p),
                Some(i) => self.instance(ui, p, i),
                None => self.dashboard(ui, p),
            });
        });
        if let Some(hashes) = self.confirm.clone() {
            egui::Window::new("Delete torrents").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label(format!("Delete {} torrent(s) from this client?", hashes.len()));
                ui.checkbox(&mut self.delete_files, "Also delete files");
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        self.confirm = None;
                    }
                    if ui.add(egui::Button::new(RichText::new("Delete").color(p.side).strong()).fill(p.red)).clicked() {
                        self.send(Cmd::Delete(hashes.clone(), self.delete_files));
                        self.selected.clear();
                        self.confirm = None;
                    }
                });
            });
        }
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1360.0, 800.0]).with_min_inner_size([900.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native("qBit Viewer", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
