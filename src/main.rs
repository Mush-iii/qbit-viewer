#![windows_subsystem = "windows"]
mod api;

use api::{Cmd, Instance, Torrent, Worker};
use eframe::egui::{self, Color32};
use egui_extras::{Column, TableBuilder};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::mpsc;
use std::time::Duration;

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

fn apply_theme(ctx: &egui::Context, t: &Theme) {
    let border = egui::Stroke::new(1.0, color(t, "surface0", "#27272a"));
    let accent = color(t, "blue", "#3b82f6");
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    for (kind, size) in [(egui::TextStyle::Body, 14.0), (egui::TextStyle::Button, 13.5), (egui::TextStyle::Heading, 19.0)] {
        style.text_styles.insert(kind, egui::FontId::proportional(size));
    }
    let v = &mut style.visuals;
    *v = egui::Visuals::dark();
    v.panel_fill = color(t, "base", "#09090b");
    v.window_fill = color(t, "mantle", "#18181b");
    v.faint_bg_color = color(t, "mantle", "#111113");
    v.extreme_bg_color = color(t, "crust", "#18181b");
    v.override_text_color = Some(color(t, "text", "#e4e4e7"));
    v.selection.bg_fill = accent.gamma_multiply(0.35);
    v.selection.stroke = egui::Stroke::new(1.0, accent);
    v.window_stroke = border;
    v.window_rounding = 10.0.into();
    v.widgets.noninteractive.bg_stroke = border;
    for (w, key, fill) in [
        (&mut v.widgets.inactive, "surface0", "#1f1f23"),
        (&mut v.widgets.hovered, "surface1", "#2e2e33"),
        (&mut v.widgets.active, "surface2", "#3f3f46"),
        (&mut v.widgets.open, "surface1", "#2e2e33"),
    ] {
        w.weak_bg_fill = color(t, key, fill);
        w.bg_fill = w.weak_bg_fill;
        w.bg_stroke = border;
        w.rounding = 6.0.into();
    }
    ctx.set_style(style);
}

fn card(ui: &egui::Ui) -> egui::Frame {
    egui::Frame::none()
        .fill(ui.visuals().window_fill)
        .stroke(ui.visuals().window_stroke)
        .rounding(10.0)
        .inner_margin(14.0)
}

