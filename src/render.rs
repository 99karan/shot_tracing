//! Drawing the ball's path (the "tracer").
//!
//! `scene` decides *what* is shown in a frame (shared by the on-screen preview, which
//! paints it with egui, and the exported video); `draw` paints it into a frame with
//! smooth (anti-aliased) edges.

use crate::track::{Flight, P, dist};
use image::RgbImage;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Style {
    pub colour: [u8; 3],
    /// line width, in thousandths of the picture's width
    pub width: f32,
    /// a soft halo around the line, so it stands out on any background
    pub glow: bool,
    /// a ring around the ball while it is tracked (and on the tee before the hit)
    pub ring: bool,
    /// show the whole path as soon as the ball is hit, instead of growing with the ball
    pub full: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self { colour: [255, 59, 48], width: 6.0, glow: true, ring: true, full: false }
    }
}

impl Style {
    /// line width in pixels for a picture `img_w` pixels wide
    pub fn px(&self, img_w: f32) -> f32 {
        (self.width * img_w / 1000.0).max(1.5)
    }
}

pub const RING: [u8; 3] = [255, 255, 255];
pub const GLOW_WIDTH: f32 = 2.8;
pub const GLOW_ALPHA: f32 = 0.33;

/// What is shown in one frame, in picture coordinates.
#[derive(Default, Debug)]
pub struct Scene {
    /// smooth lines (already sampled along the curve)
    pub paths: Vec<Vec<P>>,
    /// balls to circle
    pub rings: Vec<P>,
}

/// Frames before the hit during which the ball on the tee is circled.
const RING_BEFORE: usize = 90;

pub fn scene(flights: &[Flight], k: usize, style: &Style) -> Scene {
    let mut s = Scene::default();
    for f in flights {
        if k < f.launch {
            if style.ring && f.launch - k <= RING_BEFORE {
                s.rings.push(f.rest);
            }
            continue;
        }
        let mut pts = vec![f.rest];
        pts.extend(f.pts.iter().filter(|(fk, _)| style.full || *fk <= k).map(|(_, p)| *p));
        s.paths.push(curve(&pts));
        if style.ring {
            if let Some((_, p)) = f.pts.iter().find(|(fk, _)| *fk == k) {
                s.rings.push(*p);
            }
        }
    }
    s
}

/// Smooth (Catmull-Rom) curve through the points, sampled about every 3 pixels.
pub fn curve(pts: &[P]) -> Vec<P> {
    if pts.len() < 2 {
        return pts.to_vec();
    }
    let at = |i: isize| pts[i.clamp(0, pts.len() as isize - 1) as usize];
    let mut out = vec![pts[0]];
    for i in 0..pts.len() - 1 {
        let (p0, p1, p2, p3) = (at(i as isize - 1), at(i as isize), at(i as isize + 1), at(i as isize + 2));
        let steps = (dist(p1, p2) / 3.0).ceil().max(1.0) as usize;
        for s in 1..=steps {
            let u = s as f32 / steps as f32;
            let f = |a: f32, b: f32, c: f32, d: f32| {
                0.5 * (2.0 * b
                    + (-a + c) * u
                    + (2.0 * a - 5.0 * b + 4.0 * c - d) * u * u
                    + (-a + 3.0 * b - 3.0 * c + d) * u * u * u)
            };
            out.push((f(p0.0, p1.0, p2.0, p3.0), f(p0.1, p1.1, p2.1, p3.1)));
        }
    }
    out
}

/// Paints frame `k`'s tracer into `img`.
pub fn draw(img: &mut RgbImage, flights: &[Flight], k: usize, style: &Style) {
    let s = scene(flights, k, style);
    let w = style.px(img.width() as f32);
    for path in &s.paths {
        if style.glow {
            stroke(img, path, w * GLOW_WIDTH, style.colour, GLOW_ALPHA);
        }
        stroke(img, path, w, style.colour, 1.0);
    }
    for &p in &s.rings {
        ring(img, p, ring_radius(w), (0.45 * w).max(1.5), RING);
    }
}

pub fn ring_radius(line_w: f32) -> f32 {
    2.2 * line_w + 6.0
}

fn blend(img: &mut RgbImage, x: u32, y: u32, c: [u8; 3], a: f32) {
    let p = img.get_pixel_mut(x, y);
    for i in 0..3 {
        p.0[i] = (p.0[i] as f32 * (1.0 - a) + c[i] as f32 * a).round() as u8;
    }
}

fn seg_dist(p: P, a: P, b: P) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 == 0.0 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0) };
    dist(p, (a.0 + t * dx, a.1 + t * dy))
}

