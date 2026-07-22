//! Desktop GUI (dark panel).

use crate::cleaner::{clean_catalog, format_report, now_stamp, CleanReport};
use crate::config::Config;
use crate::schedule;
use eframe::egui::{
    self, Color32, CornerRadius, Frame, RichText, Stroke, Theme, ThemePreference, Vec2,
};
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::thread;

const ACCENT: Color32 = Color32::from_rgb(0x00, 0xAC, 0xFF);
const BG: Color32 = Color32::from_rgb(0x23, 0x22, 0x2B);
const PANEL: Color32 = Color32::from_rgb(0x2C, 0x2B, 0x36);
const TEXT: Color32 = Color32::from_rgb(0xF0, 0xF0, 0xF0);
const MUTED: Color32 = Color32::from_rgb(0xBC, 0xBC, 0xBC);
const OK: Color32 = Color32::from_rgb(0x6B, 0xCB, 0x6B);
const WARN: Color32 = Color32::from_rgb(0xE6, 0xC0, 0x7B);
const ERR: Color32 = Color32::from_rgb(0xF0, 0x6C, 0x6C);

enum WorkerJob {
    Clean { dry_run: bool },
    ToggleTask { enable: bool },
}

enum WorkerEvent {
    Status(String),
    Progress(f32),
    CleanDone(Result<CleanReport, String>),
    TaskDone(Result<bool, String>),
}

pub struct CleanerApp {
    config_path: PathBuf,
    catalog: String,
    max_mb: u64,
    schedule_hour: f32,
    schedule_enabled: bool,
    schedule_pending: Option<bool>,
    busy: bool,
    progress: f32,
    status: String,
    detail_log: String,
    version_label: String,
    themed: bool,
    rx: Receiver<WorkerEvent>,
    job_tx: Option<Sender<WorkerJob>>,
    icon_tex: Option<egui::TextureHandle>,
}

impl CleanerApp {
    pub fn new(config_path: PathBuf) -> Self {
        let cfg = Config::load_or_create(&config_path).unwrap_or_default();
        let (event_tx, rx) = mpsc::channel();
        let (job_tx, job_rx) = mpsc::channel::<WorkerJob>();

        let worker_config_path = config_path.clone();
        thread::Builder::new()
            .name("ess-skse-worker".into())
            .spawn(move || worker_loop(worker_config_path, job_rx, event_tx))
            .expect("spawn worker thread");

        let schedule_enabled = schedule::task_exists();
        let catalog = cfg.settings.catalog.display().to_string();
        let empty_catalog = cfg.settings.catalog.as_os_str().is_empty();
        let detail_log = format_last_log(&cfg);

        Self {
            config_path,
            catalog,
            max_mb: cfg.settings.max_mb.max(1),
            schedule_hour: cfg.settings.schedule_hour,
            schedule_enabled,
            schedule_pending: None,
            busy: false,
            progress: 0.0,
            status: if empty_catalog {
                "Choose your Saves catalog folder to begin.".into()
            } else {
                "Ready.".into()
            },
            detail_log,
            version_label: format!("v{}", env!("CARGO_PKG_VERSION")),
            themed: false,
            rx,
            job_tx: Some(job_tx),
            icon_tex: None,
        }
    }

    fn save_settings(&mut self) -> Result<(), String> {
        let mut cfg = Config::load_or_create(&self.config_path).map_err(|e| e.to_string())?;
        cfg.settings.catalog = PathBuf::from(self.catalog.trim());
        cfg.settings.max_mb = self.max_mb.max(1);
        cfg.settings.schedule_hour = self.schedule_hour;
        cfg.save(&self.config_path).map_err(|e| e.to_string())?;
        Ok(())
    }

    fn enqueue(&mut self, job: WorkerJob) {
        if self.busy {
            self.status = "Already working…".into();
            return;
        }
        if let Err(e) = self.save_settings() {
            self.status = format!("Could not save settings: {e}");
            return;
        }
        self.busy = true;
        self.progress = 0.1;
        if let Some(tx) = &self.job_tx {
            let _ = tx.send(job);
        }
    }

