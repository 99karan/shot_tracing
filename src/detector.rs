//! Object detector (YOLOX-M, COCO, run through ONNX Runtime).
//!
//! Used to find the golfer ("person") and the ball before it is hit ("sports ball").
//! A ball in flight is only a few blurred pixels, far too small for this model, so the
//! flight itself is still followed by `track`.
//!
//! The model file is not in git: `scripts/download-model.sh` fetches it into `models/`.

use image::RgbImage;
use ort::session::Session;
use ort::value::Tensor;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

pub const PERSON: usize = 0;
pub const SPORTS_BALL: usize = 32;
pub const MODEL_FILE: &str = "yolox_m.onnx";

/// YOLOX input size (square)
const SIZE: usize = 640;

#[derive(Clone, Copy, Debug)]
pub struct Det {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub score: f32,
    pub class: usize,
}

impl Det {
    pub fn centre(&self) -> (f32, f32) {
        ((self.x0 + self.x1) / 2.0, (self.y0 + self.y1) / 2.0)
    }
    pub fn w(&self) -> f32 {
        self.x1 - self.x0
    }
    pub fn h(&self) -> f32 {
        self.y1 - self.y0
    }
}

pub struct Detector {
    session: Session,
}

/// ONNX Runtime allows only one environment per process, and loading the model takes a
/// few seconds, so it is loaded once and shared by every run.
static DETECTOR: OnceLock<Result<Mutex<Detector>, String>> = OnceLock::new();

pub fn shared() -> Result<&'static Mutex<Detector>, String> {
    DETECTOR.get_or_init(|| Detector::load().map(Mutex::new)).as_ref().map_err(|e| e.clone())
}

/// `$GOLF_TRACER_MODEL`, else `models/` next to the executable (or in the app bundle's
/// Resources), else `models/` in the source tree this was built from.
pub fn model_path() -> Option<PathBuf> {
    let mut c: Vec<PathBuf> = Vec::new();
    if let Some(p) = std::env::var_os("GOLF_TRACER_MODEL") {
        c.push(p.into());
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.to_path_buf())) {
        c.push(dir.join("models").join(MODEL_FILE));
        c.push(dir.join("../Resources/models").join(MODEL_FILE));
    }
    c.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("models").join(MODEL_FILE));
    c.into_iter().find(|p| p.is_file())
}

impl Detector {
    fn load() -> Result<Self, String> {
        let path = model_path()
            .ok_or_else(|| format!("model {MODEL_FILE} not found (run scripts/download-model.sh)"))?;
        let env = ort::init().with_name("golf-tracer").build().map_err(|e| e.to_string())?;
        let session = Session::builder(&env)
            .and_then(|mut b| b.commit_from_file(&path))
            .map_err(|e| format!("could not load {}: {e}", path.display()))?;
        Ok(Self { session })
    }

    /// Runs the model on the region `roi` = (x, y, w, h) of `img`, scaled to fit 640x640
    /// (so a small region is zoomed in). Boxes come back in full-image coordinates.
    pub fn detect(
        &mut self,
        img: &RgbImage,
        roi: (u32, u32, u32, u32),
        min_score: f32,
        classes: &[usize],
    ) -> Result<Vec<Det>, String> {
        let s = SIZE;
        let (rx, ry, rw, rh) = roi;
        let r = (s as f32 / rw as f32).min(s as f32 / rh as f32);
        let (nw, nh) = (((rw as f32) * r).round() as usize, ((rh as f32) * r).round() as usize);
        let crop = image::imageops::crop_imm(img, rx, ry, rw, rh).to_image();
        let resized =
            image::imageops::resize(&crop, nw as u32, nh as u32, image::imageops::FilterType::Triangle);
        // YOLOX: BGR, 0..255, padded with grey 114 at the right / bottom
        let mut data = vec![114f32; 3 * s * s];
        for (x, y, p) in resized.enumerate_pixels() {
            let i = y as usize * s + x as usize;
            data[i] = p[2] as f32;
            data[s * s + i] = p[1] as f32;
            data[2 * s * s + i] = p[0] as f32;
        }
        let input = Tensor::from_array(([1usize, 3, s, s], data.into_boxed_slice())).map_err(|e| e.to_string())?;
        let out = self.session.run(ort::inputs![input]).map_err(|e| e.to_string())?;
        let (shape, o) = out[0].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        let c = shape[2] as usize; // 5 + 80 classes

        // raw head output: decode the grid of each stride
        let mut dets = Vec::new();
        let mut idx = 0;
        for stride in [8usize, 16, 32] {
            let g = s / stride;
            for gy in 0..g {
                for gx in 0..g {
                    let row = &o[idx * c..(idx + 1) * c];
                    idx += 1;
                    let obj = row[4];
                    if obj < min_score {
                        continue;
                    }
                    for &cl in classes {
                        let score = obj * row[5 + cl];
                        if score < min_score {
                            continue;
                        }
                        let cx = (row[0] + gx as f32) * stride as f32;
                        let cy = (row[1] + gy as f32) * stride as f32;
                        let (w, h) = (row[2].exp() * stride as f32, row[3].exp() * stride as f32);
                        dets.push(Det {
                            x0: (cx - w / 2.0) / r + rx as f32,
                            y0: (cy - h / 2.0) / r + ry as f32,
                            x1: (cx + w / 2.0) / r + rx as f32,
                            y1: (cy + h / 2.0) / r + ry as f32,
                            score,
                            class: cl,
                        });
                    }
                }
            }
        }
        Ok(nms(dets, 0.45))
    }

