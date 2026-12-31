mod app;
mod ball;
mod detector;
mod pipeline;
mod render;
mod track;

use eframe::egui;
use pipeline::{Job, Msg};
use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool, mpsc},
    thread,
};

/// `golf-tracer <video> [output.mp4]`: process without the window, print progress,
/// write the traced video (default: `<video>_tracked.mp4` next to the input).
fn cli(video: PathBuf, out: Option<PathBuf>) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    let job = Job { tx, cancel: Arc::new(AtomicBool::new(false)) };
    let printer = thread::spawn(move || {
        let mut last = String::new();
        for msg in rx {
            if let Msg::Status(s) = msg {
                if !s.contains(" of ") && s != last {
                    eprintln!("{s}");
                    last = s;
                }
            }
        }
    });
    let dir = pipeline::work_dir(0);
    let result = (|| {
        let p = pipeline::prepare(&video, dir.clone(), &job)?;
        let t = pipeline::track(&p, None, &job)?;
        eprintln!("{} frames. {}", p.count, t.note);
        let out = out.unwrap_or_else(|| pipeline::tracked_name(&video));
        pipeline::export(&p, &t.flights, &render::Style::default(), &out, &job)
    })();
    drop(job);
    let _ = printer.join();
    let _ = std::fs::remove_dir_all(&dir);
    eprintln!("Video saved: {}", result?.display());
    Ok(())
}

fn main() -> eframe::Result {
    let mut args = std::env::args_os().skip(1);
    if let Some(video) = args.next() {
        if let Err(e) = cli(video.into(), args.next().map(PathBuf::from)) {
            eprintln!("Error: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1240.0, 820.0])
            .with_min_inner_size([820.0, 560.0])
            .with_drag_and_drop(true)
            .with_title("Golf Tracer"),
        ..Default::default()
    };
    eframe::run_native("Golf Tracer", opts, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