    fn poll_worker(&mut self, ctx: &egui::Context) {
        loop {
            match self.rx.try_recv() {
                Ok(WorkerEvent::Status(s)) => {
                    self.status = s;
                    ctx.request_repaint();
                }
                Ok(WorkerEvent::Progress(p)) => {
                    self.progress = p.clamp(0.0, 1.0);
                    ctx.request_repaint();
                }
                Ok(WorkerEvent::CleanDone(res)) => {
                    self.busy = false;
                    self.progress = 1.0;
                    match res {
                        Ok(report) => {
                            let summary = format_report(&report);
                            self.status = if report.pairs_deleted + report.orphans_removed > 0 {
                                format!("Done — {summary}")
                            } else {
                                format!("Nothing to remove — {summary}")
                            };
                            self.detail_log = format!(
                                "Last run: {}\n{}\nkept: {}\ndeleted: {}\norphans: {}",
                                now_stamp(),
                                summary,
                                report.kept.join(", "),
                                report.deleted.join(", "),
                                report.orphan_files.join(", ")
                            );
                        }
                        Err(e) => {
                            self.status = format!("Clean failed: {e}");
                            self.detail_log = format!("Error: {e}");
                        }
                    }
                    ctx.request_repaint();
                }
                Ok(WorkerEvent::TaskDone(res)) => {
                    self.busy = false;
                    self.progress = 1.0;
                    self.schedule_pending = None;
                    match res {
                        Ok(enabled) => {
                            self.schedule_enabled = enabled;
                            self.status = if enabled {
                                format!(
                                    "Daily task enabled ({})",
                                    schedule::task_name_for_user()
                                )
                            } else {
                                "Daily scheduled task removed.".into()
                            };
                        }
                        Err(e) => {
                            self.schedule_enabled = schedule::task_exists();
                            self.status = format!("Schedule task error: {e}");
                        }
                    }
                    ctx.request_repaint();
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.busy = false;
                    self.status = "Worker thread stopped.".into();
                    break;
                }
            }
        }
        if self.busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        if self.themed {
            return;
        }
        ctx.set_theme(ThemePreference::Dark);
        ctx.style_mut_of(Theme::Dark, |style| {
            style.visuals.dark_mode = true;
            style.visuals.panel_fill = BG;
            style.visuals.window_fill = BG;
            style.visuals.extreme_bg_color = PANEL;
            style.visuals.widgets.inactive.bg_fill = PANEL;
            style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(0x3A, 0x39, 0x48);
            style.visuals.widgets.active.bg_fill = Color32::from_rgb(0x45, 0x44, 0x55);
            style.visuals.selection.bg_fill = ACCENT.gamma_multiply(0.35);
            style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
            style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
            style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT);
            style.visuals.widgets.active.fg_stroke = Stroke::new(1.0, TEXT);
            style.spacing.item_spacing = Vec2::new(10.0, 8.0);
            style.spacing.button_padding = Vec2::new(14.0, 8.0);
        });
        self.themed = true;
    }
}

