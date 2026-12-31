//! Golf ball tracking.
//!
//! 1. `detect`  – find yellow or white ball-coloured blobs in one frame.
//!    `motion`  – find small things that moved (any colour), robust to camera shake.
//! 2. `plan_from` – follow the ball from a known resting spot and launch frame (found by
//!                the detector, see `ball`), through the colour and motion blobs.
//!    `plan`    – fallback without the detector: look at the blobs of the *whole video*
//!                to find a shot (a ball that sat still for several frames and then
//!                vanishes), then follow it, ignoring every ball that never moves.
//!
//! Drawing the path is in `render`.

use image::RgbImage;

pub type P = (f32, f32);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Colour {
    Yellow,
    White,
}

#[derive(Clone, Copy, Debug)]
pub struct Blob {
    pub p: P,
    pub area: usize,
    pub len: f32,
    pub w: f32,
    pub h: f32,
    /// clearly ball-coloured (as opposed to a pale speck in the dark)
    pub strict: bool,
    /// only a few pixels: a far-away ball. Used only while following a flight,
    /// right where the ball is predicted to be (too noisy anywhere else).
    pub tiny: bool,
}

#[derive(Clone, Debug)]
pub struct Flight {
    pub rest: P,
    pub launch: usize,
    pub pts: Vec<(usize, P)>,
}

pub fn dist(a: P, b: P) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

// ------------------------------------------------------------ detection

/// Pixel colour of a (sharp or motion-blurred) ball.
///
/// Yellow: neon yellow-green, e.g. (192,244,0). Grass such as (141,173,59) has
/// far more blue, so "almost no blue + bright green" rejects it.
/// White: very bright and nearly colourless, e.g. (235,238,240).
fn strict(colour: Colour, r: i32, g: i32, b: i32) -> bool {
    match colour {
        Colour::Yellow => {
            let sharp = g >= 180 && r >= 120 && b * 4 <= g && r <= g + 40;
            // motion blur mixes in background light: paler, but still brighter than any grass
            let blurred = g >= 195 && r >= 150 && g - b >= 90 && (r - g).abs() <= 45;
            sharp || blurred
        }
        Colour::White => {
            let (lo, hi) = (r.min(g).min(b), r.max(g).max(b));
            let sharp = lo >= 205 && hi - lo <= 35;
            // a blurred ball over grass is a washed-out grey-green like (164,193,162); grass
            // itself has far less blue, so "blue is high" is what separates them
            let blurred = lo >= 140 && hi - lo <= 50;
            sharp || blurred
        }
    }
}

/// The colour a ball has, judged from pixels of it (most of them must agree).
pub fn colour_of(pixels: &[[u8; 3]]) -> Option<Colour> {
    [Colour::Yellow, Colour::White].into_iter().find(|&c| {
        let n = pixels.iter().filter(|p| strict(c, p[0] as i32, p[1] as i32, p[2] as i32)).count();
        n * 2 > pixels.len()
    })
}

/// dim / washed-out ball seen as a bright speck (only accepted on a dark background)
fn speck(r: i32, g: i32, _b: i32) -> bool {
    r >= 90 && g >= 90 && (r - g).abs() <= 70
}

struct Raw {
    blob: Blob,
    bbox: (usize, usize, usize, usize),
    huge: bool,
}

fn flood(img: &RgbImage, ok: impl Fn(i32, i32, i32) -> bool, cap: usize) -> Vec<Raw> {
    let mask = |x: usize, y: usize| {
        let [r, g, b] = img.get_pixel(x as u32, y as u32).0.map(|v| v as i32);
        ok(r, g, b)
    };
    flood_mask(img.width() as usize, img.height() as usize, mask, cap)
}

