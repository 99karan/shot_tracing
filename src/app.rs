//! The window.
//!
//! Open (or drop) a video: it is read, the shot is tracked automatically, and it plays
//! back with the tracer drawn on top. The tracer's look can be changed at any time
//! (it is drawn live), and "Export video" saves it into an MP4.

use crate::{
    detector,
    pipeline::{self, Job, Msg, Prepared, Tracked},
    render::{self, Style},
    track,
};
use eframe::egui::{self, Color32, CornerRadius, Key, Modifiers, Pos2, Rect, RichText, Sense, Stroke, Vec2, pos2, vec2};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant},
};

const ACCENT: Color32 = Color32::from_rgb(52, 199, 89);
const WARN: Color32 = Color32::from_rgb(255, 179, 64);
const ERROR: Color32 = Color32::from_rgb(255, 99, 88);
const PANEL: Color32 = Color32::from_rgb(28, 29, 32);
const STAGE: Color32 = Color32::from_rgb(14, 15, 17);
const VIDEO_TYPES: [&str; 7] = ["mp4", "mov", "m4v", "avi", "mkv", "webm", "mts"];

const PRESETS: [(&str, [u8; 3]); 6] = [
    ("Red", [255, 59, 48]),
    ("Orange", [255, 149, 0]),
    ("Yellow", [255, 214, 10]),
    ("Green", [52, 199, 89]),
    ("Blue", [90, 200, 250]),
    ("White", [255, 255, 255]),
];

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Prepare,
    Track,
    Export,
}

struct Running {
    step: Step,
    rx: Receiver<Msg>,
    cancel: Arc<AtomicBool>,
    progress: f32,
    status: String,
}

enum Notice {
    Good(String),
    Warn(String),
    Error(String),
}

/// For testing without clicking: `GOLF_SCREENSHOT=<png>` saves a screenshot of the
/// window and quits. With `GOLF_OPEN=<video>` it first opens the video, waits for the
/// tracking and shows a frame of the flight.
struct AutoShot {
    path: PathBuf,
    wait: u32,
    requested: bool,
    done: Arc<AtomicBool>,
}

pub struct App {
    prepared: Option<Prepared>,
    tracked: Option<Tracked>,
    style: Style,
    colour: Option<track::Colour>,

    current: usize,
    playing: bool,
    speed: f64,
    looping: bool,
    /// when playback (re)started, and at which frame
    anchor: (Instant, f64),
    texture: Option<(usize, egui::TextureHandle)>,