impl eframe::App for CleanerApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.apply_theme(ctx);
        self.poll_worker(ctx);
        if self.icon_tex.is_none() {
            if let Ok(img) = image::load_from_memory(include_bytes!("../skyrim_save_folder_janitor.ico")) {
                let rgba = img.to_rgba8();
                let (w, h) = (rgba.width() as usize, rgba.height() as usize);
                let color_img = egui::ColorImage::from_rgba_unmultiplied(
                    [w, h],
                    rgba.as_raw(),
                );
                self.icon_tex = Some(ctx.load_texture(
                    "app_icon",
                    color_img,
                    egui::TextureOptions::NEAREST,
                ));
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG).inner_margin(18.0))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if let Some(tex) = &self.icon_tex {
                                ui.add(
                                    egui::Image::new((tex.id(), Vec2::new(64.0, 64.0))),
                                );
                                ui.add_space(8.0);
                            }
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("Skyrim Save Folder Janitor")
                                        .color(ACCENT)
                                        .size(22.0)
                                        .strong(),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "{}  ·  keep Skyrim save folder lean and mean",
                                        self.version_label
                                    ))
                                    .color(MUTED)
                                    .size(12.0),
                                );
                            });
                        });
                        ui.add_space(12.0);
                        ui.separator();
                        ui.add_space(8.0);

                        ui.label(RichText::new("Catalog (Saves folder root)").color(MUTED).size(12.0));
                        ui.horizontal(|ui| {
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut self.catalog)
                                    .desired_width(ui.available_width() - 100.0)
                                    .hint_text(r"C:\Users\...\Documents\My Games\Skyrim Special Edition\Saves"),
                            );
                            if ui
                                .add_enabled(!self.busy, egui::Button::new("Browse…"))
                                .clicked()
                            {
                                if let Some(path) = rfd::FileDialog::new()
                                    .set_title("Select Skyrim Saves catalog")
                                    .pick_folder()
                                {
                                    self.catalog = path.display().to_string();
                                }
                            }
                            if resp.changed() || (resp.lost_focus() && !self.catalog.is_empty()) {
                                let _ = self.save_settings();
                                self.status = "Settings saved.".into();
                            }
                        });

                        ui.add_space(6.0);

                        ui.horizontal(|ui| {
                            let min_h = ui.spacing().interact_size.y
                                + 2.0 * ui.spacing().button_padding.y;
                            ui.set_min_height(min_h);
                            ui.label(RichText::new("Keep at most").color(TEXT));
                            let resp = ui.add(
                                egui::DragValue::new(&mut self.max_mb)
                                    .range(1..=1024 * 1024)
                                    .suffix(" MB")
                                    .speed(1.0),
                            );
                            if resp.changed() || resp.lost_focus() {
                                let _ = self.save_settings();
                            }
                            ui.label(RichText::new("of the newest complete pairs").color(TEXT));
                        });

                        ui.add_space(8.0);

                        ui.label(RichText::new("Schedule").color(MUTED).size(12.0));
                        let mut schedule = self.schedule_pending.unwrap_or(self.schedule_enabled);
                        let schedule_label = format!(
                            "Daily task while {} is logged on",
                            std::env::var("USERNAME").unwrap_or_else(|_| "User".into())
                        );
                        if ui
                            .add_enabled(
                                !self.busy,
                                egui::Checkbox::new(
                                    &mut schedule,
                                    RichText::new(schedule_label).color(TEXT),
                                ),
                            )
                            .changed()
                        {
                            self.schedule_pending = Some(schedule);
                            self.enqueue(WorkerJob::ToggleTask {
                                enable: schedule,
                            });
                        }
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Run at").color(MUTED).size(12.0));
                            let resp = ui.add(
                                egui::Slider::new(&mut self.schedule_hour, 0.0..=23.75)
                                    .step_by(0.25)
                                    .text("")
                                    .custom_formatter(|v, _| {
                                        let h = v.floor() as u32;
                                        let m = ((v - v.floor()) * 60.0).round() as u32;
                                        let h = h.min(23);
                                        let m = m.min(59);
                                        format!("{h:02}:{m:02}")
                                    })
                                    .custom_parser(|s| {
                                        let parts: Vec<&str> = s.split(':').collect();
                                        if parts.len() == 2 {
                                            let h = parts[0].parse::<f64>().ok()?;
                                            let m = parts[1].parse::<f64>().ok()?;
                                            Some(h + m / 60.0)
                                        } else {
                                            None
                                        }
                                    }),
                            );
                            if resp.changed() || resp.lost_focus() {
                                let _ = self.save_settings();
                            }
                            if resp.lost_focus() && self.schedule_pending.unwrap_or(self.schedule_enabled) {
                                if !self.busy {
                                    self.enqueue(WorkerJob::ToggleTask { enable: true });
                                } else {
                                    self.status = "Hour saved. Toggle schedule off/on to apply.".into();
                                }
                            }
                        });

                        ui.add_space(10.0);

                        ui.horizontal(|ui| {
                            let clean = ui.add_enabled(
                                !self.busy,
                                egui::Button::new(
                                    RichText::new("  Clean now  ").strong().color(Color32::BLACK),
                                )
                                .fill(ACCENT)
                                .min_size(Vec2::new(120.0, 34.0)),
                            );
                            if clean.clicked() {
                                self.enqueue(WorkerJob::Clean { dry_run: false });
                            }

                            if ui
                                .add_enabled(
                                    !self.busy,
                                    egui::Button::new("Dry run").min_size(Vec2::new(90.0, 34.0)),
                                )
                                .clicked()
                            {
                                self.enqueue(WorkerJob::Clean { dry_run: true });
                            }
                        });

                        ui.add_space(12.0);

                        let progress_bar = egui::ProgressBar::new(if self.busy {
                            self.progress.max(0.05)
                        } else {
                            self.progress
                        })
                        .show_percentage()
                        .desired_width(ui.available_width())
                        .fill(ACCENT);
                        ui.add(progress_bar);

                        ui.add_space(6.0);
                        let status_color = if self.status.to_ascii_lowercase().contains("fail")
                            || self.status.to_ascii_lowercase().contains("error")
                        {
                            ERR
                        } else if self.busy {
                            WARN
                        } else if self.status.to_ascii_lowercase().contains("done")
                            || self.status.to_ascii_lowercase().contains("nothing")
                            || self.status.to_ascii_lowercase().contains("saved")
                        {
                            OK
                        } else {
                            TEXT
                        };
                        ui.label(RichText::new(&self.status).color(status_color).size(13.0));

                        ui.add_space(8.0);
                        ui.label(RichText::new("Details").color(MUTED).size(12.0));
                        Frame::new()
                            .fill(PANEL)
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(10.0)
                            .stroke(Stroke::new(1.0, Color32::from_rgb(0x3A, 0x39, 0x48)))
                            .show(ui, |ui| {
                                egui::ScrollArea::vertical()
                                    .max_height(160.0)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        ui.add(
                                            egui::TextEdit::multiline(&mut self.detail_log)
                                                .desired_width(f32::INFINITY)
                                                .desired_rows(8)
                                                .interactive(false)
                                                .text_color(MUTED)
                                                .frame(Frame::NONE),
                                        );
                                    });
                            });

                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(
                                "Only root-level .ess + matching .skse pairs are processed. Subfolders are ignored.",
                            )
                            .color(MUTED)
                            .size(11.0)
                            .italics(),
                        );
                        ui.label(
                            RichText::new(format!("Config: {}", self.config_path.display()))
                                .color(MUTED)
                                .size(11.0),
                        );
                    });
            });
    }
}

