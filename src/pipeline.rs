//! The work behind the window, run on a background thread:
//!
//! 1. `prepare` – cut the video into frames (full size for tracking and export, small
//!    ones for smooth playback in the window).
//! 2. `track`   – find the shot and follow the ball (see `detector`, `ball`, `track`).
//! 3. `export`  – draw the tracer on every frame and encode an MP4, keeping the sound.
//!
//! Each step reports through a `Job` and stops early when it is cancelled.

use crate::{ball, detector, render, track};
use image::RgbImage;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
};

pub enum Msg {
    Status(String),
    Progress(f32),
    Prepared(Prepared),
    Tracked(Tracked),
    Exported(PathBuf),
    Error(String),
    Cancelled,
}

#[derive(Clone, Debug)]
pub struct Prepared {
    pub video: PathBuf,
    pub dir: PathBuf,
    pub count: usize,
    pub fps: f64,
    /// size of the full frames (after the video's rotation is applied)
    pub size: (u32, u32),
}

impl Prepared {
    pub fn raw(&self, i: usize) -> PathBuf {
        self.dir.join("raw").join(format!("{:06}.jpg", i + 1))
    }
    pub fn preview(&self, i: usize) -> PathBuf {
        self.dir.join("preview").join(format!("{:06}.jpg", i + 1))
    }
    pub fn duration(&self) -> f64 {
        self.count as f64 / self.fps
    }
}

#[derive(Clone, Debug)]
pub struct Tracked {
    pub flights: Vec<track::Flight>,
    pub note: String,
    pub found_by_model: bool,
}

/// Progress reporting and cancelling for one background step.
#[derive(Clone)]
pub struct Job {
    pub tx: Sender<Msg>,
    pub cancel: Arc<AtomicBool>,
}

impl Job {
    pub fn status(&self, s: impl Into<String>) {
        let _ = self.tx.send(Msg::Status(s.into()));
    }
    pub fn progress(&self, p: f32) {
        let _ = self.tx.send(Msg::Progress(p.clamp(0.0, 1.0)));
    }
    /// `Err` once the user pressed Cancel.
    pub fn check(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::Relaxed) { Err(CANCELLED.into()) } else { Ok(()) }
    }
    /// Runs `f` and sends its result (or the error) as the final message.
    pub fn finish<T>(&self, r: Result<T, String>, ok: impl FnOnce(T) -> Msg) {
        let _ = self.tx.send(match r {
            Ok(v) => ok(v),
            Err(e) if e == CANCELLED => Msg::Cancelled,
            Err(e) => Msg::Error(e),
        });
    }
}

const CANCELLED: &str = "cancelled";

/// Folder for this program's working files; `n` tells videos apart.
pub fn work_dir(n: usize) -> PathBuf {
    std::env::temp_dir().join("golf-tracer").join(format!("{}-{n}", std::process::id()))
}

fn tool(name: &str) -> Command {
    let mut c = Command::new(name);
    // apps started from Finder get a minimal PATH without Homebrew
    if let Ok(path) = std::env::var("PATH") {
        c.env("PATH", format!("{path}:/opt/homebrew/bin:/usr/local/bin"));
    }
    c.stdin(Stdio::null());
    c
}

fn missing(name: &str, e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        format!("{name} is not installed. Install it with: brew install ffmpeg")
    } else {
        format!("could not start {name}: {e}")
    }
}

// ---------------------------------------------------------------- 1. prepare