    job: Option<Running>,
    notice: Option<Notice>,
    exported: Option<PathBuf>,
    opened: usize,
    auto: Option<AutoShot>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_style(&cc.egui_ctx);
        let mut app = Self {
            prepared: None,
            tracked: None,
            style: Style::default(),
            colour: None,
            current: 0,
            playing: false,
            speed: 1.0,
            looping: true,
            anchor: (Instant::now(), 0.0),
            texture: None,
            job: None,
            notice: None,
            exported: None,
            opened: 0,
            auto: None,
        };
        if detector::model_path().is_none() {
            app.notice = Some(Notice::Warn(format!(
                "The ball detector ({}) was not found, so only the ball's colour can be used. Run scripts/download-model.sh to get it.",
                detector::MODEL_FILE
            )));
        }
        if let Some(v) = std::env::var_os("GOLF_OPEN") {
            app.open(PathBuf::from(v));
        }
        app.auto = std::env::var_os("GOLF_SCREENSHOT")
            .map(|p| AutoShot { path: p.into(), wait: 0, requested: false, done: Arc::new(AtomicBool::new(false)) });
        app
    }

    // ------------------------------------------------------------ actions

    fn busy(&self) -> bool {
        self.job.is_some()
    }

    fn has_shot(&self) -> bool {
        self.tracked.as_ref().is_some_and(|t| !t.flights.is_empty())
    }

    fn spawn(&mut self, step: Step, work: impl FnOnce(&Job) + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let job = Job { tx, cancel: cancel.clone() };
        thread::spawn(move || work(&job));
        self.job = Some(Running { step, rx, cancel, progress: 0.0, status: String::new() });
    }

    fn pick_video(&mut self) {
        if let Some(p) = rfd::FileDialog::new().add_filter("Video", &VIDEO_TYPES).pick_file() {
            self.open(p);
        }
    }

    fn open(&mut self, video: PathBuf) {
        if self.busy() {
            return;
        }
        if let Some(old) = self.prepared.take() {
            let _ = std::fs::remove_dir_all(old.dir);
        }
        self.tracked = None;
        self.texture = None;
        self.exported = None;
        self.playing = false;
        self.current = 0;
        self.notice = None;
        self.opened += 1;
        let dir = pipeline::work_dir(self.opened);
        self.spawn(Step::Prepare, move |job| job.finish(pipeline::prepare(&video, dir, job), Msg::Prepared));
    }

    fn start_tracking(&mut self) {
        let Some(p) = self.prepared.clone() else { return };
        if self.busy() {
            return;
        }
        self.tracked = None;
        self.exported = None;
        self.notice = None;
        let colour = self.colour;
        self.spawn(Step::Track, move |job| job.finish(pipeline::track(&p, colour, job), Msg::Tracked));
    }

    fn export(&mut self) {
        let (Some(p), Some(t)) = (self.prepared.clone(), self.tracked.clone()) else { return };
        if self.busy() {
            return;
        }
        let suggested = pipeline::tracked_name(&p.video);
        let mut dialog = rfd::FileDialog::new()
            .add_filter("MP4 video", &["mp4"])
            .set_file_name(suggested.file_name().and_then(|n| n.to_str()).unwrap_or("tracked.mp4"));
        if let Some(dir) = suggested.parent() {
            dialog = dialog.set_directory(dir);
        }
        let Some(mut out) = dialog.save_file() else { return };
        if out.extension().is_none() {
            out.set_extension("mp4");
        }
        let style = self.style;
        self.playing = false;
        self.spawn(Step::Export, move |job| job.finish(pipeline::export(&p, &t.flights, &style, &out, job), Msg::Exported));
    }

    fn cancel(&mut self) {
        if let Some(j) = &self.job {
            j.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn seek(&mut self, frame: usize) {
        let n = self.prepared.as_ref().map_or(1, |p| p.count);
        self.current = frame.min(n.saturating_sub(1));
        self.anchor = (Instant::now(), self.current as f64);
    }

    fn set_playing(&mut self, on: bool) {
        let n = self.prepared.as_ref().map_or(0, |p| p.count);
        if on && self.current + 1 >= n {
            self.current = 0;
        }
        self.playing = on && n > 0;
        self.anchor = (Instant::now(), self.current as f64);
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(job) = &mut self.job else { return };
        let mut done = None;
        while let Ok(msg) = job.rx.try_recv() {
            match msg {
                Msg::Status(s) => job.status = s,
                Msg::Progress(p) => job.progress = p,
                other => {
                    done = Some(other);
                    break;
                }
            }
        }
        ctx.request_repaint_after(Duration::from_millis(50));
        let Some(msg) = done else { return };
        let step = job.step;
        self.job = None;
        match msg {
            Msg::Prepared(p) => {
                self.prepared = Some(p);
                self.start_tracking();
            }
            Msg::Tracked(t) => {
                match (t.flights.first(), &self.prepared) {
                    (Some(f), Some(p)) => {
                        // show the shot: start a second before impact
                        self.seek(f.launch.saturating_sub(p.fps as usize));
                        self.set_playing(self.auto.is_none());
                    }
                    _ => self.notice = Some(Notice::Warn(t.note.clone())),
                }
                self.tracked = Some(t);
            }
            Msg::Exported(path) => {
                self.notice = Some(Notice::Good(format!("Saved {}", path.display())));
                self.exported = Some(path);
            }
            Msg::Error(e) => self.notice = Some(Notice::Error(e)),
            Msg::Cancelled => {
                if step == Step::Prepare {
                    self.prepared = None;
                }
            }
            Msg::Status(_) | Msg::Progress(_) => {}
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        // a video dropped on the window
        let dropped = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()));
        if let Some(p) = dropped {
            if !is_video(&p) {
                self.notice = Some(Notice::Error(format!("{} is not a video this app can open.", p.display())));
            } else if self.busy() {
                self.notice = Some(Notice::Warn("Please wait for the current step to finish (or cancel it) first.".into()));
            } else {
                self.open(p);
            }
        }
        let n = self.prepared.as_ref().map_or(0, |p| p.count);
        let (space, left, right, home, end, open, export, esc) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::Space),
                i.key_pressed(Key::ArrowLeft),
                i.key_pressed(Key::ArrowRight),
                i.key_pressed(Key::Home),
                i.key_pressed(Key::End),
                i.consume_key(Modifiers::COMMAND, Key::O),
                i.consume_key(Modifiers::COMMAND, Key::E),
                i.key_pressed(Key::Escape),
            )
        });
        if open && !self.busy() {
            self.pick_video();
        }
        if export && !self.busy() && self.has_shot() {
            self.export();
        }
        if esc && self.busy() {
            self.cancel();
        }
        if n == 0 {
            return;
        }
        if space {
            self.set_playing(!self.playing);
        }
        if left || right {
            self.playing = false;
            let c = self.current as isize + if right { 1 } else { -1 };
            self.seek(c.clamp(0, n as isize - 1) as usize);
        }
        if home {
            self.seek(0);
        }
        if end {
            self.seek(n - 1);
        }

    }

    fn tick(&mut self, ctx: &egui::Context) {
        let Some(p) = &self.prepared else { return };
        if !self.playing {
            return;
        }
        let pos = self.anchor.1 + self.anchor.0.elapsed().as_secs_f64() * p.fps * self.speed;
        if pos as usize >= p.count {
            if self.looping {
                self.anchor = (Instant::now(), 0.0);
                self.current = 0;
            } else {
                self.current = p.count - 1;
                self.playing = false;
            }
        } else {
            self.current = pos as usize;
        }
        ctx.request_repaint();
    }

    fn texture(&mut self, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        let p = self.prepared.as_ref()?;
        if self.texture.as_ref().is_none_or(|(i, _)| *i != self.current) {
            if let Ok(img) = image::open(p.preview(self.current)) {
                let img = img.to_rgba8();
                let size = [img.width() as usize, img.height() as usize];
                let c = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
                self.texture = Some((self.current, ctx.load_texture("frame", c, egui::TextureOptions::LINEAR)));
            }
        }
        self.texture.as_ref().map(|(_, t)| t.clone())
    }

    fn auto_shot(&mut self, ctx: &egui::Context) {
        let Some(a) = &mut self.auto else { return };
        ctx.request_repaint();
        if a.done.load(Ordering::Relaxed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if self.job.is_some() || (self.prepared.is_some() && self.tracked.is_none()) || a.requested {
            return;
        }
        if a.wait == 0 {
            if let Some(f) = self.tracked.as_ref().and_then(|t| t.flights.first()) {
                let k = f.pts.get(f.pts.len() * 2 / 3).map_or(f.launch, |p| p.0);
                self.current = k;
            }
        }
        a.wait += 1;
        if a.wait > 10 {
            a.requested = true;
            let (path, done) = (a.path.clone(), a.done.clone());
            ctx.request_screenshot(move |img| {
                let px: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_array()).collect();
                if let Some(buf) = image::RgbaImage::from_raw(img.resolution()[0] as u32, img.resolution()[1] as u32, px) {
                    let _ = buf.save(&path);
                }
                done.store(true, Ordering::Relaxed);
            });
        }
    }

    // ------------------------------------------------------------ layout

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Golf Tracer").size(19.0).strong().color(Color32::WHITE));
            ui.add_space(18.0);
            let idle = !self.busy();
            if ui.add_enabled(idle, big_button("Open video…", false)).on_hover_text("⌘O").clicked() {
                self.pick_video();
            }
            let can_export = idle && self.has_shot();
            if ui
                .add_enabled(can_export, big_button("Export video…", can_export))
                .on_hover_text("Save the video with the tracer and sound (⌘E)")
                .on_disabled_hover_text("Track a shot first")
                .clicked()
            {
                self.export();
            }
            if let Some(out) = self.exported.clone() {
                ui.add_space(6.0);
                if ui.button("Show in Finder").clicked() {
                    let _ = Command::new("open").arg("-R").arg(&out).spawn();
                }
                if ui.button("Play exported").clicked() {
                    let _ = Command::new("open").arg(&out).spawn();
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(p) = &self.prepared {
                    let name = p.video.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    ui.label(
                        RichText::new(format!("{} × {} · {:.0} fps · {:.1} s", p.size.0, p.size.1, p.fps, p.duration()))
                            .small()
                            .weak(),
                    );
                    ui.add(egui::Label::new(RichText::new(name).strong()).truncate());
                }
            });
        });

        if let Some(job) = &self.job {
            let (progress, status, step) = (job.progress, job.status.clone(), job.step);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let title = match step {
                    Step::Prepare => "Reading video",
                    Step::Track => "Tracking the shot",
                    Step::Export => "Exporting",
                };
                ui.add(egui::Spinner::new());
                ui.label(RichText::new(title).strong());
                let w = (ui.available_width() - 90.0).max(100.0);
                ui.add(egui::ProgressBar::new(progress).desired_width(w).text(status).fill(ACCENT.gamma_multiply(0.7)));
                if ui.button("Cancel").on_hover_text("Esc").clicked() {
                    self.cancel();
                }
            });
        }

        let mut dismiss = false;
        if let Some(n) = &self.notice {
            let (colour, text) = match n {
                Notice::Good(t) => (ACCENT, t),
                Notice::Warn(t) => (WARN, t),
                Notice::Error(t) => (ERROR, t),
            };
            ui.add_space(4.0);
            egui::Frame::new()
                .fill(colour.gamma_multiply(0.14))
                .stroke(Stroke::new(1.0, colour.gamma_multiply(0.6)))
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::Label::new(RichText::new(text).color(colour)).wrap());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("✕").clicked() {
                                dismiss = true;
                            }
                        });
                    });
                });
        }
        if dismiss {
            self.notice = None;
        }
    }

    fn side(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            section(ui, "Shot");
            match (&self.prepared, &self.tracked, &self.job) {
                (None, _, None) => {
                    ui.label(RichText::new("No video yet.").weak());
                }
                (_, _, Some(j)) if j.step != Step::Export => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new());
                        ui.label("Working…");
                    });
                }
                (Some(p), Some(t), _) if !t.flights.is_empty() => {
                    let f = &t.flights[0];
                    ui.label(RichText::new("✔ Shot found").color(ACCENT).strong())
                        .on_hover_text(if t.found_by_model { "Found with the ball detector" } else { "Found by the ball's colour only" });
                    let last = f.pts.last().map_or(f.launch, |l| l.0);
                    egui::Grid::new("shot").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                        ui.label(RichText::new("Impact").weak());
                        ui.label(format!("{:.2} s", f.launch as f64 / p.fps));
                        ui.end_row();
                        ui.label(RichText::new("Ball followed").weak());
                        ui.label(format!("{:.2} s ({} frames)", (last + 1 - f.launch) as f64 / p.fps, f.pts.len()));
                        ui.end_row();
                    });
                    ui.add_space(4.0);
                    let launch = f.launch;
                    if ui.button("Replay the shot").clicked() {
                        self.seek(launch.saturating_sub(p.fps as usize));
                        self.set_playing(true);
                    }
                }
                (Some(_), Some(t), _) => {
                    ui.label(RichText::new("No shot found").color(WARN).strong());
                    ui.add(egui::Label::new(RichText::new(&t.note).small()).wrap());
                    ui.add(
                        egui::Label::new(
                            RichText::new("Tip: film from behind or beside the golfer, with the ball on the ground in view before the swing.")
                                .small()
                                .weak(),
                        )
                        .wrap(),
                    );
                }
                _ => {
                    ui.label(RichText::new("Not tracked yet.").weak());
                }
            }

            section(ui, "Tracer");
            ui.horizontal_wrapped(|ui| {
                for (name, c) in PRESETS {
                    if swatch(ui, c, self.style.colour == c).on_hover_text(name).clicked() {
                        self.style.colour = c;
                    }
                }
                let mut c = Color32::from_rgb(self.style.colour[0], self.style.colour[1], self.style.colour[2]);
                if egui::color_picker::color_edit_button_srgba(ui, &mut c, egui::color_picker::Alpha::Opaque)
                    .on_hover_text("Any colour")
                    .changed()
                {
                    self.style.colour = [c.r(), c.g(), c.b()];
                }
            });
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.label("Width");
                ui.add(egui::Slider::new(&mut self.style.width, 2.0..=16.0).show_value(false));
            });
            ui.checkbox(&mut self.style.glow, "Glow");
            ui.checkbox(&mut self.style.ring, "Circle the ball");
            ui.add_space(2.0);
            ui.label(RichText::new("Line").weak());
            ui.radio_value(&mut self.style.full, false, "Grows with the ball");
            ui.radio_value(&mut self.style.full, true, "Whole path from impact");

            section(ui, "Ball");
            ui.add(
                egui::Label::new(
                    RichText::new("The ball is found automatically. If a shot is missed, tell it the ball's colour and track again.")
                        .small()
                        .weak(),
                )
                .wrap(),
            );
            ui.add_enabled_ui(!self.busy(), |ui| {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("colour")
                        .width(110.0)
                        .selected_text(match self.colour {
                            None => "Any colour",
                            Some(track::Colour::Yellow) => "Yellow",
                            Some(track::Colour::White) => "White",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.colour, None, "Any colour");
                            ui.selectable_value(&mut self.colour, Some(track::Colour::Yellow), "Yellow");
                            ui.selectable_value(&mut self.colour, Some(track::Colour::White), "White");
                        });
                    if ui.add_enabled(self.prepared.is_some(), egui::Button::new("Track again")).clicked() {
                        self.start_tracking();
                    }
                });
            });

            section(ui, "Keys");
            for (k, what) in [("Space", "play / pause"), ("← →", "one frame"), ("⌘O", "open video"), ("⌘E", "export"), ("Esc", "cancel")] {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(k).monospace().small());
                    ui.label(RichText::new(what).small().weak());
                });
            }
        });
    }

    fn transport(&mut self, ui: &mut egui::Ui) {
        let Some(p) = self.prepared.clone() else { return };
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            if ui.button("⏮").on_hover_text("Start (Home)").clicked() {
                self.seek(0);
            }
            if ui.button("◀").on_hover_text("Previous frame (←)").clicked() {
                self.playing = false;
                self.seek(self.current.saturating_sub(1));
            }
            let label = if self.playing { "⏸  Pause" } else { "▶  Play" };
            if ui.add(egui::Button::new(RichText::new(label).strong()).min_size(vec2(84.0, 0.0))).on_hover_text("Space").clicked() {
                self.set_playing(!self.playing);
            }
            if ui.button("▶").on_hover_text("Next frame (→)").clicked() {
                self.playing = false;
                self.seek(self.current + 1);
            }
            ui.add_space(6.0);
            let before = self.speed;
            egui::ComboBox::from_id_salt("speed")
                .width(64.0)
                .selected_text(speed_name(self.speed))
                .show_ui(ui, |ui| {
                    for s in [0.1, 0.25, 0.5, 1.0] {
                        ui.selectable_value(&mut self.speed, s, speed_name(s));
                    }
                })
                .response
                .on_hover_text("Playback speed");
            if self.speed != before {
                self.anchor = (Instant::now(), self.current as f64);
            }
            ui.toggle_value(&mut self.looping, "Loop");
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!("{:>5.2} / {:.2} s", self.current as f64 / p.fps, p.duration()))
                    .monospace()
                    .small(),
            );
            ui.add_space(6.0);
            self.timeline(ui, &p);
        });
        ui.add_space(2.0);
    }

    /// The scrub bar: the flight is shown in the tracer colour, impact as a tick.
    fn timeline(&mut self, ui: &mut egui::Ui, p: &Prepared) {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width().max(80.0), 28.0), Sense::click_and_drag());
        let painter = ui.painter_at(rect.expand(2.0));
        let n = p.count.max(2) as f32;
        let x = |k: usize| rect.left() + rect.width() * (k as f32 / (n - 1.0));
        let bar = Rect::from_min_max(pos2(rect.left(), rect.center().y - 3.0), pos2(rect.right(), rect.center().y + 3.0));
        painter.rect_filled(bar, 3.0, Color32::from_gray(60));
        painter.rect_filled(Rect::from_min_max(bar.min, pos2(x(self.current), bar.max.y)), 3.0, Color32::from_gray(150));
        let colour = Color32::from_rgb(self.style.colour[0], self.style.colour[1], self.style.colour[2]);
        if let Some(f) = self.tracked.as_ref().and_then(|t| t.flights.first()) {
            let end = f.pts.last().map_or(f.launch, |l| l.0);
            let r = Rect::from_min_max(pos2(x(f.launch), bar.min.y), pos2(x(end).max(x(f.launch) + 3.0), bar.max.y));
            painter.rect_filled(r, 2.0, colour.gamma_multiply(0.85));
            let tx = x(f.launch);
            painter.line_segment([pos2(tx, rect.top() + 2.0), pos2(tx, rect.bottom() - 2.0)], Stroke::new(2.0, colour));
            if resp.hovered() {
                resp.clone().on_hover_text(format!("Impact at {:.2} s", f.launch as f64 / p.fps));
            }
        }
        painter.circle_filled(pos2(x(self.current), rect.center().y), 7.0, Color32::WHITE);
        if let Some(pos) = resp.interact_pointer_pos() {
            if resp.dragged() || resp.clicked() {
                self.playing = false;
                let k = ((pos.x - rect.left()) / rect.width() * (n - 1.0)).round().max(0.0) as usize;
                self.seek(k);
            }
        }
    }

    fn viewer(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let area = ui.available_rect_before_wrap();
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());

        let Some(p) = self.prepared.clone() else {
            // nothing loaded: a drop target
            let painter = ui.painter();
            let zone = area.shrink(28.0);
            let colour = if hovering { ACCENT } else { Color32::from_gray(80) };
            painter.rect(
                zone,
                14.0,
                if hovering { ACCENT.gamma_multiply(0.08) } else { Color32::TRANSPARENT },
                Stroke::new(2.0, colour),
                egui::StrokeKind::Inside,
            );
            let c = zone.center();
            if self.busy() {
                painter.text(c - vec2(0.0, 10.0), egui::Align2::CENTER_CENTER, "Reading video…", egui::FontId::proportional(20.0), Color32::from_gray(200));
            } else {
                painter.text(c - vec2(0.0, 40.0), egui::Align2::CENTER_CENTER, "⛳", egui::FontId::proportional(44.0), colour);
                painter.text(c + vec2(0.0, 12.0), egui::Align2::CENTER_CENTER, "Drop a golf video here", egui::FontId::proportional(22.0), Color32::from_gray(225));
                painter.text(
                    c + vec2(0.0, 42.0),
                    egui::Align2::CENTER_CENTER,
                    "or press ⌘O. The ball should be on the ground, in view, before the swing.",
                    egui::FontId::proportional(14.0),
                    Color32::from_gray(140),
                );
                let b = Rect::from_center_size(c + vec2(0.0, 86.0), vec2(150.0, 34.0));
                if ui.put(b, big_button("Open video…", true)).clicked() {
                    self.pick_video();
                }
            }
            return;
        };

        let Some(tex) = self.texture(ctx) else { return };
        // fit the frame into the area, keeping its shape
        let (w, h) = (p.size.0 as f32, p.size.1 as f32);
        let avail = area.shrink(10.0);
        let scale = (avail.width() / w).min(avail.height() / h);
        let rect = Rect::from_center_size(avail.center(), vec2(w * scale, h * scale));
        let painter = ui.painter_at(area);
        painter.image(tex.id(), rect, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);

        if let Some(t) = &self.tracked {
            paint_tracer(&painter, rect, scale, w, &t.flights, self.current, &self.style);
        }
        if hovering {
            painter.rect_filled(area, 0.0, Color32::from_black_alpha(160));
            painter.text(area.center(), egui::Align2::CENTER_CENTER, "Drop to open this video", egui::FontId::proportional(22.0), ACCENT);
        }
        // click the picture to play / pause
        let resp = ui.interact(rect, ui.scope_id().with("frame"), Sense::click());
        if resp.clicked() {
            self.set_playing(!self.playing);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        self.keys(&ctx);
        self.tick(&ctx);
        self.auto_shot(&ctx);

        egui::Panel::top("toolbar")
            .frame(egui::Frame::new().fill(PANEL).inner_margin(egui::Margin::symmetric(14, 10)))
            .show(ui, |ui| self.toolbar(ui));
        if self.prepared.is_some() {
            egui::Panel::bottom("transport")
                .frame(egui::Frame::new().fill(PANEL).inner_margin(egui::Margin::symmetric(14, 8)))
                .show(ui, |ui| self.transport(ui));
        }
        egui::Panel::right("side")
            .resizable(false)
            .exact_size(270.0)
            .frame(egui::Frame::new().fill(PANEL).inner_margin(egui::Margin::symmetric(14, 10)))
            .show(ui, |ui| self.side(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(STAGE))
            .show(ui, |ui| self.viewer(ui, &ctx));
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.cancel();
        if let Some(p) = &self.prepared {
            let _ = std::fs::remove_dir_all(&p.dir);
        }
    }
}

