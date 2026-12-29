//! Fit lateral offsets at the actual rig keys. Door and glass are both
//! measured in the closed vehicle frame, so opening a door preserves the fit.
use super::Pane;

type Point = [f64; 3];
type Range = [f64; 2];
const EMPTY: Range = [f64::NEG_INFINITY, f64::INFINITY];
const STEPS: usize = 100;

struct Surface {
    origin: Point,
    u: Point,
    v: Point,
    inv: f64,
}

impl Surface {
    fn at(&self, y: f64, z: f64) -> Option<f64> {
        let y = y - self.origin[1];
        let z = z - self.origin[2];
        let a = (y * self.v[2] - z * self.v[1]) * self.inv;
        let b = (z * self.u[1] - y * self.u[2]) * self.inv;
        (a >= 0. && b >= 0. && a + b <= 1.).then(|| self.origin[0] + a * self.u[0] + b * self.v[0])
    }
}

// Only the horizontal offset varies. This means every glass sample gives
// an interval of acceptable offsets independent of all other samples.
pub(super) fn sweep(
    pane: &Pane,
    triangles: &[[Point; 3]],
    samples: &mut Vec<Point>,
    delta: Point,
    angle: f64,
) -> (f64, f64, [f64; 5], Option<f32>) {
    // Index the door triangles by their projection onto the YZ plane.
    // Bins are relative to the sill so large model origins are harmless.
    const N: usize = 32;
    let bin =
        |v: f64, origin: f64, span: f64| (((v - origin) / span * N as f64) as usize).min(N - 1);
    let cell = |y, z| {
        (
            bin(y, pane.sill[1] - 1.2, 2.4),
            bin(z, pane.sill[2] - 1., 1.),
        )
    };
    let mut grid = vec![Vec::new(); N * N];
    let mut surfaces = Vec::new();
    for &[p, q, r] in triangles {
        let min = |i: usize| p[i].min(q[i]).min(r[i]);
        let max = |i: usize| p[i].max(q[i]).max(r[i]);
        if min(2) >= pane.sill[2] {
            continue;
        }
        let u = [0, 1, 2].map(|i| q[i] - p[i]);
        let v = [0, 1, 2].map(|i| r[i] - p[i]);
        let det = u[1] * v[2] - u[2] * v[1];
        if det.abs() < 1e-9 {
            continue;
        }
        let (a, b) = cell(min(1), min(2));
        let (c, d) = cell(max(1), max(2));
        for i in a..=c {
            for j in b..=d {
                grid[i * N + j].push(surfaces.len());
            }
        }
        surfaces.push(Surface {
            origin: p,
            u,
            v,
            inv: det.recip(),
        });
    }
    if surfaces.is_empty() {
        return (angle, delta[1], [0.; 5], None);
    }
    samples.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    samples.dedup();
    // Intersect the door with horizontal planes every two millimetres.
    // A pane can stick out behind the handle without ever crossing a
    // skin, because a lateral ray beyond the trailing edge misses both.
    let edges = outline(triangles, pane.sill[2]);
    let attempt = |angle: f64, desired: f64| {
        let mut guide = [-0.16_f64, 0.16_f64];
        let mut limits = [EMPTY; STEPS + 1];
        for (step, range) in limits.iter_mut().enumerate().skip(1) {
            let t = step as f64 / STEPS as f64;
            let (sin, cos) = (t * angle).sin_cos();
            for &[x, y, z] in samples.iter() {
                let depth = sin * (x - pane.sill[0]) - cos * (z - pane.sill[2]) - t * delta[2];
                if depth < 0.018 {
                    continue;
                }
                let Some(&[rear, front]) = edges.get((depth * 500.).round() as usize) else {
                    continue;
                };
                if front - rear < 0.2 {
                    continue;
                }
                range[0] = range[0].max(rear - y);
                range[1] = range[1].min(front - y);
            }
            guide[0] = guide[0].max((range[0] + 0.015) / t);
            guide[1] = guide[1].min((range[1] - 0.015) / t);
        }
        let forward = if guide[0] <= guide[1] {
            desired.clamp(guide[0], guide[1])
        } else {
            desired
        };
        let edge_miss = limits
            .iter()
            .enumerate()
            .map(|(i, &[lo, hi])| {
                let y = forward * i as f64 / STEPS as f64;
                (lo - y).max(y - hi)
            })
            .fold(f64::NEG_INFINITY, f64::max);
        let mut bounds = [EMPTY; STEPS + 1];
        for (step, range) in bounds.iter_mut().enumerate().skip(1) {
            let t = step as f64 / STEPS as f64;
            let (sin, cos) = (t * angle).sin_cos();
            for &[x, y, z] in samples.iter() {
                let dx = x - pane.sill[0];
                let dz = z - pane.sill[2];
                let z = pane.sill[2] + cos * dz - sin * dx + t * delta[2];
                // Ignore the rubber seals and the visible part of the pane.
                if z > pane.sill[2] - 0.018 {
                    continue;
                }
                let y = y + t * forward;
                let x = pane.sill[0] + cos * dx + sin * dz + t * delta[0];
                let (i, j) = cell(y, z);
                let mut lo = f64::INFINITY;
                let mut hi = f64::NEG_INFINITY;
                for &k in &grid[i * N + j] {
                    if let Some(hit) = surfaces[k].at(y, z) {
                        lo = lo.min(hit);
                        hi = hi.max(hit);
                    }
                }
                // A single sheet, trim, or a mirror is not a door cavity.
                if !(0.04..=0.45).contains(&(hi - lo)) {
                    continue;
                }
                range[0] = range[0].max(lo - x);
                range[1] = range[1].min(hi - x);
            }
        }
        let (error, offsets) = fit(&bounds);
        (
            if error.is_finite() {
                error.max(edge_miss)
            } else {
                error
            },
            offsets,
            forward,
        )
    };
    let (mut error, mut offsets, mut forward) = attempt(angle, delta[1]);
    let mut best = angle;
    // Less rotation can clear a tight outer lip while the lower edge
    // still clears the lining. Keep the original drop and closed pose.
    if angle != 0. {
        // Check small changes to the guide rake as well. A few millimetres
        // along the door can steer a corner past a return in the trim.
        let guide = forward;
        for (ratio, dy) in [
            (0.95, 0.),
            (1.01, 0.),
            (0.9, 0.),
            (0.8, 0.),
            (1., 0.005),
            (1., -0.005),
            (1., 0.010),
            (1., 0.015),
            (1., 0.025),
            (1., -0.025),
            (1., 0.05),
            (1., 0.075),
            (1.1, 0.),
            (1.18, 0.),
            (1., -0.05),
            (1., 0.10),
            (1., 0.125),
            (1., 0.15),
            (0.7, 0.),
            (0.6, 0.),
        ] {
            if error <= -0.002 {
                break;
            }
            let trial = angle * ratio;
            let (miss, keys, travel) = attempt(trial, (guide + dy).clamp(-0.16, 0.16));
            if miss.is_finite() && miss < error {
                forward = travel;
                best = trial;
                error = miss;
                offsets = keys;
            }
        }
    }
    (
        best,
        forward,
        offsets,
        error.is_finite().then_some((-error * 1000.) as f32),
    )
}

