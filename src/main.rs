#![windows_subsystem = "windows"]
mod api;

use api::{Cmd, Instance, Torrent, Worker};
use eframe::egui::{self, pos2, vec2, Color32, RichText, Sense, Stroke};
use egui_extras::{Column, TableBuilder};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::mpsc;
use std::time::{Duration, Instant};

type Theme = BTreeMap<String, String>;
const THEME_URL: &str = "https://themebd.puls3.workers.dev/themes/all";
const FILTERS: [&str; 7] = ["All", "Downloading", "Uploading", "Stalled", "Paused", "Error", "Checking"];
const COLS: [(&str, f32); 11] = [
    ("Name", 280.0), ("Size", 75.0), ("Progress", 100.0), ("Status", 90.0), ("Seeds", 50.0),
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
    let bg = c("base", "#1b1c1f");
    Pal {
        bg, text,
        side: c("crust", "#141517"),
        card: c("mantle", "#212226"),
        line: c("surface0", "#303136"),
        hover: c("surface1", "#3b3c43"),
        dim: mix(text, bg, 0.42),
        accent: c("blue", "#e4f21a"),
        down: c("teal", "#6cb0ff"),
        up: c("peach", "#e4f21a"),
        red: c("red", "#ff6159"),
    }
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 * (1.0 - t) + y as f32 * t) as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

fn apply_theme(ctx: &egui::Context, t: &Theme) {
    let p = pal(t);
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = vec2(10.0, 10.0);
    style.spacing.button_padding = vec2(14.0, 7.0);
    style.spacing.interact_size.y = 30.0;
    for (kind, size) in [(egui::TextStyle::Body, 14.0), (egui::TextStyle::Button, 13.5), (egui::TextStyle::Heading, 24.0), (egui::TextStyle::Small, 12.0)] {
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
    v.window_rounding = 16.0.into();
    v.menu_rounding = 10.0.into();
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    for (w, fill) in [(&mut v.widgets.inactive, p.line), (&mut v.widgets.hovered, p.hover), (&mut v.widgets.active, p.hover), (&mut v.widgets.open, p.hover)] {
        w.weak_bg_fill = fill;
        w.bg_fill = fill;
        w.bg_stroke = Stroke::NONE;
        w.rounding = 10.0.into();
        w.expansion = 0.0;
    }
    ctx.set_style(style);
}

fn load_font(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut bold = fonts.families[&egui::FontFamily::Proportional].clone();
    for (file, is_bold) in [("segoeui.ttf", false), ("seguisb.ttf", true)] {
        if let Ok(data) = std::fs::read(format!("C:\\Windows\\Fonts\\{file}")) {
            fonts.font_data.insert(file.into(), egui::FontData::from_owned(data));
            if is_bold {
                bold.insert(0, file.into());
            } else {
                fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, file.into());
            }
        }
    }
    fonts.families.insert(egui::FontFamily::Name("bold".into()), bold);
    ctx.set_fonts(fonts);
}

fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(egui::FontId::new(size, egui::FontFamily::Name("bold".into())))
}

fn card(p: Pal) -> egui::Frame {
    egui::Frame::none().fill(p.card).stroke(Stroke::new(1.0, p.line)).rounding(14.0).inner_margin(16.0)
}

fn primary(p: Pal, text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(p.side).strong()).fill(p.accent)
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
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 12.0, 5.0), Sense::hover());
    ui.painter().rect_filled(r, 2.5, p.line);
    let mut done = r;
    done.set_width(r.width() * value.clamp(0.0, 1.0));
    ui.painter().rect_filled(done, 2.5, fill);
}

/// Equal-width bars, newest on the right.
fn bars(ui: &mut egui::Ui, p: Pal, values: &[f32], slots: usize, height: f32, color: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let max = values.iter().fold(1024.0_f32, |m, v| m.max(*v));
    let step = r.width() / slots as f32;
    for i in 0..slots {
        let x = r.left() + i as f32 * step;
        let slot = egui::Rect::from_min_max(pos2(x, r.top()), pos2(x + step * 0.7, r.bottom()));
        ui.painter().rect_filled(slot, 1.5, p.line.gamma_multiply(0.5));
        if let Some(v) = (i + values.len()).checked_sub(slots).and_then(|n| values.get(n)) {
            let mut bar = slot;
            bar.set_top(r.bottom() - (v / max * height).max(2.0));
            ui.painter().rect_filled(bar, 1.5, color);
        }
    }
}