fn format_last_log(cfg: &Config) -> String {
    let mut lines = Vec::new();
    if let Some(r) = &cfg.log.last_run {
        lines.push(format!("Last run: {r}"));
    }
    if let Some(r) = &cfg.log.last_result {
        lines.push(r.clone());
    }
    if lines.is_empty() {
        "No previous runs logged.".into()
    } else {
        lines.join("\n")
    }
}

fn worker_loop(config_path: PathBuf, jobs: Receiver<WorkerJob>, events: Sender<WorkerEvent>) {
    while let Ok(job) = jobs.recv() {
        match job {
            WorkerJob::Clean { dry_run } => {
                let _ = events.send(WorkerEvent::Status(if dry_run {
                    "Dry run: scanning catalog…".into()
                } else {
                    "Scanning catalog…".into()
                }));
                let _ = events.send(WorkerEvent::Progress(0.25));

                let result = (|| {
                    let mut cfg = Config::load_or_create(&config_path).map_err(|e| e.to_string())?;
                    cfg.validate_for_clean().map_err(|e| e.to_string())?;
                    let _ = events.send(WorkerEvent::Progress(0.5));
                    let report =
                        clean_catalog(&cfg.settings.catalog, cfg.max_bytes(), dry_run)
                            .map_err(|e| e.to_string())?;
                    let summary = format_report(&report);
                    cfg.log.last_run = Some(now_stamp());
                    cfg.log.last_result = Some(summary);
                    cfg.log.last_deleted_pairs = Some(report.pairs_deleted as u64);
                    cfg.log.last_kept_pairs = Some(report.pairs_kept as u64);
                    cfg.log.last_bytes_before = Some(report.bytes_before);
                    cfg.log.last_bytes_after = Some(report.bytes_after);
                    cfg.save(&config_path).map_err(|e| e.to_string())?;
                    let _ = events.send(WorkerEvent::Progress(0.9));
                    Ok(report)
                })();
                let _ = events.send(WorkerEvent::CleanDone(result));
            }
            WorkerJob::ToggleTask { enable } => {
                let _ = events.send(WorkerEvent::Status(if enable {
                    "Creating scheduled task…".into()
                } else {
                    "Removing scheduled task…".into()
                }));
                let _ = events.send(WorkerEvent::Progress(0.5));
                let result = if enable {
                    (|| {
                        let cfg = Config::load_or_create(&config_path).map_err(|e| e.to_string())?;
                        schedule::create_daily_task(cfg.settings.schedule_hour)
                            .map_err(|e| e.to_string())?;
                        Ok(true)
                    })()
                } else {
                    schedule::remove_daily_task()
                        .map(|_| false)
                        .map_err(|e| e.to_string())
                };
                let _ = events.send(WorkerEvent::TaskDone(result));
            }
        }
    }
}

pub fn run_gui(config_path: PathBuf) -> eframe::Result<()> {
    let ico_img = image::load_from_memory(include_bytes!("../skyrim_save_folder_janitor.ico"))
        .expect("embedded .ico should decode");
    let ico_rgba = ico_img.to_rgba8();
    let (ico_w, ico_h) = (ico_rgba.width(), ico_rgba.height());
    let icon = Arc::new(egui::viewport::IconData {
        rgba: ico_rgba.into_vec(),
        width: ico_w,
        height: ico_h,
    });
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Skyrim Save Folder Janitor")
            .with_inner_size([520.0, 620.0])
            .with_min_inner_size([440.0, 520.0])
            .with_resizable(true)
            .with_icon(icon),
        centered: true,
        ..Default::default()
    };

    eframe::run_native(
        "Skyrim Save Folder Janitor",
        options,
        Box::new(move |_cc| Ok(Box::new(CleanerApp::new(config_path)))),
    )
}