pub fn prepare(video: &Path, dir: PathBuf, job: &Job) -> Result<Prepared, String> {
    let fps = probe_fps(video)?;
    let expected = probe_frames(video, fps);
    let _ = fs::remove_dir_all(&dir);
    for d in ["raw", "preview"] {
        fs::create_dir_all(dir.join(d)).map_err(|e| e.to_string())?;
    }

    job.status("Reading video...");
    // one pass, two outputs: every frame at full size, and small copies to play back
    let mut child = tool("ffmpeg")
        .args(["-v", "error", "-nostats", "-progress", "pipe:1", "-i"])
        .arg(video)
        .args(["-map", "0:v:0", "-fps_mode", "passthrough", "-q:v", "2"])
        .arg(dir.join("raw/%06d.jpg"))
        .args(["-map", "0:v:0", "-fps_mode", "passthrough", "-q:v", "4", "-vf", "scale=-2:'min(960,ih)'"])
        .arg(dir.join("preview/%06d.jpg"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| missing("ffmpeg", e))?;
    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if let Some(n) = line.strip_prefix("frame=").and_then(|v| v.trim().parse::<usize>().ok()) {
                job.progress(n as f32 / expected.max(1) as f32);
            }
            if job.check().is_err() {
                let _ = child.kill();
                break;
            }
        }
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    job.check()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("ffmpeg could not read this video. {}", err.lines().next().unwrap_or("")));
    }

    let count = fs::read_dir(dir.join("raw")).map_err(|e| e.to_string())?.count();
    if count == 0 {
        return Err("no frames found in this video".into());
    }
    let size = image::image_dimensions(dir.join("raw/000001.jpg")).map_err(|e| e.to_string())?;
    Ok(Prepared { video: video.to_path_buf(), dir, count, fps, size })
}

fn probe(video: &Path, entries: &str) -> Result<String, String> {
    let o = tool("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", entries, "-of", "csv=p=0"])
        .arg(video)
        .output()
        .map_err(|e| missing("ffprobe", e))?;
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn probe_fps(video: &Path) -> Result<f64, String> {
    let s = probe(video, "stream=avg_frame_rate")?;
    let s = s.lines().next().unwrap_or("");
    let (n, d) = s.split_once('/').unwrap_or((s, "1"));
    let (n, d): (f64, f64) = (n.parse().unwrap_or(0.0), d.parse().unwrap_or(1.0));
    if d > 0.0 && n > 0.0 {
        return Ok(n / d);
    }
    let s = probe(video, "stream=r_frame_rate")?;
    let (n, d) = s.split_once('/').unwrap_or((&s, "1"));
    let (n, d): (f64, f64) = (n.parse().unwrap_or(30.0), d.parse().unwrap_or(1.0));
    Ok(if d > 0.0 && n > 0.0 { n / d } else { 30.0 })
}

/// roughly how many frames the video has (only used for the progress bar)
fn probe_frames(video: &Path, fps: f64) -> usize {
    if let Ok(n) = probe(video, "stream=nb_frames").map(|s| s.lines().next().unwrap_or("").parse::<usize>()) {
        if let Ok(n) = n {
            return n;
        }
    }
    let d = tool("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"])
        .arg(video)
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<f64>().ok())
        .unwrap_or(10.0);
    (d * fps) as usize
}

// ---------------------------------------------------------------- 2. track