/// Connected areas of pixels where `mask` is true.
fn flood_mask(w: usize, h: usize, mask: impl Fn(usize, usize) -> bool, cap: usize) -> Vec<Raw> {
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for sy in 0..h {
        for sx in 0..w {
            if seen[sy * w + sx] || !mask(sx, sy) {
                continue;
            }
            seen[sy * w + sx] = true;
            stack.push((sx, sy));
            let (mut area, mut sx_sum, mut sy_sum) = (0usize, 0f64, 0f64);
            let (mut x0, mut x1, mut y0, mut y1) = (sx, sx, sy, sy);
            while let Some((x, y)) = stack.pop() {
                area += 1;
                if area <= cap {
                    sx_sum += x as f64;
                    sy_sum += y as f64;
                }
                x0 = x0.min(x);
                x1 = x1.max(x);
                y0 = y0.min(y);
                y1 = y1.max(y);
                for (nx, ny) in [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)] {
                    if nx < w && ny < h && !seen[ny * w + nx] && mask(nx, ny) {
                        seen[ny * w + nx] = true;
                        stack.push((nx, ny));
                    }
                }
            }
            let n = area.min(cap).max(1) as f64;
            let (bw, bh) = ((x1 - x0 + 1) as f32, (y1 - y0 + 1) as f32);
            let len = (bw * bw + bh * bh).sqrt();
            out.push(Raw {
                blob: Blob { p: ((sx_sum / n) as f32, (sy_sum / n) as f32), area, len, w: bw, h: bh, strict: false, tiny: false },
                bbox: (x0, y0, x1, y1),
                huge: area > cap,
            });
        }
    }
    out
}

/// mean brightness of a frame around the blob's bounding box
fn surround_luma(img: &RgbImage, (x0, y0, x1, y1): (usize, usize, usize, usize)) -> f32 {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let m = 5;
    let (xa, xb, ya, yb) = (x0 as i32 - m, x1 as i32 + m, y0 as i32 - m, y1 as i32 + m);
    let (mut sum, mut n) = (0f32, 0f32);
    let mut take = |x: i32, y: i32| {
        if x >= 0 && y >= 0 && x < w && y < h {
            let p = img.get_pixel(x as u32, y as u32).0;
            sum += 0.3 * p[0] as f32 + 0.59 * p[1] as f32 + 0.11 * p[2] as f32;
            n += 1.0;
        }
    };
    for x in xa..=xb {
        take(x, ya);
        take(x, yb);
    }
    for y in ya..=yb {
        take(xa, y);
        take(xb, y);
    }
    if n == 0.0 { 255.0 } else { sum / n }
}

fn centre_luma(img: &RgbImage, p: P) -> f32 {
    let (x, y) = (p.0 as i32, p.1 as i32);
    let mut best = 0.0f32;
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (xx, yy) = ((x + dx).clamp(0, img.width() as i32 - 1), (y + dy).clamp(0, img.height() as i32 - 1));
            let q = img.get_pixel(xx as u32, yy as u32).0;
            best = best.max(0.3 * q[0] as f32 + 0.59 * q[1] as f32 + 0.11 * q[2] as f32);
        }
    }
    best
}

/// All ball-like blobs in a frame (also streaks, because a fast ball is blurred).
pub fn detect(img: &RgbImage, colour: Colour) -> Vec<Blob> {
    let scale = img.width() as f32 / 480.0;
    let k = (scale * scale).max(0.25);
    let mut out: Vec<Blob> = Vec::new();

    for r in flood(img, |r, g, b| strict(colour, r, g, b), 4000) {
        if !r.huge && r.blob.area >= 3 && r.blob.area as f32 <= 1500.0 * k {
            // white is everywhere (shirts, sand, clouds): demand a clear contrast to the surroundings
            if colour == Colour::White && centre_luma(img, r.blob.p) < surround_luma(img, r.bbox) + 30.0 {
                continue;
            }
            let tiny = (r.blob.area as f32) < 4.0 * k;
            out.push(Blob { strict: true, tiny, ..r.blob });
        }
    }
    // pale specks high in the dark sky
    for r in flood(img, speck, 1500) {
        let a = r.blob.area as f32;
        if r.huge || a < 3.0 * k || a > 400.0 * k {
            continue;
        }
        if surround_luma(img, r.bbox) < 50.0 && !out.iter().any(|b| dist(b.p, r.blob.p) < 8.0) {
            out.push(r.blob);
        }
    }
    out
}