    /// The golfer: the biggest person in the frame.
    pub fn golfer(&mut self, img: &RgbImage) -> Result<Option<Det>, String> {
        let p = self.detect(img, (0, 0, img.width(), img.height()), 0.3, &[PERSON])?;
        Ok(p.into_iter().max_by(|a, b| (a.w() * a.h()).total_cmp(&(b.w() * b.h()))))
    }

    /// Balls in the area around the golfer's feet, where the ball sits before the hit.
    /// The area is cut into overlapping 480 px tiles, so a 20 px ball is seen a bit
    /// zoomed in (the model misses balls that small in a whole 1080p frame).
    pub fn balls_near(&mut self, img: &RgbImage, golfer: &Det) -> Result<Vec<Det>, String> {
        let (w, h) = (img.width() as f32, img.height() as f32);
        let ph = golfer.h();
        let x0 = (golfer.x0 - 0.6 * ph).max(0.0) as u32;
        let x1 = (golfer.x1 + 0.6 * ph).min(w) as u32;
        let y0 = (golfer.y1 - 0.35 * ph).max(0.0) as u32;
        let y1 = (golfer.y1 + 0.15 * ph).min(h) as u32;
        let tile = 480.min(img.width()).min(img.height());
        let mut out = Vec::new();
        for roi in tiles(x0, y0, x1, y1, tile) {
            out.extend(self.detect(img, roi, 0.15, &[SPORTS_BALL])?);
        }
        // a ball is small next to the golfer (this drops footballs, bags, heads...)
        out.retain(|d| d.w() < 0.06 * ph && d.h() < 0.06 * ph);
        Ok(nms(out, 0.3))
    }

    /// Balls just after the hit, while they are still big enough for the model:
    /// searched in the area above the resting spot `rest` (ball diameter `size`).
    pub fn balls_rising(&mut self, img: &RgbImage, rest: (f32, f32), size: f32) -> Result<Vec<Det>, String> {
        let (w, h) = (img.width() as f32, img.height() as f32);
        let reach = 0.3 * h;
        let x0 = (rest.0 - reach).max(0.0) as u32;
        let x1 = (rest.0 + reach).min(w) as u32;
        let y0 = (rest.1 - 1.5 * reach).max(0.0) as u32;
        let y1 = rest.1.min(h) as u32;
        let tile = 480.min(img.width()).min(img.height());
        let mut out = Vec::new();
        for roi in tiles(x0, y0, x1, y1, tile) {
            out.extend(self.detect(img, roi, 0.3, &[SPORTS_BALL])?);
        }
        out.retain(|d| {
            let c = d.centre();
            // never bigger than at rest, and already clearly up in the air (a white
            // shoe at the golfer's feet can look like a ball to the model)
            d.w() <= 1.6 * size && d.h() <= 1.6 * size && c.1 < rest.1 - 2.0 * size
        });
        Ok(nms(out, 0.3))
    }
}

/// Overlapping `t` x `t` tiles covering the box (x0, y0)-(x1, y1).
fn tiles(x0: u32, y0: u32, x1: u32, y1: u32, t: u32) -> Vec<(u32, u32, u32, u32)> {
    let (w, h) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let n = |len: u32| ((len as f32 / (t as f32 * 0.75)).ceil() as u32).max(1);
    let pos = |start: u32, len: u32, i: u32, k: u32| {
        if k == 1 || len <= t { start } else { start + (len - t) * i / (k - 1) }
    };
    let (nx, ny) = (n(w), n(h));
    let mut out = Vec::new();
    for j in 0..ny {
        for i in 0..nx {
            out.push((pos(x0, w, i, nx), pos(y0, h, j, ny), t.min(w), t.min(h)));
        }
    }
    out
}

fn iou(a: &Det, b: &Det) -> f32 {
    let ix = (a.x1.min(b.x1) - a.x0.max(b.x0)).max(0.0);
    let iy = (a.y1.min(b.y1) - a.y0.max(b.y0)).max(0.0);
    let i = ix * iy;
    let u = a.w() * a.h() + b.w() * b.h() - i;
    if u <= 0.0 { 0.0 } else { i / u }
}

fn nms(mut d: Vec<Det>, thr: f32) -> Vec<Det> {
    d.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut keep: Vec<Det> = Vec::new();
    for x in d {
        if !keep.iter().any(|k| k.class == x.class && iou(k, &x) > thr) {
            keep.push(x);
        }
    }
    keep
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_cover_the_area() {
        let t = tiles(100, 1300, 1080, 1750, 480);
        assert!(t.iter().all(|&(x, y, w, h)| x >= 100 && y >= 1300 && x + w <= 1080 && y + h <= 1750));
        assert!(t.iter().any(|&(x, _, _, _)| x == 100));
        assert!(t.iter().any(|&(x, _, w, _)| x + w == 1080));
        assert!(tiles(0, 0, 0, 10, 480).is_empty());
    }
}
