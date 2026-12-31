//! Where the ball sat before the hit, and in which frame it left.
//!
//! The detector is run on some frames before the shot. A real ball shows up in the same
//! spot again and again, so detections are grouped by position (`candidates`). Each
//! group's look (a small image patch, the "template") is then compared with that spot in
//! every frame (`Watch`): the ball is hit in the last frame where it is still there and
//! after which it never comes back. Balls that never leave (a bucket, spare balls)
//! have no launch and are dropped.

use crate::detector::Det;
use crate::track::{P, dist};
use image::RgbImage;

#[derive(Clone, Debug)]
pub struct Candidate {
    pub p: P,
    /// ball diameter in pixels
    pub size: f32,
    pub hits: usize,
    pub score: f32,
    /// the frame with the most confident detection, used for the template
    pub best_frame: usize,
}

/// Groups ball detections `(frame, det)` that sit in the same spot.
pub fn candidates(dets: &[(usize, Det)]) -> Vec<Candidate> {
    let mut sorted: Vec<&(usize, Det)> = dets.iter().collect();
    sorted.sort_by(|a, b| b.1.score.total_cmp(&a.1.score));
    let mut out: Vec<Candidate> = Vec::new();
    for (k, d) in sorted {
        let (c, size) = (d.centre(), (d.w() + d.h()) / 2.0);
        // camera shake can move a still ball a few pixels over a clip
        match out.iter_mut().find(|g| dist(g.p, c) <= (0.8 * g.size).max(8.0)) {
            Some(g) => {
                g.hits += 1;
                g.score += d.score;
            }
            None => out.push(Candidate { p: c, size, hits: 1, score: d.score, best_frame: *k }),
        }
    }
    out.retain(|g| g.hits >= 2 && g.score >= 0.5);
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    out
}

/// Compares a spot in each frame with how the ball looked there.
pub struct Watch {
    pub cand: Candidate,
    r: i32,
    tmpl: Vec<[i32; 3]>,
    /// mean colour difference to the template, per frame (lower = ball is there)
    pub diff: Vec<f32>,
}

impl Watch {
    pub fn new(cand: Candidate, best: &RgbImage) -> Self {
        let r = ((0.6 * cand.size).round() as i32).max(3);
        let tmpl = patch(best, cand.p, r);
        Self { cand, r, tmpl, diff: Vec::new() }
    }

    /// The ball's colour, from the middle of the template.
    pub fn colour(&self) -> Option<crate::track::Colour> {
        let side = 2 * self.r + 1;
        let inner = (0.5 * self.r as f32).round() as i32;
        let px: Vec<[u8; 3]> = (0..self.tmpl.len() as i32)
            .filter(|i| (i % side - self.r).abs() <= inner && (i / side - self.r).abs() <= inner)
            .map(|i| self.tmpl[i as usize].map(|v| v as u8))
            .collect();
        crate::track::colour_of(&px)
    }

    /// Call once per frame, in order.
    pub fn push(&mut self, img: &RgbImage) {
        // allow for camera shake: look for the best match close to the spot
        let reach = ((0.5 * self.cand.size).round() as i32).max(4);
        let mut best = f32::MAX;
        for dy in (-reach..=reach).step_by(2) {
            for dx in (-reach..=reach).step_by(2) {
                let p = (self.cand.p.0 + dx as f32, self.cand.p.1 + dy as f32);
                best = best.min(mad(&self.tmpl, &patch(img, p, self.r)));
            }
        }
        self.diff.push(best);
    }

    /// The last frame the ball sits on its spot before it is hit, or None if it never leaves.
    pub fn launch(&self) -> Option<usize> {
        launch_from(&self.diff, self.cand.best_frame)
    }
}