/// A `width` wide line along `path` with round ends, blended at `alpha`.
/// Each pixel is painted once (by its best coverage), so overlapping segments
/// don't make the line blotchy.
fn stroke(img: &mut RgbImage, path: &[P], width: f32, c: [u8; 3], alpha: f32) {
    if path.is_empty() {
        return;
    }
    let r = width / 2.0;
    let (iw, ih) = (img.width() as i32, img.height() as i32);
    let pad = r + 2.0;
    let x0 = (path.iter().map(|p| p.0).fold(f32::MAX, f32::min) - pad).floor().max(0.0) as i32;
    let y0 = (path.iter().map(|p| p.1).fold(f32::MAX, f32::min) - pad).floor().max(0.0) as i32;
    let x1 = ((path.iter().map(|p| p.0).fold(f32::MIN, f32::max) + pad).ceil() as i32).min(iw - 1);
    let y1 = ((path.iter().map(|p| p.1).fold(f32::MIN, f32::max) + pad).ceil() as i32).min(ih - 1);
    if x1 < x0 || y1 < y0 {
        return;
    }
    let bw = (x1 - x0 + 1) as usize;
    let mut cover = vec![0f32; bw * (y1 - y0 + 1) as usize];
    let segs: Vec<(P, P)> = if path.len() == 1 { vec![(path[0], path[0])] } else { path.windows(2).map(|w| (w[0], w[1])).collect() };
    for (a, b) in segs {
        let sx0 = ((a.0.min(b.0) - pad).floor() as i32).max(x0);
        let sx1 = ((a.0.max(b.0) + pad).ceil() as i32).min(x1);
        let sy0 = ((a.1.min(b.1) - pad).floor() as i32).max(y0);
        let sy1 = ((a.1.max(b.1) + pad).ceil() as i32).min(y1);
        for y in sy0..=sy1 {
            for x in sx0..=sx1 {
                let v = (r + 0.5 - seg_dist((x as f32, y as f32), a, b)).clamp(0.0, 1.0);
                let i = (y - y0) as usize * bw + (x - x0) as usize;
                if v > cover[i] {
                    cover[i] = v;
                }
            }
        }
    }
    for (i, &v) in cover.iter().enumerate() {
        if v > 0.0 {
            let (x, y) = (x0 + (i % bw) as i32, y0 + (i / bw) as i32);
            blend(img, x as u32, y as u32, c, v * alpha);
        }
    }
}

fn ring(img: &mut RgbImage, p: P, radius: f32, thick: f32, c: [u8; 3]) {
    let reach = (radius + thick).ceil() as i32 + 1;
    let (cx, cy) = (p.0.round() as i32, p.1.round() as i32);
    for y in (cy - reach).max(0)..=(cy + reach).min(img.height() as i32 - 1) {
        for x in (cx - reach).max(0)..=(cx + reach).min(img.width() as i32 - 1) {
            let d = dist((x as f32, y as f32), p);
            let v = (thick / 2.0 + 0.5 - (d - radius).abs()).clamp(0.0, 1.0);
            if v > 0.0 {
                blend(img, x as u32, y as u32, c, v);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    fn flight() -> Flight {
        Flight { rest: (50.0, 180.0), launch: 10, pts: (10..20).map(|k| (k, (50.0 + 10.0 * (k - 9) as f32, 180.0 - 15.0 * (k - 9) as f32))).collect() }
    }

    fn style() -> Style {
        Style { glow: false, ring: false, ..Style::default() }
    }

    #[test]
    fn nothing_before_the_hit_but_the_ring_on_the_tee() {
        let f = [flight()];
        assert!(scene(&f, 5, &style()).paths.is_empty());
        let s = scene(&f, 5, &Style::default());
        assert_eq!(s.rings, vec![(50.0, 180.0)]);
    }

    #[test]
    fn line_grows_with_the_ball_and_stays_after_it_is_lost() {
        let f = [flight()];
        let end = |k| *scene(&f, k, &style()).paths[0].last().unwrap();
        assert!(dist(end(12), (80.0, 135.0)) < 0.01);
        // after the last tracked frame the whole line stays on screen
        assert!(dist(end(19), (150.0, 30.0)) < 0.01);
        assert!(dist(end(200), (150.0, 30.0)) < 0.01);
    }

    #[test]
    fn full_mode_shows_the_whole_path_at_once() {
        let f = [flight()];
        let s = scene(&f, 10, &Style { full: true, ..style() });
        assert!(dist(*s.paths[0].last().unwrap(), (150.0, 30.0)) < 0.01);
    }

    #[test]
    fn draws_a_solid_line_with_soft_edges() {
        let mut img = RgbImage::new(200, 200);
        let st = Style { colour: [255, 0, 0], width: 30.0, ..style() }; // 6 px wide
        draw(&mut img, &[flight()], 30, &st);
        // on the line: full colour
        assert_eq!(img.get_pixel(100, 105).0, [255, 0, 0]);
        // far from it: untouched
        assert_eq!(img.get_pixel(10, 10).0, [0, 0, 0]);
        // some pixels on the edge are partly covered
        assert!(img.pixels().any(|p| p.0[0] > 20 && p.0[0] < 230));
        let _ = Rgb([0u8, 0, 0]);
    }
}