/// Small things that moved, whatever their colour: pixels of `cur` that are found
/// neither in `prev` nor in `next`. A pixel counts as found if any pixel within
/// `SHAKE` px of it in the other frame has nearly the same colour, so a handheld
/// camera that wobbles a little does not light up every edge in the picture.
pub fn motion(prev: &RgbImage, cur: &RgbImage, next: &RgbImage) -> Vec<Blob> {
    const SHAKE: i32 = 2;
    const T: i32 = 28;
    let (w, h) = (cur.width() as usize, cur.height() as usize);
    let px = |img: &RgbImage, x: usize, y: usize| img.get_pixel(x as u32, y as u32).0.map(|v| v as i32);
    let diff = |a: [i32; 3], b: [i32; 3]| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()).max((a[2] - b[2]).abs());
    let found_in = |other: &RgbImage, x: usize, y: usize, c: [i32; 3]| {
        // cheap test first: the same pixel
        if diff(c, px(other, x, y)) <= T {
            return true;
        }
        for dy in -SHAKE..=SHAKE {
            for dx in -SHAKE..=SHAKE {
                let (xx, yy) = (x as i32 + dx, y as i32 + dy);
                if xx >= 0 && yy >= 0 && (xx as usize) < w && (yy as usize) < h && diff(c, px(other, xx as usize, yy as usize)) <= T {
                    return true;
                }
            }
        }
        false
    };
    let mask = |x: usize, y: usize| {
        let c = px(cur, x, y);
        !found_in(prev, x, y, c) && !found_in(next, x, y, c)
    };
    let scale = cur.width() as f32 / 480.0;
    let k = (scale * scale).max(0.25);
    let mut out = Vec::new();
    for r in flood_mask(w, h, mask, 4000) {
        let a = r.blob.area as f32;
        if r.huge || a < 2.0 || a > 600.0 * k {
            continue;
        }
        // long thin slivers are edges of the golfer or the club, not a ball
        let fill = a / (r.blob.w * r.blob.h);
        if fill < 0.25 {
            continue;
        }
        out.push(Blob { strict: true, tiny: a < 4.0 * k, ..r.blob });
    }
    out
}

// ------------------------------------------------------------ planning

fn near(list: &[Blob], p: P, tol: f32) -> bool {
    list.iter().any(|b| dist(b.p, p) <= tol)
}

fn path_len(rest: P, pts: &[(usize, P)]) -> f32 {
    let mut l = 0.0;
    let mut prev = rest;
    for (_, p) in pts {
        l += dist(prev, *p);
        prev = *p;
    }
    l
}

/// right after the hit a ball is at its fastest: its first 4 steps must all be quick
/// (a bit of scenery picked by mistake stops dead after a step or two)
fn fast_start(rest: P, t: usize, pts: &[(usize, P)], min_speed: f32) -> bool {
    let (mut prev, mut pk) = (rest, t);
    pts.iter().take(4).all(|&(k, p)| {
        let v = dist(prev, p) / (k - pk) as f32;
        (prev, pk) = (p, k);
        v >= min_speed
    })
}

/// every pair of consecutive long steps points roughly the same way
fn smooth(rest: P, pts: &[(usize, P)], sc: f32) -> bool {
    let mut prev = rest;
    let mut steps: Vec<P> = Vec::new();
    for (_, p) in pts {
        steps.push((p.0 - prev.0, p.1 - prev.1));
        prev = *p;
    }
    let long: Vec<&P> = steps.iter().filter(|s| (s.0 * s.0 + s.1 * s.1).sqrt() >= 8.0 * sc).collect();
    long.windows(2).all(|w| {
        let (a, b) = (w[0], w[1]);
        let (la, lb) = ((a.0 * a.0 + a.1 * a.1).sqrt(), (b.0 * b.0 + b.1 * b.1).sqrt());
        (a.0 * b.0 + a.1 * b.1) / (la * lb) > 0.6
    })
}

/// a round, isolated ball (not a shoe, a shirt or a streak)
fn ball_shaped(b: &Blob) -> bool {
    if !b.strict || b.tiny {
        return false;
    }
    let aspect = b.w / b.h;
    let fill = b.area as f32 / (b.w * b.h);
    b.area >= 15 && b.area <= 800 && (0.6..=1.7).contains(&aspect) && fill >= 0.55
}