/// Finds the shot: returns the flight(s) and a note for the user.
///
/// With the model: it finds the golfer and the ball resting near their feet, the frame
/// where that ball leaves its spot, and follows the ball from there using colour and
/// motion. Without the model (or if it finds no shot) the colour-only search is used.
pub fn track(p: &Prepared, colour: Option<track::Colour>, job: &Job) -> Result<Tracked, String> {
    let debug = std::env::var_os("GOLF_DEBUG").is_some();
    let total = p.count;
    let files: Vec<PathBuf> = (0..total).map(|i| p.raw(i)).collect();
    let load = |f: &PathBuf| image::open(f).map(|i| i.to_rgb8()).map_err(|e| e.to_string());

    job.status("Loading the ball detector...");
    let detector = detector::shared();
    if let Err(e) = &detector {
        eprintln!("ball detector unavailable, using colour only: {e}");
    }

    // pass 1: ball-coloured blobs and moving blobs in every frame; every third frame
    // the model looks for the golfer and for balls around their feet.
    let colours: Vec<track::Colour> = match colour {
        Some(c) => vec![c],
        None => vec![track::Colour::Yellow, track::Colour::White],
    };
    let mut by_colour: Vec<Vec<Vec<track::Blob>>> = vec![Vec::with_capacity(total); colours.len()];
    let mut moving: Vec<Vec<track::Blob>> = Vec::with_capacity(total);
    let mut ball_dets: Vec<(usize, detector::Det)> = Vec::new();
    let (w, h) = (p.size.0 as f32, p.size.1 as f32);
    let mut prev: Option<RgbImage> = None;
    let mut cur = load(&files[0])?;
    for i in 0..total {
        job.check()?;
        let next = if i + 1 < total { Some(load(&files[i + 1])?) } else { None };
        for (list, &c) in by_colour.iter_mut().zip(&colours) {
            list.push(track::detect(&cur, c));
        }
        moving.push(match (&prev, &next) {
            (Some(p), Some(n)) => track::motion(p, &cur, n),
            _ => Vec::new(),
        });
        if i % 3 == 0 {
            if let Ok(m) = &detector {
                let mut m = m.lock().map_err(|e| e.to_string())?;
                if let Some(g) = m.golfer(&cur)? {
                    ball_dets.extend(m.balls_near(&cur, &g)?.into_iter().map(|d| (i, d)));
                }
            }
        }
        if i % 4 == 0 {
            job.progress(0.8 * (i + 1) as f32 / total as f32);
            job.status(format!("Looking for the ball: frame {} of {}", i + 1, total));
        }
        prev = Some(std::mem::replace(&mut cur, next.unwrap_or_else(|| RgbImage::new(1, 1))));
    }

    // pass 2: when did each resting ball leave its spot?
    let mut cands = ball::candidates(&ball_dets);
    cands.truncate(4);
    if debug {
        eprintln!("ball candidates: {cands:?}");
    }
    let mut flights = Vec::new();
    if !cands.is_empty() {
        job.status("Finding the moment of impact...");
        let mut watches: Vec<ball::Watch> = Vec::new();
        for c in cands {
            let img = load(&files[c.best_frame])?;
            watches.push(ball::Watch::new(c, &img));
        }
        for (i, f) in files.iter().enumerate() {
            job.check()?;
            let img = load(f)?;
            for wch in &mut watches {
                wch.push(&img);
            }
            if i % 8 == 0 {
                job.progress(0.8 + 0.15 * (i + 1) as f32 / total as f32);
            }
        }
        job.status("Following the ball...");
        for wch in &watches {
            let launch = wch.launch();
            // every blob that could be the ball in flight: anything that moved, and
            // for a yellow ball anything yellow. (Not for a white one: in most scenes
            // sky between leaves, shirts and sand are white too, and only add noise.)
            let ball_colour = wch.colour();
            let all: Vec<Vec<track::Blob>> = (0..total)
                .map(|i| {
                    let mut v = moving[i].clone();
                    for (list, &c) in by_colour.iter().zip(&colours) {
                        if Some(c) == ball_colour && c == track::Colour::Yellow {
                            v.extend(list[i].iter().copied());
                        }
                    }
                    v
                })
                .collect();
            if debug {
                let d: Vec<String> = wch.diff.iter().map(|d| format!("{d:.0}")).collect();
                eprintln!("candidate at {:?} ({ball_colour:?}): launch after frame {launch:?}\n  diff {}", wch.cand.p, d.join(" "));
            }
            let Some(t) = launch else { continue };
            // the model can still see the ball for a few frames after the hit
            let mut anchors: Vec<(usize, track::P)> = Vec::new();
            if let Ok(m) = &detector {
                let mut m = m.lock().map_err(|e| e.to_string())?;
                for k in t + 1..(t + 6).min(total) {
                    let img = load(&files[k])?;
                    anchors.extend(m.balls_rising(&img, wch.cand.p, wch.cand.size)?.iter().map(|d| (k, d.centre())));
                }
            }
            if debug {
                eprintln!("  anchors: {anchors:?}");
            }
            let area = (0.785 * wch.cand.size * wch.cand.size) as usize;
            if let Some(f) = track::plan_from(&all, wch.cand.p, area.max(10), t, &anchors, w, h) {
                if debug {
                    eprintln!("  flight: {:?}", f.pts);
                }
                flights.push(f);
            }
        }
        // one shot per video; keep the longest
        flights.sort_by(|a, b| b.pts.len().cmp(&a.pts.len()));
        flights.truncate(1);
    }
    job.progress(1.0);
    if !flights.is_empty() {
        return Ok(Tracked { flights, note: "Shot found.".into(), found_by_model: true });
    }

    // fallback: colour only. Auto tries yellow first, and white only if no yellow shot
    // was found (white matches shirts, clubs and clouds, so it is the less certain one).
    for (b, &c) in by_colour.iter().zip(&colours) {
        let f = track::plan(b, w, h);
        if !f.is_empty() {
            return Ok(Tracked { flights: f, note: format!("Shot found by colour ({c:?} ball)."), found_by_model: false });
        }
    }
    let why = if detector.is_err() {
        " The ball detector model is missing (run scripts/download-model.sh)."
    } else {
        " The ball must be visible on the ground before the hit, and the golfer in the picture."
    };
    Ok(Tracked { flights: Vec::new(), note: format!("No shot found.{why}"), found_by_model: false })
}