/// The tracer, painted over the frame shown at `rect` (`scale` = screen px per picture px).
fn paint_tracer(painter: &egui::Painter, rect: Rect, scale: f32, img_w: f32, flights: &[track::Flight], k: usize, style: &Style) {
    let s = render::scene(flights, k, style);
    let lw = style.px(img_w);
    let colour = Color32::from_rgb(style.colour[0], style.colour[1], style.colour[2]);
    let map = |p: &track::P| rect.min + vec2(p.0 * scale, p.1 * scale);
    for path in &s.paths {
        let pts: Vec<Pos2> = path.iter().map(map).collect();
        if pts.len() < 2 {
            continue;
        }
        if style.glow {
            painter.add(egui::Shape::line(pts.clone(), Stroke::new(lw * render::GLOW_WIDTH * scale, colour.gamma_multiply(render::GLOW_ALPHA))));
        }
        painter.add(egui::Shape::line(pts.clone(), Stroke::new(lw * scale, colour)));
        for end in [pts[0], pts[pts.len() - 1]] {
            painter.circle_filled(end, lw * scale / 2.0, colour);
        }
    }
    let ring = Color32::from_rgb(render::RING[0], render::RING[1], render::RING[2]);
    for p in &s.rings {
        painter.circle_stroke(map(p), render::ring_radius(lw) * scale, Stroke::new((0.45 * lw).max(1.5) * scale, ring));
    }
}