/// Finds every shot in the video and follows the ball through it.
pub fn plan(frames: &[Vec<Blob>], w: f32, h: f32) -> Vec<Flight> {
    const STILL: usize = 6;
    let n = frames.len();
    let mut all: Vec<Flight> = Vec::new();
    for t in STILL..n.saturating_sub(2) {
        for c in &frames[t] {
            // a ball on the tee is not stuck to the very edge of the picture
            let inside = c.p.0 > 0.03 * w && c.p.0 < 0.97 * w && c.p.1 > 0.03 * h && c.p.1 < 0.97 * h;
            if !inside || !ball_shaped(c) || !(1..=STILL).all(|k| near(&frames[t - k], c.p, 4.0)) {
                continue;
            }
            // it must be gone in the next frame (and not come straight back)
            if near(&frames[t + 1], c.p, 6.0) || near(&frames[t + 2], c.p, 6.0) {
                continue;
            }
            let sc = (w / 480.0).max(1.0);
            let mut pts: Vec<(usize, P)> = Vec::new();
            for skip in 0..6 {
                let cand = follow(frames, t, c.p, c.area, w, h, Start::Nth(skip));
                if cand.len() > pts.len() {
                    pts = cand;
                }
            }
            // the ball has faded out; drop trailing jitter so the line doesn't curl
            while pts.len() > 4 && dist(pts[pts.len() - 1].1, pts[pts.len() - 2].1) < 0.5 * sc {
                pts.pop();
            }
            // too short to be a shot (this also means `pts` is never empty below)
            if pts.len() < 6 {
                continue;
            }
            let far =pts.iter().map(|(_, p)| dist(*p, c.p)).fold(0.0, f32::max);
            let plen = path_len(c.p, &pts);
            // the rise (tee -> highest point) is a smooth arc, not a zigzag. The fall is
            // left out: a ball can come straight back down along the same line.
            let top = pts
                .iter()
                .enumerate()
                .min_by(|a, b| a.1 .1 .1.total_cmp(&b.1 .1 .1))
                .map_or(0, |(i, _)| i);
            let rise = &pts[..=top];
            let straight = rise.last().map_or(0.0, |l| dist(c.p, l.1)) / path_len(c.p, rise).max(1.0);
            // it must leave the tee fast, and keep going the same way (no zigzag)
            let first_speed = pts
                .first()
                .map_or(0.0, |&(k, p)| dist(c.p, p) / (k - t) as f32);
            if far >= 0.2 * h
                && plen >= 0.25 * h
                && straight >= 0.55
                && first_speed >= 0.04 * h
                && fast_start(c.p, t, &pts, 0.012 * h)
                // a struck ball rises: it ends clearly higher in the picture than the tee
                && pts.iter().any(|(_, p)| p.1 < c.p.1 - 0.1 * h)
                && smooth(c.p, rise, sc)
                // a real shot takes well over a second to reach its highest point; a path that
                // already turns and comes down within a third of a second is noise
                && !(pts[top].1 .1 < pts.last().unwrap().1 .1 - 0.05 * h && pts[top].0 - t < 10)
            {
                all.push(Flight { rest: c.p, launch: t + 1, pts });
            }
        }
    }
    // overlapping events: keep the one that followed the ball furthest
    all.sort_by(|a, b| path_len(b.rest, &b.pts).total_cmp(&path_len(a.rest, &a.pts)));
    let mut keep: Vec<Flight> = Vec::new();
    for f in all {
        let end = f.pts.last().map_or(f.launch, |l| l.0);
        if !keep.iter().any(|k| {
            let kend = k.pts.last().map_or(k.launch, |l| l.0);
            f.launch <= kend && k.launch <= end
        }) {
            keep.push(f);
        }
    }
    keep.sort_by_key(|f| f.launch);
    keep
}