fn load_font(ctx: &egui::Context) {
    if let Ok(data) = std::fs::read("C:\\Windows\\Fonts\\segoeui.ttf") {
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("segoe".into(), egui::FontData::from_owned(data));
        fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "segoe".into());
        ctx.set_fonts(fonts);
    }
}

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

    fn dashboard(&mut self, ui: &mut egui::Ui) {
        let snaps: Vec<_> = self.workers.iter().map(|w| w.state.lock().unwrap().clone()).collect();
        let total = |f: fn(&api::Snapshot) -> i64| snaps.iter().map(|s| f(s)).sum::<i64>();
        let count: usize = snaps.iter().map(|s| s.torrents.len()).sum();
        let stats = [
            ("TORRENTS", count.to_string()),
            ("DOWNLOAD", speed(total(|s| s.server_state.dl_info_speed))),
            ("UPLOAD", speed(total(|s| s.server_state.up_info_speed))),
            ("TOTAL SIZE", bytes(total(|s| s.torrents.values().map(|t| t.size).sum()))),
        ];
        ui.heading("Dashboard");
        ui.columns(4, |cols| {
            for (ui, (label, value)) in cols.iter_mut().zip(stats) {
                card(ui).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.weak(label);
                    ui.label(egui::RichText::new(value).size(22.0).strong());
                });
            }
        });
        ui.add_space(8.0);
        ui.heading("Clients");
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (i, (inst, s)) in self.cfg.instances.iter().zip(&snaps).enumerate() {
                let st = &s.server_state;
                card(ui).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.strong(&inst.name);
                        if ui.button("Open").clicked() {
                            self.current = Some(i);
                            self.selected.clear();
                            self.category.clear();
                            self.tag.clear();
                        }
                    });
                    if let Some(e) = &s.error {
                        ui.colored_label(color(&self.cfg.colors, "red", "#e05068"), e);
                    } else if !s.loaded {
                        ui.label("Connecting…");
                    } else {
                        let ratio = st.alltime_ul as f64 / st.alltime_dl.max(1) as f64;
                        ui.label(format!(
                            "↓ {}   ↑ {}   Free {}   All-time ↓ {} ↑ {}   Ratio {ratio:.2}",
                            speed(st.dl_info_speed), speed(st.up_info_speed), bytes(st.free_space_on_disk),
                            bytes(st.alltime_dl), bytes(st.alltime_ul)
                        ));
                    }
                });
            }
        });
    }

    fn instance(&mut self, ui: &mut egui::Ui, idx: usize) {
        let snap = self.workers[idx].state.lock().unwrap().clone();
        let cats: BTreeSet<&str> = snap.torrents.values().map(|t| t.category.as_str()).filter(|c| !c.is_empty()).collect();
        let tags: BTreeSet<&str> = snap.torrents.values().flat_map(|t| t.tags.split(',')).map(str::trim).filter(|c| !c.is_empty()).collect();
        ui.horizontal(|ui| {
            if ui.button("← Back").clicked() {
                self.current = None;
            }
            ui.strong(&self.cfg.instances[idx].name);
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search").desired_width(200.0));
            for (id, value, options) in [("Category", &mut self.category, &cats), ("Tag", &mut self.tag, &tags)] {
                let label = if value.is_empty() { id.to_string() } else { value.clone() };
                egui::ComboBox::from_id_salt(id).selected_text(label).show_ui(ui, |ui| {
                    ui.selectable_value(value, String::new(), "All");
                    for o in options {
                        ui.selectable_value(value, o.to_string(), *o);
                    }
                });
            }
        });
        ui.horizontal_wrapped(|ui| {
            for f in FILTERS {
                let n = snap.torrents.values().filter(|t| f == "All" || classify(&t.state).0 == f).count();
                ui.selectable_value(&mut self.filter, f, format!("{f} ({n})"));
            }
        });
        if let Some(e) = &snap.error {
            ui.colored_label(color(&self.cfg.colors, "red", "#e05068"), e);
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
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!self.selected.is_empty(), |ui| {
                for (label, a) in actions {
                    if ui.button(label).clicked() {
                        action = Some(a);
                    }
                }
            });
            ui.label(format!("{} selected", self.selected.len()));
        });

        let st = &snap.server_state;
        egui::TopBottomPanel::bottom("status").show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                for (i, (arrow, now, limit)) in [("↓", st.dl_info_speed, st.dl_rate_limit), ("↑", st.up_info_speed, st.up_rate_limit)].into_iter().enumerate() {
                    let cap = if limit > 0 { speed(limit) } else { "∞".into() };
                    ui.label(format!("{arrow} {} [{cap}]", speed(now)));
                    ui.add(egui::TextEdit::singleline(&mut self.limits[i]).hint_text("KiB/s").desired_width(60.0));
                    if ui.button("Set").clicked() {
                        let kib: i64 = self.limits[i].trim().parse().unwrap_or(0);
                        self.send(Cmd::Limit(i == 0, kib.max(0) * 1024));
                    }
                }
                ui.label(format!("Free {}", bytes(st.free_space_on_disk)));
            });
        });

        egui::ScrollArea::horizontal().show(ui, |ui| {
            let mut table = TableBuilder::new(ui).striped(true).sense(egui::Sense::click());
            for (_, w) in COLS {
                table = table.column(Column::initial(w).resizable(true).clip(true));
            }
            table.header(32.0, |mut header| {
                for (i, (name, _)) in COLS.iter().enumerate() {
                    header.col(|ui| {
                        let mark = if self.sort.0 != i { "" } else if self.sort.1 { " ⏶" } else { " ⏷" };
                        if ui.button(format!("{name}{mark}")).clicked() {
                            self.sort = (i, self.sort.0 == i && !self.sort.1);
                        }
                    });
                }
            }).body(|body| {
                body.rows(30.0, rows.len(), |mut row| {
                    let (hash, t) = rows[row.index()];
                    row.set_selected(self.selected.contains(hash));
                    let cells = [
                        t.name.clone(), bytes(t.size), String::new(), classify(&t.state).1.into(),
                        t.num_seeds.to_string(), t.num_leechs.to_string(), speed(t.dlspeed),
                        speed(t.upspeed), eta(t.eta), bytes(t.uploaded), format!("{:.2}", t.ratio),
                    ];
                    for (i, text) in cells.into_iter().enumerate() {
                        row.col(|ui| {
                            if i == 2 {
                                ui.add(egui::ProgressBar::new(t.progress as f32).text(format!("{:.0}%", t.progress * 100.0)));
                            } else {
                                ui.add(egui::Label::new(text).selectable(false).truncate());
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

    fn settings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.settings;
        let mut saved = false;
        egui::Window::new("Settings").open(&mut open).vscroll(true).show(ctx, |ui| {
            let mut remove = None;
            for (i, inst) in self.draft.iter_mut().enumerate() {
                egui::Grid::new(i).num_columns(2).show(ui, |ui| {
                    for (label, value, secret) in [("Name", &mut inst.name, false), ("URL", &mut inst.url, false), ("Username", &mut inst.user, false), ("Password", &mut inst.pass, true)] {
                        ui.label(label);
                        ui.add(egui::TextEdit::singleline(value).password(secret));
                        ui.end_row();
                    }
                });
                if ui.button("Remove").clicked() {
                    remove = Some(i);
                }
                ui.separator();
            }
            if let Some(i) = remove {
                self.draft.remove(i);
            }
            if ui.button("+ Add client").clicked() {
                self.draft.push(Instance { name: "qBittorrent".into(), url: "http://localhost:8080".into(), ..Default::default() });
            }
            ui.add(egui::Slider::new(&mut self.cfg.refresh_ms, 500..=10000).text("Refresh ms"));

            let before = self.cfg.theme.clone();
            egui::ComboBox::from_label("Theme").selected_text(&before).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.cfg.theme, "Default".into(), "Default");
                for name in self.themes.keys() {
                    ui.selectable_value(&mut self.cfg.theme, name.clone(), name);
                }
            });
            if before != self.cfg.theme {
                self.cfg.colors = self.themes.get(&self.cfg.theme).cloned().unwrap_or_default();
                apply_theme(ctx, &self.cfg.colors);
                self.save();
            }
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
            saved = ui.button("Save").clicked();
        });
        self.settings = open && !saved;
        if saved {
            self.cfg.instances = self.draft.clone();
            self.save();
            self.restart(ctx);
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if let Some(t) = self.theme_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.themes = t;
        }
        let style = ctx.style();
        let bar = egui::Frame::none().fill(style.visuals.window_fill).inner_margin(egui::Margin::symmetric(16.0, 10.0));
        egui::TopBottomPanel::top("top").frame(bar).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("qBit Viewer").size(18.0).strong());
                ui.add_space(20.0);
                if ui.selectable_label(self.current.is_none(), "Dashboard").clicked() {
                    self.current = None;
                }
                for (i, inst) in self.cfg.instances.iter().enumerate() {
                    if ui.selectable_label(self.current == Some(i), &inst.name).clicked() && self.current != Some(i) {
                        self.current = Some(i);
                        self.selected.clear();
                        self.category.clear();
                        self.tag.clear();
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Settings").clicked() {
                        self.draft = self.cfg.instances.clone();
                        self.settings = true;
                    }
                });
            });
        });
        let body = egui::Frame::none().fill(style.visuals.panel_fill).inner_margin(16.0);
        egui::CentralPanel::default().frame(body).show(ctx, |ui| match self.current {
            Some(i) => self.instance(ui, i),
            None => self.dashboard(ui),
        });
        if self.settings {
            self.settings_window(ctx);
        }
        if let Some(hashes) = self.confirm.clone() {
            egui::Window::new("Remove torrents").collapsible(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label(format!("Remove {} torrent(s)?", hashes.len()));
                ui.checkbox(&mut self.delete_files, "Also delete files");
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        self.confirm = None;
                    }
                    if ui.button("Remove").clicked() {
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
        viewport: egui::ViewportBuilder::default().with_inner_size([1200.0, 720.0]),
        ..Default::default()
    };
    eframe::run_native("qBit Viewer", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