fn speed_name(s: f64) -> String {
    if s >= 1.0 { "1×".into() } else { format!("{s}×") }
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(title.to_uppercase()).small().strong().color(Color32::from_gray(150)));
    ui.add_space(2.0);
}

fn big_button(text: &str, primary: bool) -> egui::Button<'_> {
    let b = egui::Button::new(RichText::new(text).size(14.5).strong()).min_size(vec2(0.0, 30.0)).corner_radius(7);
    if primary { b.fill(ACCENT.gamma_multiply(0.55)) } else { b }
}

fn swatch(ui: &mut egui::Ui, c: [u8; 3], selected: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    let colour = Color32::from_rgb(c[0], c[1], c[2]);
    let p = ui.painter();
    p.rect_filled(rect.shrink(3.0), 5.0, colour);
    if selected || resp.hovered() {
        p.rect_stroke(rect.shrink(0.5), 7.0, Stroke::new(if selected { 2.0 } else { 1.0 }, Color32::WHITE), egui::StrokeKind::Inside);
    }
    resp
}

fn setup_style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 7.0);
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.interact_size.y = 26.0;
        s.visuals.selection.bg_fill = ACCENT.gamma_multiply(0.6);
        s.visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        s.visuals.panel_fill = PANEL;
        s.visuals.window_corner_radius = CornerRadius::same(10);
        for w in [&mut s.visuals.widgets.inactive, &mut s.visuals.widgets.hovered, &mut s.visuals.widgets.active, &mut s.visuals.widgets.open] {
            w.corner_radius = CornerRadius::same(6);
        }
        s.visuals.slider_trailing_fill = true;
    });
}

fn is_video(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| VIDEO_TYPES.contains(&e.to_lowercase().as_str()))
}