/// Follows the ball from a known spot: it sat at `rest` (about `rest_area` pixels big)
/// up to frame `t` and was hit right after. `frames` should hold colour and motion blobs.
/// Unlike `plan` this does not have to guess where and when the shot happened, so
/// it can accept a much shorter or fainter flight.
///
/// `anchors` are spots where the detector itself saw the ball just after the hit. When
/// there are any, the track that passes through most of them wins (the club head also
/// flies off fast and smooth right after impact, and is often followed further).
pub fn plan_from(
    frames: &[Vec<Blob>],
    rest: P,
    rest_area: usize,
    t: usize,
    anchors: &[(usize, P)],
    w: f32,
    h: f32,
) -> Option<Flight> {
    if t < 2 || t + 2 >= frames.len() {
        return None;
    }
    let sc = (w / 480.0).max(1.0);
    let tol = (1.5 * (rest_area as f32).sqrt()).max(10.0 * sc);
    let matched = |pts: &[(usize, P)]| {
        anchors.iter().filter(|(ak, ap)| pts.iter().any(|(k, p)| k == ak && dist(*p, *ap) <= tol)).count()
    };
    // the anchors themselves are candidates too, in case colour and motion missed the ball
    let mut frames = frames.to_vec();
    let side = (rest_area as f32).sqrt();
    for &(k, p) in anchors {
        if k < frames.len() {
            frames[k].push(Blob { p, area: rest_area, len: side * 1.4, w: side, h: side, strict: true, tiny: false });
        }
    }
    let frames = &frames[..];
    let mut best: Option<(usize, Vec<(usize, P)>)> = None;
    let starts = anchors.iter().map(|&(k, p)| Start::At(k, p)).chain((0..16).map(Start::Nth));
    for start in starts {
        let mut pts = follow(frames, t, rest, rest_area, w, h, start);
        while pts.len() > 4 && dist(pts[pts.len() - 1].1, pts[pts.len() - 2].1) < 0.5 * sc {
            pts.pop();
        }
        if pts.len() < 4 {
            continue;
        }
        let far = pts.iter().map(|(_, p)| dist(*p, rest)).fold(0.0, f32::max);
        let top = pts
            .iter()
            .enumerate()
            .min_by(|a, b| a.1 .1 .1.total_cmp(&b.1 .1 .1))
            .map_or(0, |(i, _)| i);
        let first_speed = dist(rest, pts[0].1) / (pts[0].0 - t) as f32;
        let ok = far >= 0.08 * h
            && first_speed >= 0.015 * h
            && pts.iter().any(|(_, p)| p.1 < rest.1 - 0.05 * h)
            && smooth(rest, &pts[..=top], sc);
        let m = matched(&pts);
        if ok && best.as_ref().is_none_or(|(bm, b)| (m, path_len(rest, &pts)) > (*bm, path_len(rest, b))) {
            best = Some((m, pts));
        }
    }
    best.map(|(_, pts)| Flight { rest, launch: t + 1, pts })
}

/// a flying ball never suddenly turns back sideways
fn reverses(vel: Option<P>, last: P, next: P) -> bool {
    match vel {
        Some(v) => v.0.abs() >= 1.0 && (next.0 - last.0) * v.0 < -2.0,
        None => false,
    }
}

/// The first step after the hit, for `follow`.
#[derive(Clone, Copy)]
enum Start {
    /// the n-th best looking blob near the tee (0 = best looking, 1 = second, ...)
    Nth(usize),
    /// a known spot (where the detector saw the ball) in frame k
    At(usize, P),
}