fn outline(triangles: &[[Point; 3]], sill: f64) -> Vec<Range> {
    let mut edges = vec![[f64::INFINITY, f64::NEG_INFINITY]; 501];
    for tri in triangles {
        for i in 0..3 {
            let a = tri[i];
            let b = tri[(i + 1) % 3];
            let dz = b[2] - a[2];
            if dz.abs() < 1e-8 {
                continue;
            }
            let start = ((sill - a[2].max(b[2])) * 500.).ceil() as usize;
            let end = ((sill - a[2].min(b[2])) * 500.).floor() as usize;
            if start > end || start >= edges.len() {
                continue;
            }
            for (j, range) in edges[start..=end.min(500)].iter_mut().enumerate() {
                let h = sill - (start + j) as f64 / 500.;
                let y = a[1] + (h - a[2]) * (b[1] - a[1]) / dz;
                range[0] = range[0].min(y);
                range[1] = range[1].max(y);
            }
        }
    }
    edges
}

fn segment(step: usize) -> (usize, f64) {
    let k = (step * 4 / STEPS).min(3);
    (k, (step * 4 - k * STEPS) as f64 / STEPS as f64)
}

// Project onto each clearance interval using the same linear interpolation
// as the five translation keys. Keep the best pass for inconsistent meshes.
fn fit(bounds: &[Range; STEPS + 1]) -> (f64, [f64; 5]) {
    let miss = |keys: [f64; 5]| {
        bounds
            .iter()
            .enumerate()
            .map(|(step, &[lo, hi])| {
                let (k, t) = segment(step);
                let x = keys[k] * (1. - t) + keys[k + 1] * t;
                (lo - x).max(x - hi)
            })
            .fold(f64::NEG_INFINITY, f64::max)
    };
    let mut keys = [0.; 5];
    let mut best = keys;
    let mut error = miss(keys);
    let limit = [0., 0.035, 0.060, 0.060, 0.060];
    // On tightly curved doors a full four millimetres on both sides
    // may be impossible. Relax the buffer, never the measured surfaces.
    for i in 0..72 {
        let margin = 0.004 * 0.5_f64.powi(i / 12);
        if error <= -0.0039 {
            break;
        }
        for (step, &[lo, hi]) in bounds.iter().enumerate().skip(1) {
            let (k, t) = segment(step);
            let a = if k == 0 { 0. } else { 1. - t };
            let x = a * keys[k] + t * keys[k + 1];
            let shift = ((lo + margin - x).max(0.) + (hi - margin - x).min(0.)) / (a * a + t * t);
            keys[k] = (keys[k] + a * shift).clamp(-limit[k], limit[k]);
            keys[k + 1] = (keys[k + 1] + t * shift).clamp(-limit[k + 1], limit[k + 1]);
        }
        let next = miss(keys);
        if next < error {
            best = keys;
            error = next;
        }
    }
    (error, best)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corrects_midstroke_between_keys_without_moving_the_closed_glass() {
        let mut ranges = [EMPTY; STEPS + 1];
        ranges[53] = [0.039, 0.074];
        ranges[75] = [-0.01, 0.04];
        let k = fit(&ranges).1;
        assert_eq!(k[0], 0.);
        assert!(0.88 * k[2] + 0.12 * k[3] >= 0.0429);
        assert!(k[3] <= 0.0361);
        assert_eq!(k[4], 0.);
        assert_eq!(fit(&[EMPTY; STEPS + 1]).1, [0.; 5]);
    }
    #[test]
    fn a_tight_channel_can_still_have_positive_clearance() {
        let mut bounds = [EMPTY; STEPS + 1];
        bounds[50] = [0.014, 0.016];
        let (error, offsets) = fit(&bounds);
        assert!(error < 0.);
        assert!((0.014..0.016).contains(&offsets[2]));
    }
    #[test]
    fn trailing_edge_moves_glass_forward_on_a_tapered_door() {
        let p = Pane {
            sill: [0.7, 0., 0.],
            height: 0.3,
            room: 0.1,
        };
        let skin = |x| [[x, -0.05, 0.], [x, 0.10, -0.5], [x, 1., 0.]];
        let (_, dy, _, _) = sweep(
            &p,
            &[skin(0.65), skin(0.77)],
            &mut vec![p.sill],
            [0., 0., -0.33],
            0.,
        );
        assert!((dy - 0.064).abs() < 0.001);
    }
    #[test]
    fn ignores_single_skin_and_fits_a_real_cavity() {
        let p = Pane {
            sill: [0.7, 0., 0.],
            height: 0.3,
            room: 0.1,
        };
        let skin = |x| [[x, -1., -0.7], [x, 1., -0.7], [x, 0., 0.1]];
        let check =
            |faces: &[[Point; 3]]| sweep(&p, faces, &mut vec![p.sill], [0., 0., -0.33], 0.).2;
        assert_eq!(check(&[skin(0.71)]), [0.; 5]);
        let k = check(&[skin(0.71), skin(0.8)]);
        assert_eq!(k[0], 0.);
        assert!(k[2] >= 0.01 && k[4] >= 0.01);
    }
}