// ---------------------------------------------------------------- 3. export

pub fn export(p: &Prepared, flights: &[track::Flight], style: &render::Style, out: &Path, job: &Job) -> Result<PathBuf, String> {
    job.status("Drawing the tracer and saving the video...");
    let (w, h) = p.size;
    // x264 needs an even width and height
    let (ew, eh) = (w + w % 2, h + h % 2);
    let mut child = tool("ffmpeg")
        .args(["-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{w}x{h}")])
        .args(["-framerate", &p.fps.to_string(), "-i", "-"])
        .arg("-i")
        .arg(&p.video)
        .args(["-map", "0:v", "-map", "1:a?", "-vf", &format!("pad={ew}:{eh}")])
        .args(["-c:v", "libx264", "-preset", "medium", "-crf", "18", "-pix_fmt", "yuv420p"])
        .args(["-c:a", "aac", "-b:a", "160k", "-shortest", "-movflags", "+faststart"])
        .arg(out)
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| missing("ffmpeg", e))?;
    let mut stdin = child.stdin.take().ok_or("ffmpeg has no input")?;
    let mut result = Ok(());
    for i in 0..p.count {
        if let Err(e) = job.check() {
            result = Err(e);
            break;
        }
        let mut img = image::open(p.raw(i)).map_err(|e| e.to_string())?.to_rgb8();
        if img.dimensions() != (w, h) {
            img = image::imageops::resize(&img, w, h, image::imageops::FilterType::Triangle);
        }
        render::draw(&mut img, flights, i, style);
        if let Err(e) = stdin.write_all(img.as_raw()) {
            result = Err(format!("ffmpeg stopped: {e}"));
            break;
        }
        if i % 4 == 0 {
            job.progress((i + 1) as f32 / p.count as f32);
        }
    }
    drop(stdin);
    if result.is_err() {
        let _ = child.kill();
    }
    let o = child.wait_with_output().map_err(|e| e.to_string())?;
    if result.is_err() {
        let _ = fs::remove_file(out);
    }
    result?;
    if !o.status.success() {
        let err = String::from_utf8_lossy(&o.stderr);
        return Err(format!("ffmpeg could not save the video. {}", err.lines().next().unwrap_or("")));
    }
    Ok(out.to_path_buf())
}

pub fn tracked_name(video: &Path) -> PathBuf {
    video.with_file_name(format!("{}_tracked.mp4", video.file_stem().and_then(|s| s.to_str()).unwrap_or("golf")))
}