/// `start` picks the first step.
/// `plan` tries several and keeps the track that lasts longest, so a club or hand
/// that looks like a ball for one frame doesn't win.
fn follow(frames: &[Vec<Blob>], t: usize, rest: P, rest_area: usize, w: f32, h: f32, start: Start) -> Vec<(usize, P)> {
    let sc = (w / 480.0).max(1.0); // pixel distances were tuned on 480 px wide video
    // balls that were already there (and never moved) must be ignored
    let fixed: Vec<P> = frames[t]
        .iter()
        .filter(|b| near(&frames[t - 1], b.p, 4.0 * sc) && near(&frames[t - 2], b.p, 4.0 * sc))
        .map(|b| b.p)
        .collect();
    let is_fixed = |p: P| fixed.iter().any(|&f| dist(f, p) <= 7.0 * sc);

    // first step: the ball shows up within the first few frames after it left the tee
    let mut starts: Vec<(usize, &Blob)> = Vec::new();
    for k in t + 1..(t + 4).min(frames.len()) {
        for b in &frames[k] {
            if b.strict
                && !b.tiny
                && b.p.1 <= rest.1 + 0.05 * h
                && b.area <= rest_area * 6 // a flying (even blurred) ball is never much bigger than at rest
                && !is_fixed(b.p)
                && dist(b.p, rest) <= 0.4 * w.max(h) * (k - t) as f32
            {
                starts.push((k, b));
            }
        }
    }
    // biggest streak that is close to the tee first; `plan` tries the others too
    let score = |&(k, b): &(usize, &Blob)| dist(b.p, rest) / (k - t) as f32 - b.len;
    starts.sort_by(|a, b| score(a).total_cmp(&score(b)));
    let (k0, p0) = match start {
        Start::Nth(skip) => match starts.get(skip) {
            Some(&(k, b)) => (k, b.p),
            None => return Vec::new(),
        },
        Start::At(k, p) if k > t && k < frames.len() => (k, p),
        Start::At(..) => return Vec::new(),
    };

    let mut pts: Vec<(usize, P)> = vec![(k0, p0)];
    let dt0 = (k0 - t) as f32;
    let mut vel: P = ((p0.0 - rest.0) / dt0, (p0.1 - rest.1) / dt0);
    let mut missed = 0;
    let mut k = k0 + 1;
    while k < frames.len() && missed <= 8 {
        let (pred, speed) = predict(&pts, vel, k);
        let dt = (k - pts.last().unwrap().0) as f32;
        // search only a small window around where the ball must be now.
        // Until three flight points are known the speed is rough, so the window is wider.
        let radius = if pts.len() < 3 {
            0.6 * speed * dt + 20.0 * sc
        } else {
            0.25 * speed * dt + 10.0 * sc
        };
        let last = pts.last().unwrap().1;
        let pick = frames[k]
            .iter()
            .filter(|b| {
                b.area <= rest_area * 6
                    && !is_fixed(b.p)
                    && dist(b.p, pred) <= radius
                    && !stationary(frames, k, b.p)
                    && !reverses(Some(vel), last, b.p)
                    && keeps_direction(Some(vel), last, b.p, sc)
            })
            .min_by(|a, b| dist(a.p, pred).total_cmp(&dist(b.p, pred)));
        match pick {
            Some(b) => {
                vel = ((b.p.0 - last.0) / dt, (b.p.1 - last.1) / dt);
                missed = 0;
                pts.push((k, b.p));
            }
            None => missed += 1,
        }
        k += 1;
    }
    drop_outliers(&mut pts, sc);
    pts
}

/// Where the ball should be in frame `k`, from its last positions.
/// With 3+ points: speed *and* how the speed changes (the flight curve).
/// Before that: the last speed, slightly slowed down.
fn predict(pts: &[(usize, P)], vel: P, k: usize) -> (P, f32) {
    let (kl, pl) = *pts.last().unwrap();
    let dt = (k - kl) as f32;
    let speed = (vel.0 * vel.0 + vel.1 * vel.1).sqrt();
    if pts.len() >= 3 {
        let (k1, p1) = pts[pts.len() - 3];
        let (k2, p2) = pts[pts.len() - 2];
        let v12 = ((p2.0 - p1.0) / (k2 - k1) as f32, (p2.1 - p1.1) / (k2 - k1) as f32);
        let v23 = ((pl.0 - p2.0) / (kl - k2) as f32, (pl.1 - p2.1) / (kl - k2) as f32);
        let span = (kl - k1) as f32 / 2.0;
        let acc = ((v23.0 - v12.0) / span, (v23.1 - v12.1) / span);
        let da = dt.min(3.0); // don't extrapolate the curve too far into a gap
        let p = (
            pl.0 + v23.0 * dt + 0.5 * acc.0 * da * da,
            pl.1 + v23.1 * dt + 0.5 * acc.1 * da * da,
        );
        (p, (v23.0 * v23.0 + v23.1 * v23.1).sqrt())
    } else {
        ((pl.0 + vel.0 * dt * 0.85, pl.1 + vel.1 * dt * 0.85), speed)
    }
}

/// Remove single points that don't sit on the line between their neighbours
/// (a wrong blob that slipped through in one frame).
fn drop_outliers(pts: &mut Vec<(usize, P)>, sc: f32) {
    let mut i = 1;
    while i + 1 < pts.len() {
        let (ka, a) = pts[i - 1];
        let (k, p) = pts[i];
        let (kb, b) = pts[i + 1];
        let u = (k - ka) as f32 / (kb - ka) as f32;
        let expected = (a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u);
        let allowed = 0.35 * dist(a, b) + 6.0 * sc;
        if dist(p, expected) > allowed {
            pts.remove(i);
        } else {
            i += 1;
        }
    }
}