/// Given per-frame template differences and a frame where the ball is known to be there,
/// finds the last "present" frame after which the ball stays gone.
fn launch_from(diff: &[f32], known: usize) -> Option<usize> {
    let n = diff.len();
    if known >= n {
        return None;
    }
    // the ball's own frames set the scale: it is "there" when about that close to its look.
    let mut near: Vec<f32> = diff[known.saturating_sub(3)..(known + 4).min(n)].to_vec();
    near.sort_by(f32::total_cmp);
    let base = near[near.len() / 2];
    let thr = (base * 2.0).max(base + 12.0);
    let present: Vec<bool> = diff.iter().map(|&d| d <= thr).collect();

    // pick the split "there up to t, gone after t" that agrees with the most frames
    // (from the known frame on: before it the club may hide the ball at address)
    let mut best: Option<(usize, usize)> = None;
    for t in known..n.saturating_sub(3) {
        if !present[t] {
            continue;
        }
        let there = present[known..=t].iter().filter(|&&p| p).count();
        let gone = present[t + 1..].iter().filter(|&&p| !p).count();
        if best.is_none_or(|(_, s)| there + gone >= s) {
            best = Some((t, there + gone));
        }
    }
    let (t, _) = best?;
    // it must really be gone afterwards, not just hidden for a moment
    let after = &present[t + 1..];
    (after.iter().filter(|&&p| p).count() * 8 <= after.len()).then_some(t)
}

fn patch(img: &RgbImage, p: P, r: i32) -> Vec<[i32; 3]> {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let (cx, cy) = (p.0.round() as i32, p.1.round() as i32);
    let mut out = Vec::with_capacity(((2 * r + 1) * (2 * r + 1)) as usize);
    for y in cy - r..=cy + r {
        for x in cx - r..=cx + r {
            let (xx, yy) = (x.clamp(0, w - 1), y.clamp(0, h - 1));
            out.push(img.get_pixel(xx as u32, yy as u32).0.map(|v| v as i32));
        }
    }
    out
}

fn mad(a: &[[i32; 3]], b: &[[i32; 3]]) -> f32 {
    let s: i32 = a.iter().zip(b).map(|(a, b)| (a[0] - b[0]).abs() + (a[1] - b[1]).abs() + (a[2] - b[2]).abs()).sum();
    s as f32 / (3 * a.len()) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn det(x: f32, y: f32, score: f32) -> Det {
        Det { x0: x - 10.0, y0: y - 10.0, x1: x + 10.0, y1: y + 10.0, score, class: 32 }
    }

    #[test]
    fn groups_repeated_detections_and_drops_one_offs() {
        let d = vec![
            (0, det(100.0, 100.0, 0.7)),
            (3, det(103.0, 101.0, 0.3)),
            (6, det(500.0, 500.0, 0.9)), // only once
            (9, det(130.0, 100.0, 0.4)), // another ball nearby
            (12, det(131.0, 99.0, 0.3)),
        ];
        let c = candidates(&d);
        assert_eq!(c.len(), 2);
        assert!(dist(c[0].p, (100.0, 100.0)) < 1.0);
        assert_eq!(c[0].hits, 2);
        assert!(dist(c[1].p, (130.0, 100.0)) < 1.0);
    }

    #[test]
    fn launch_is_last_frame_before_ball_is_gone() {
        // covered by the club (high), visible, then gone for good
        let mut d = vec![40.0; 10];
        d.extend(vec![3.0; 10]); // frames 10..19 visible
        d.extend(vec![45.0; 20]);
        assert_eq!(launch_from(&d, 15), Some(19));
    }

    #[test]
    fn a_ball_that_never_leaves_has_no_launch() {
        let d = vec![3.0; 40];
        assert_eq!(launch_from(&d, 5), None);
    }

    #[test]
    fn club_hiding_the_ball_just_before_impact_does_not_move_the_launch_back() {
        let mut d = vec![3.0; 18];
        d[16] = 40.0; // club over the ball
        d.extend(vec![45.0; 20]);
        assert_eq!(launch_from(&d, 5), Some(17));
    }

    #[test]
    fn a_single_noisy_frame_after_the_hit_is_ignored() {
        let mut d = vec![3.0; 20];
        d.extend(vec![45.0; 20]);
        d[30] = 4.0;
        assert_eq!(launch_from(&d, 5), Some(19));
    }
}