fn stat(ui: &mut egui::Ui, p: Pal, title: &str, sub: String, value: String, extra: impl FnOnce(&mut egui::Ui)) {
    card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_height(132.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.label(title);
        ui.colored_label(p.dim, sub);
        ui.label(bold(value, 30.0));
        extra(ui);
    });
}

fn file_tile(ui: &mut egui::Ui, p: Pal, name: &str) {
    let ext = name.rsplit_once('.').map(|x| x.1)
        .filter(|e| (2..=4).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric()) && e.chars().any(|c| c.is_ascii_alphabetic()))
        .map(str::to_uppercase)
        .unwrap_or_else(|| "DIR".into());
    let (r, _) = ui.allocate_exact_size(vec2(42.0, 42.0), Sense::hover());
    ui.painter().rect_filled(r, 10.0, p.line);
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, ext, egui::FontId::proportional(11.5), p.dim);
}

const HISTORY: usize = 36;
const SPARK: usize = 24;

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
    history: Vec<VecDeque<(f32, f32)>>,
    spark: HashMap<(usize, String), VecDeque<f32>>,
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
            history: Vec::new(),
            spark: HashMap::new(),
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

    fn top_bar(&mut self, ui: &mut egui::Ui, p: Pal) {
        ui.horizontal(|ui| {
            ui.label(bold("qBit", 20.0).color(p.accent));
            ui.label(bold("Viewer", 20.0));
            ui.add_space(14.0);
            let mut go = None;
            if ui.selectable_label(!self.settings && self.current.is_none(), "Overview").clicked() {
                go = Some(None);
            }
            for (i, inst) in self.cfg.instances.iter().enumerate() {
                if ui.selectable_label(!self.settings && self.current == Some(i), &inst.name).clicked() {
                    go = Some(Some(i));
                }
            }
            if let Some(page) = go {
                self.open(page);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.selectable_label(self.settings, "Settings").clicked() && !self.settings {
                    self.draft = self.cfg.instances.clone();
                    self.settings = true;
                }
                ui.add_space(10.0);
                let snaps: Vec<_> = self.workers.iter().map(|w| w.state.lock().unwrap().clone()).collect();
                let online = snaps.iter().filter(|s| s.loaded && s.error.is_none()).count();
                ui.label(format!("{online} of {} connected", snaps.len()));
                let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, if online == snaps.len() && online > 0 { p.accent } else { p.red });
            });
        });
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
        let hist = self.history.first().cloned().unwrap_or_default();
        let count: usize = snaps.iter().map(|s| s.torrents.len()).sum();
        ui.columns(3, |c| {
            for (n, (title, value, col)) in [("Download", total(|s| s.server_state.dl_info_speed), p.down), ("Upload", total(|s| s.server_state.up_info_speed), p.up)].into_iter().enumerate() {
                let v: Vec<f32> = hist.iter().map(|h| if n == 0 { h.0 } else { h.1 }).collect();
                stat(&mut c[n], p, title, "All clients".into(), speed(value), |ui| bars(ui, p, &v, HISTORY, 44.0, col));
            }
            let size = bytes(total(|s| s.torrents.values().map(|t| t.size).sum()));
            stat(&mut c[2], p, "Library", format!("{count} torrents"), size, |_| {});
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
        let st = &snap.server_state;
        let cats: BTreeSet<&str> = snap.torrents.values().map(|t| t.category.as_str()).filter(|c| !c.is_empty()).collect();
        let tags: BTreeSet<&str> = snap.torrents.values().flat_map(|t| t.tags.split(',')).map(str::trim).filter(|c| !c.is_empty()).collect();
        let hist = self.history.get(idx + 1).cloned().unwrap_or_default();
        let n = |f: &str| snap.torrents.values().filter(|t| classify(&t.state).0 == f).count();
        let active: Vec<&Torrent> = snap.torrents.values().filter(|t| classify(&t.state).1 == "Downloading").collect();
        let size: i64 = active.iter().map(|t| t.size).sum();
        let done: f64 = active.iter().map(|t| t.size as f64 * t.progress).sum();
        let longest = active.iter().map(|t| t.eta).filter(|e| *e < 8_640_000).max().unwrap_or(0);

        let mut limit_cmd = None;
        ui.columns(4, |c| {
            for (i, (title, now, limit, col)) in [("Download", st.dl_info_speed, st.dl_rate_limit, p.down), ("Upload", st.up_info_speed, st.up_rate_limit, p.up)].into_iter().enumerate() {
                let v: Vec<f32> = hist.iter().map(|h| if i == 0 { h.0 } else { h.1 }).collect();
                let sub = if i == 0 { format!("{} active", active.len()) } else { format!("{} seeding", n("Uploading")) };
                let input = &mut self.limits[i];
                stat(&mut c[i], p, title, sub, speed(now), |ui| {
                    bars(ui, p, &v, HISTORY, 24.0, col);
                    let cap = if limit > 0 { speed(limit) } else { "none".into() };
                    ui.menu_button(format!("Limit: {cap}"), |ui| {
                        ui.add(egui::TextEdit::singleline(input).hint_text("KiB/s, 0 = none").desired_width(120.0));
                        if ui.button("Set limit").clicked() {
                            let kib: i64 = input.trim().parse().unwrap_or(0);
                            limit_cmd = Some(Cmd::Limit(i == 0, kib.max(0) * 1024));
                            ui.close_menu();
                        }
                    });
                });
            }
            let left = if active.is_empty() { "Idle".into() } else { eta(longest) };
            stat(&mut c[2], p, "Queue", format!("{} downloading, {} queued", active.len(), n("Queued")), left, |ui| {
                ui.add_space(8.0);
                progress(ui, p, (done / size.max(1) as f64) as f32, p.text);
            });
            let ratio = st.alltime_ul as f64 / st.alltime_dl.max(1) as f64;
            stat(&mut c[3], p, "Disk", "Free space".into(), bytes(st.free_space_on_disk), |ui| {
                ui.colored_label(p.dim, format!("All-time ratio {ratio:.2}"));
            });
        });
        if let Some(c) = limit_cmd {
            self.send(c);
        }

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for f in FILTERS {
                let count = if f == "All" { snap.torrents.len() } else { n(f) };
                let on = self.filter == f;
                let text = RichText::new(format!("{f}  {count}")).color(if on { p.side } else { p.dim });
                let fill = if on { p.text } else { Color32::TRANSPARENT };
                if ui.add(egui::Button::new(text).fill(fill).rounding(20.0)).clicked() {
                    self.filter = f;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button("Sort", |ui| {
                    for (i, (name, _)) in COLS.iter().enumerate() {
                        if ui.selectable_label(self.sort.0 == i, *name).clicked() {
                            self.sort = (i, self.sort.0 == i && !self.sort.1);
                            ui.close_menu();
                        }
                    }
                });
                for (id, value, options) in [("Tag", &mut self.tag, &tags), ("Category", &mut self.category, &cats)] {
                    let label = if value.is_empty() { id.to_string() } else { value.clone() };
                    egui::ComboBox::from_id_salt(id).width(90.0).selected_text(label).show_ui(ui, |ui| {
                        ui.selectable_value(value, String::new(), "All");
                        for o in options {
                            ui.selectable_value(value, o.to_string(), *o);
                        }
                    });
                }
                ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Find in the list").desired_width(180.0).margin(vec2(10.0, 7.0)));
            });
        });
        if let Some(e) = &snap.error {
            ui.colored_label(p.red, e);
        }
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
        if !self.selected.is_empty() {
            ui.horizontal(|ui| {
                ui.label(bold(format!("{} selected", self.selected.len()), 14.0));
                for (label, a) in actions {
                    let text = RichText::new(label).color(if a == "delete" { p.red } else { p.text });
                    if ui.button(text).clicked() {
                        action = Some(a);
                    }
                }
            });
        }

        card(p).inner_margin(10.0).show(ui, |ui| {
            let mut table = TableBuilder::new(ui).sense(Sense::click())
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .column(Column::remainder().at_least(260.0).clip(true));
            for w in [200.0, 150.0, 100.0, 60.0, 130.0] {
                table = table.column(Column::exact(w).clip(true));
            }
            table.header(28.0, |mut header| {
                for (name, col) in [("Name", 0), ("Done", 2), ("Recent speed", 6), ("Uploaded", 9), ("Ratio", 10), ("Activity", 7)] {
                    header.col(|ui| {
                        let text = RichText::new(name).color(if self.sort.0 == col { p.text } else { p.dim });
                        if ui.add(egui::Button::new(text).frame(false)).clicked() {
                            self.sort = (col, self.sort.0 == col && !self.sort.1);
                        }
                    });
                }
            }).body(|body| {
                body.rows(58.0, rows.len(), |mut row| {
                    let (hash, t) = rows[row.index()];
                    row.set_selected(self.selected.contains(hash));
                    let col = state_color(p, &t.state);
                    let status = classify(&t.state).1;
                    row.col(|ui| {
                        file_tile(ui, p, &t.name);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.add_space(9.0);
                            ui.add(egui::Label::new(bold(&t.name, 14.5)).selectable(false).truncate());
                            let mut info = format!("{}   {} seeds, {} peers", bytes(t.size), t.num_seeds, t.num_leechs);
                            if !t.category.is_empty() {
                                info = format!("{info}   {}", t.category);
                            }
                            ui.add(egui::Label::new(RichText::new(info).small().color(p.dim)).selectable(false).truncate());
                        });
                    });
                    row.col(|ui| {
                        ui.vertical(|ui| {
                            ui.add_space(12.0);
                            let left = if status == "Downloading" { format!("{} left", eta(t.eta)) } else { status.into() };
                            ui.horizontal(|ui| {
                                ui.label(bold(format!("{:.0}%", t.progress * 100.0), 15.0));
                                ui.label(RichText::new(left).small().color(p.dim));
                            });
                            progress(ui, p, t.progress as f32, col);
                        });
                    });
                    row.col(|ui| {
                        let v: Vec<f32> = self.spark.get(&(idx, hash.clone())).map(|h| h.iter().copied().collect()).unwrap_or_default();
                        ui.set_max_width(130.0);
                        bars(ui, p, &v, SPARK, 30.0, p.dim);
                    });
                    row.col(|ui| { ui.label(bytes(t.uploaded)); });
                    row.col(|ui| { ui.colored_label(p.dim, format!("{:.2}", t.ratio)); });
                    row.col(|ui| {
                        let (text, c) = if t.dlspeed > 0 {
                            (format!("↓ {}", speed(t.dlspeed)), p.down)
                        } else if t.upspeed > 0 {
                            (format!("↑ {}", speed(t.upspeed)), p.up)
                        } else {
                            (status.to_string(), col)
                        };
                        egui::Frame::none().fill(mix(p.card, c, 0.16)).rounding(8.0).inner_margin(egui::Margin::symmetric(10.0, 5.0))
                            .show(ui, |ui| ui.add(egui::Label::new(RichText::new(text).color(c)).selectable(false)));
                    });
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
                self.spark.clear();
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
            self.history.resize_with(self.workers.len() + 1, VecDeque::new);
            let mut total = (0.0, 0.0);
            let mut seen = HashSet::new();
            for (i, w) in self.workers.iter().enumerate() {
                let s = w.state.lock().unwrap().clone();
                let now = (s.server_state.dl_info_speed as f32, s.server_state.up_info_speed as f32);
                total = (total.0 + now.0, total.1 + now.1);
                self.history[i + 1].push_back(now);
                for (hash, t) in &s.torrents {
                    let h = self.spark.entry((i, hash.clone())).or_default();
                    h.push_back((t.dlspeed + t.upspeed) as f32);
                    if h.len() > SPARK {
                        h.pop_front();
                    }
                    seen.insert((i, hash.clone()));
                }
            }
            self.spark.retain(|k, _| seen.contains(k));
            self.history[0].push_back(total);
            for h in &mut self.history {
                if h.len() > HISTORY {
                    h.pop_front();
                }
            }
            self.sampled = Instant::now();
        }
        ctx.request_repaint_after(every);
        let p = pal(&self.cfg.colors);
        let strip = |x, y| egui::Frame::none().fill(p.bg).inner_margin(egui::Margin::symmetric(x, y));
        egui::TopBottomPanel::top("top").frame(strip(18.0, 10.0)).show(ctx, |ui| self.top_bar(ui, p));
        if let Some(w) = self.current.filter(|_| !self.settings).and_then(|i| self.workers.get(i)) {
            let s = w.state.lock().unwrap().clone();
            egui::TopBottomPanel::bottom("status").frame(strip(18.0, 7.0)).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let peers: i64 = s.torrents.values().map(|t| t.num_seeds + t.num_leechs).sum();
                    ui.colored_label(p.dim, format!("{peers} peers"));
                    ui.add_space(16.0);
                    ui.colored_label(p.dim, format!("All-time ↓ {}  ↑ {}", bytes(s.server_state.alltime_dl), bytes(s.server_state.alltime_ul)));
                });
            });
        }
        egui::CentralPanel::default().frame(egui::Frame::none().fill(p.bg).inner_margin(egui::Margin { left: 18.0, right: 18.0, top: 12.0, bottom: 6.0 })).show(ctx, |ui| {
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
        viewport: egui::ViewportBuilder::default().with_inner_size([1360.0, 800.0]).with_min_inner_size([1100.0, 620.0]),
        ..Default::default()
    };
    eframe::run_native("qBit Viewer", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