/// something that sat at exactly this spot 5 and 10 frames ago is part of the
/// scenery, not the ball (even a slow ball near the top of its flight moves more)
fn stationary(frames: &[Vec<Blob>], k: usize, p: P) -> bool {
    k >= 10 && near(&frames[k - 5], p, 2.5) && near(&frames[k - 10], p, 2.5)
}

/// a flying ball keeps going roughly the same way: reject sharp turns
fn keeps_direction(vel: Option<P>, last: P, next: P, sc: f32) -> bool {
    let Some(v) = vel else { return true };
    let step = (next.0 - last.0, next.1 - last.1);
    let (sv, ss) = ((v.0 * v.0 + v.1 * v.1).sqrt(), (step.0 * step.0 + step.1 * step.1).sqrt());
    if sv < 8.0 * sc || ss < 8.0 * sc {
        return true; // too slow for the direction to mean anything
    }
    (v.0 * step.0 + v.1 * step.1) / (sv * ss) > 0.3
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(x: f32, y: f32) -> Blob {
        Blob { p: (x, y), area: 60, len: 11.0, w: 9.0, h: 9.0, strict: true, tiny: false }
    }

    #[test]
    fn finds_launch_and_ignores_bucket_balls() {
        let bucket = [b(400.0, 500.0), b(430.0, 510.0), b(380.0, 520.0)];
        let mut frames = Vec::new();
        for i in 0..40 {
            let mut v = bucket.to_vec();
            if i < 20 {
                v.push(b(345.0, 537.0)); // ball resting on the mat
            } else {
                let s = (i - 19) as f32;
                v.push(b(345.0 + 15.0 * s, 537.0 - 60.0 * s + 2.0 * s * s)); // flight
            }
            frames.push(v);
        }
        let f = plan(&frames, 480.0, 854.0);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].launch, 20);
        assert!(f[0].pts.len() >= 8);
        assert!(f[0].pts.iter().all(|(_, p)| dist(*p, (400.0, 500.0)) > 20.0));
    }

    #[test]
    fn ball_that_just_disappears_is_not_a_crash() {
        // ball sits still, then is gone with nothing to follow (e.g. picked up)
        let frames: Vec<Vec<Blob>> = (0..30).map(|i| if i < 15 { vec![b(200.0, 500.0)] } else { vec![] }).collect();
        assert!(plan(&frames, 480.0, 854.0).is_empty());
    }

    #[test]
    fn quick_hump_of_specks_is_not_a_shot() {
        // a "ball" that vanishes, then something rises and is back down within 10 frames
        let mut frames: Vec<Vec<Blob>> = (0..15).map(|_| vec![b(680.0, 1730.0)]).collect();
        for p in [(657.0, 1591.0), (642.0, 1233.0), (580.0, 1145.0), (525.0, 1129.0), (470.0, 1170.0), (409.0, 1232.0), (360.0, 1340.0), (321.0, 1461.0), (290.0, 1590.0), (268.0, 1714.0)] {
            frames.push(vec![b(p.0, p.1)]);
        }
        frames.extend((0..10).map(|_| Vec::new()));
        assert!(plan(&frames, 1080.0, 1920.0).is_empty());
    }

    #[test]
    fn follows_ball_over_the_top_and_back_down() {
        // fast launch, slows to almost nothing at the top, then falls
        let y = |s: f32| 1500.0 - 120.0 * s + 4.0 * s * s; // highest (y = 600) at s = 15
        let mut frames = Vec::new();
        for i in 0..50 {
            let mut v = vec![b(300.0, 1650.0)]; // a still ball nearby, never moves
            if i < 20 {
                v.push(b(400.0, 1620.0));
            } else {
                let s = (i - 19) as f32;
                let mut ball = b(400.0 + 0.5 * s, y(s));
                if s > 5.0 {
                    ball.area = 5; // far away now: only a few pixels
                    ball.tiny = true;
                }
                v.push(ball);
            }
            frames.push(v);
        }
        let f = plan(&frames, 1080.0, 1920.0);
        assert_eq!(f.len(), 1);
        let last = f[0].pts.last().unwrap();
        assert!(last.0 >= 45, "stopped at frame {} instead of following the fall", last.0);
        assert!(last.1 .1 > y(15.0) + 100.0, "line should come back down after the top");
    }

    #[test]
    fn stays_on_the_ball_path_despite_noise_nearby() {
        let path = |s: f32| (345.0 + 15.0 * s, 537.0 - 60.0 * s + 2.0 * s * s);
        let mut frames = Vec::new();
        for i in 0..40 {
            let mut v = Vec::new();
            if i < 20 {
                v.push(b(345.0, 537.0));
            } else {
                let s = (i - 19) as f32;
                let p = path(s);
                v.push(b(p.0, p.1));
                // a moving distraction 45 px beside the ball every frame
                v.push(b(p.0 + 45.0, p.1 + 10.0 * (i % 3) as f32));
            }
            frames.push(v);
        }
        let f = plan(&frames, 480.0, 854.0);
        assert_eq!(f.len(), 1);
        for (k, p) in &f[0].pts {
            let truth = path((*k as f32) - 19.0);
            assert!(dist(*p, truth) < 1.0, "frame {k}: picked {p:?}, ball was at {truth:?}");
        }
    }
}

#[cfg(test)]
mod colour_tests {
    use super::*;
    use image::Rgb;

    fn disc(img: &mut RgbImage, cx: f32, cy: f32, r: f32, c: Rgb<u8>) {
        for (x, y, p) in img.enumerate_pixels_mut() {
            if (x as f32 - cx).powi(2) + (y as f32 - cy).powi(2) <= r * r {
                *p = c;
            }
        }
    }

    fn scene(ball: Rgb<u8>) -> RgbImage {
        let mut img = RgbImage::from_pixel(480, 300, Rgb([141, 173, 59])); // grass
        disc(&mut img, 200.0, 150.0, 5.0, ball);
        disc(&mut img, 60.0, 250.0, 40.0, Rgb([225, 225, 230])); // big white towel / shirt
        img
    }

    #[test]
    fn finds_white_ball_not_big_white_things() {
        let b = detect(&scene(Rgb([240, 240, 244])), Colour::White);
        assert!(b.iter().any(|b| dist(b.p, (200.0, 150.0)) < 2.0));
        assert!(!b.iter().any(|b| b.area > 1500)); // the towel is too big to be a ball
    }

    /// stripy background (lots of edges), shifted by `shake` px, with a grey ball at `ball`
    fn shaky(shake: (u32, u32), ball: P) -> RgbImage {
        let mut img = RgbImage::from_fn(480, 300, |x, y| {
            let v = if ((x + shake.0) / 6 + (y + shake.1) / 9) % 2 == 0 { 40 } else { 200 };
            Rgb([v, v, v])
        });
        disc(&mut img, ball.0, ball.1, 3.0, Rgb([120, 120, 250]));
        img
    }

    #[test]
    fn motion_finds_a_moving_ball_any_colour_despite_camera_shake() {
        let prev = shaky((0, 0), (100.0, 200.0));
        let cur = shaky((2, 1), (130.0, 170.0));
        let next = shaky((1, 2), (160.0, 140.0));
        let m = motion(&prev, &cur, &next);
        assert!(m.iter().any(|b| dist(b.p, (130.0, 170.0)) < 2.0), "ball not found: {m:?}");
        // the wobbling stripes are not reported
        assert!(m.iter().all(|b| dist(b.p, (130.0, 170.0)) < 6.0), "noise: {m:?}");
    }

    #[test]
    fn colours_do_not_mix() {
        assert!(!detect(&scene(Rgb([240, 240, 244])), Colour::Yellow).iter().any(|b| dist(b.p, (200.0, 150.0)) < 3.0));
        assert!(!detect(&scene(Rgb([192, 244, 0])), Colour::White).iter().any(|b| dist(b.p, (200.0, 150.0)) < 3.0));
        assert!(detect(&scene(Rgb([192, 244, 0])), Colour::Yellow).iter().any(|b| dist(b.p, (200.0, 150.0)) < 2.0));
    }
}
