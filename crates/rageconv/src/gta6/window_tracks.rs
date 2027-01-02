//! Door-local tracks for RAGE's independent window controls.
mod clearance;
use super::window_collision::WindowMover;
use crate::{
    ir::Drawable,
    skeleton::{derive::worlds_any, la},
};
use serde::{Deserialize, Serialize};

pub const PANES: [&str; 4] = ["window_lf", "window_rf", "window_lr", "window_rr"];

#[derive(Default, Serialize, Deserialize)]
pub struct Windows(pub [Option<Track>; 4]);

#[derive(Serialize, Deserialize)]
pub struct Track {
    pub closed: [f32; 3],
    pub delta: [f32; 3],
    /// Axis times angle (radians) in the door frame.
    #[serde(default)]
    pub tilt: [f32; 3],
    /// Lateral trim corrections at each of the five rig keys, in door space.
    #[serde(default)]
    pub offsets: [[f32; 3]; 5],
    /// Worst sampled clearance below the sill. Absent if the mesh had no usable cavity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearance_mm: Option<f32>,
}

struct Pane {
    sill: [f64; 3],
    height: f64,
    room: f64,
}

impl Windows {
    pub fn measure(d: &Drawable, front_vents: [bool; 2]) -> Self {
        let Some(sk) = &d.skeleton else {
            return Self::default();
        };
        let Some(lod) = d.lods.iter().flatten().next() else {
            return Self::default();
        };
        let Ok(worlds) = worlds_any(&sk.bones) else {
            return Self::default();
        };
        Self(PANES.map(|name| {
            let pane = sk
                .bones
                .iter()
                .position(|b| b.name.eq_ignore_ascii_case(name))?;
            let door = crate::skeleton::derive::window_hinge(&sk.bones, pane)?;
            // A separate rigid door shell can be a child of the hinge.
            // Include only door meshes, never the handle, glass or mirror.
            let mut shell_bones = vec![door as i64];
            for (i, b) in sk.bones.iter().enumerate() {
                if b.parent as usize == door
                    && matches!(
                        b.name.to_ascii_lowercase().as_str(),
                        "door_lf"
                            | "door_rf"
                            | "door_lr"
                            | "door_rr"
                            | "door1"
                            | "door2"
                            | "door3"
                            | "door4"
                    )
                {
                    shell_bones.push(i as i64);
                }
            }
            let mut outer = vec![];
            let mut inner = vec![];
            let mut paint = vec![];
            let mut shell = vec![];
            for g in lod.models.iter().flat_map(|m| &m.geometries) {
                let Some(shader) = d
                    .shaders
                    .get(g.shader_index as usize)
                    .and_then(|s| s.name.as_deref())
                else {
                    continue;
                };
                let mut layer = match shader {
                    "vehicle_vehglass" => Some(&mut outer),
                    "vehicle_vehglass_inner" => Some(&mut inner),
                    _ => None,
                };
                let glass_bone = [pane as i64];
                let bones = if layer.is_some() {
                    &glass_bone[..]
                } else {
                    &shell_bones[..]
                };
                if !g
                    .bone_palette
                    .as_ref()
                    .is_some_and(|p| bones.iter().any(|b| p.contains(b)))
                {
                    continue;
                }
                let Some(v) = crate::skeleton::derive::GeomView::new(g) else {
                    continue;
                };
                if v.k == 0 || v.count() > v.bi.len().min(v.bw.len()) / v.k {
                    continue;
                }
                let belongs = |i: usize| {
                    i < v.count()
                        && v.palette
                            .get(v.dominant(i) as usize)
                            .is_some_and(|b| bones.contains(b))
                        && v.max_weight(i) == 255
                };
                for face in &v.faces {
                    if !face.iter().all(|&i| belongs(i)) {
                        continue;
                    }
                    let tri = face.map(|i| v.positions[i].map(f64::from));
                    if !tri.iter().flatten().all(|x| x.is_finite()) {
                        continue;
                    }
                    if let Some(points) = &mut layer {
                        points.extend(tri);
                    } else {
                        shell.push(tri);
                        if shader.starts_with("vehicle_paint") {
                            paint.extend(tri);
                        }
                    }
                }
            }
            // Some exporters use only the inner material on a moving pane.
            // Choose per pane, after checking the skin weights. Combining the
            // two layers would shift the sill and distort the clearance sweep.
            let mut glass = if outer.is_empty() { inner } else { outer };
            let mut samples = Vec::with_capacity(4 * glass.len() / 3);
            for tri in glass.chunks_exact(3) {
                for j in 0..3 {
                    samples.push([0, 1, 2].map(|k| (tri[j][k] + tri[(j + 1) % 3][k]) * 0.5));
                }
                samples.push([0, 1, 2].map(|k| (tri[0][k] + tri[1][k] + tri[2][k]) / 3.));
            }
            glass.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap());
            glass.dedup();
            let pane = Pane::measure(
                &glass,
                &paint,
                if name.starts_with("window_l") {
                    -1.
                } else {
                    1.
                },
            )?;
            let inverse = la::try_inv4(&worlds[door]).ok()?;
            let to_local = |v| la::matvec3(&la::rot3(&inverse), v);
            let center = to_local(pane.sill);
            let guided = match name {
                "window_lf" => front_vents[0],
                "window_rf" => front_vents[1],
                _ => false,
            };
            let (mut delta, angle) = if guided {
                (pane.along_divider(&glass), 0.)
            } else {
                pane.fit(&glass)
            };
            samples.extend_from_slice(&glass);
            let mut result = clearance::sweep(&pane, &shell, &mut samples, delta, angle);
            // On steeply raked windows the fixed divider guides the front edge,
            // but the pane also has to straighten as it enters the door.
            if guided && result.3.is_some_and(|mm| mm < 0.) {
                let (mut tilted, rake) = pane.fit(&glass);
                tilted[1] = delta[1];
                let candidate = clearance::sweep(&pane, &shell, &mut samples, tilted, rake);
                if candidate.3 > result.3 {
                    result = candidate;
                    delta = tilted;
                }
            }
            let (angle, forward, offsets, clearance_mm) = result;
            delta[1] = forward;
            Some(Track {
                clearance_mm,
                offsets: offsets.map(|x| to_local([x, 0., 0.]).map(|v| v as f32)),
                closed: [0, 1, 2].map(|i| (center[i] + inverse[i][3]) as f32),
                delta: to_local(delta).map(|v| v as f32),
                tilt: to_local([0., angle, 0.]).map(|v| v as f32),
            })
        }))
    }
    pub fn movers(&self) -> Vec<WindowMover> {
        PANES
            .into_iter()
            .zip(&self.0)
            .filter_map(|(name, track)| {
                Some(WindowMover {
                    name: format!("{name}_mover"),
                    translation: track.as_ref()?.closed,
                    rotation: [0., 0., 0., 1.],
                })
            })
            .collect()
    }
}

impl Pane {
    fn measure(glass: &[[f64; 3]], paint: &[[f64; 3]], side: f64) -> Option<Self> {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for p in glass {
            for i in 0..3 {
                if !p[i].is_finite() {
                    return None;
                }
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
        }
        let h = hi[2] - lo[2];
        if !(0.08..=0.85).contains(&h)
            || !(0.15..=2.1).contains(&(hi[1] - lo[1]))
            || hi[0] - lo[0] > 0.45
            || lo[0] * side < 0.25
            || hi[0] * side < 0.25
        {
            return None;
        }
        let outer = if side < 0. { lo[0] } else { hi[0] };
        // Bound outward motion using the painted door skin below the opening.
        // Exclude the mirrors, handles and the very ends of the door.
        let mut skin: Vec<_> = paint
            .iter()
            .filter(|p| (lo[1]..=hi[1]).contains(&p[1]) && (0.12..0.45).contains(&(lo[2] - p[2])))
            .map(|p| (p[0] - outer) * side)
            .filter(|x| (0.0..0.30).contains(x))
            .collect();
        skin.sort_by(f64::total_cmp);
        let room = skin.get(skin.len() / 2).copied().unwrap_or(0.08);
        Some(Self {
            sill: [outer, (lo[1] + hi[1]) / 2., lo[2]],
            height: h,
            room,
        })
    }

    // A fixed vent has a slanted divider. Trace the front edge of the
    // remaining glass so a partial roll doesn't leave a gap by the post.
    fn along_divider(&self, glass: &[[f64; 3]]) -> [f64; 3] {
        let edge = |h: f64| {
            glass
                .iter()
                .filter(|p| (p[2] - self.sill[2] - h).abs() < 0.04 * self.height)
                .max_by(|a, b| a[1].total_cmp(&b[1]))
        };
        let (Some(low), Some(high)) = (edge(0.), edge(self.height)) else {
            return self.travel();
        };
        let distance = self.height + 0.025;
        let ratio = distance / (high[2] - low[2]);
        let forward = (low[1] - high[1]) * ratio;
        if forward.abs() > self.height * 0.5 {
            return self.travel();
        }
        let limit = self.room * 0.7;
        [
            ((low[0] - high[0]) * ratio).clamp(-limit, limit),
            forward,
            -distance,
        ]
    }
    // Estimate the lean of the pane from its cross section. As the top
    // passes through the sill it must lie between the two door skins.
    // Use the sill as pivot and compensate for the increase in height
    // as the pane straightens. Short inset windows slide in their guides.
    fn fit(&self, glass: &[[f64; 3]]) -> ([f64; 3], f64) {
        let side = self.sill[0].signum();
        let mean = |i: usize| glass.iter().map(|p| p[i]).sum::<f64>() / glass.len() as f64;
        let (x, z) = (mean(0), mean(2));
        let slope = glass.iter().map(|p| (p[0] - x) * (p[2] - z)).sum::<f64>()
            / glass
                .iter()
                .map(|p| (p[2] - z).powi(2))
                .sum::<f64>()
                .max(1e-8);
        let lean = (-side * slope).atan().clamp(0., 0.52);
        let short = self.height < 0.2;
        let angle = if short { 0. } else { side * lean * 0.8 };
        let room = if short {
            self.room.max(self.height * 0.5)
        } else {
            self.room
        };
        let shift = (lean.tan() * self.height * if short { 0.68 } else { 0.35 }).min(room * 0.58);
        let (sin, cos) = angle.sin_cos();
        let span = glass
            .iter()
            .map(|p| cos * (p[2] - self.sill[2]) - sin * (p[0] - self.sill[0]))
            .fold(0., f64::max);
        ([side * shift, 0., -span - 0.025], angle)
    }
    fn travel(&self) -> [f64; 3] {
        [0., 0., -self.height - 0.025]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefer_outer_glass_but_fall_back_to_inner_per_moving_pane() {
        use crate::{
            ir::Geometry,
            skeleton::derive::plate_tests::{bone, car},
            value::NdArray,
        };
        let face = |shader, joint, x: f32, bottom| {
            let mut g = Geometry {
                shader_index: shader,
                bone_palette: Some(vec![joint]),
                ..Default::default()
            };
            let points = [[x, -0.5, bottom], [x, 0.25, bottom], [x, -0.5, 0.8]];
            g.vertices.positions = NdArray::from_f32(vec![3, 3], points.as_flattened());
            g.vertices.blend_indices = Some(NdArray::from_u8(vec![3, 1], &[0; 3]));
            g.vertices.blend_weights = Some(NdArray::from_u8(vec![3, 1], &[255; 3]));
            g.indices = NdArray::from_u16(vec![3], &[0, 1, 2]);
            g
        };
        let mut d = car(
            vec![
                face(0, 2, -0.8, 0.4),
                face(0, 4, 0.74, 0.36),
                face(1, 4, 0.8, 0.4),
                face(0, 5, -0.8, 0.4), // fixed to the rear door
            ],
            vec![
                bone("chassis", -1, [0.; 3]),
                bone("door_dside_f", 0, [0.; 3]),
                bone("window_lf", 1, [0.; 3]),
                bone("door_pside_f", 0, [0.; 3]),
                bone("window_rf", 3, [0.; 3]),
                bone("door_dside_r", 0, [0.; 3]),
                bone("window_lr", 5, [0.; 3]),
            ],
        );
        d.shaders[0].name = Some("vehicle_vehglass_inner".into());
        d.shaders[1].name = Some("vehicle_vehglass".into());
        let [left, right, rear, _] = Windows::measure(&d, [false; 2]).0;
        let (left, right) = (left.unwrap(), right.unwrap());
        assert_eq!(left.closed, [-0.8, -0.125, 0.4]);
        assert_eq!(right.closed, [0.8, -0.125, 0.4]);
        assert_eq!(left.delta, right.delta);
        assert!(left.delta[2] < -0.4);
        assert!(rear.is_none());
    }

    #[test]
    fn both_sides_clear_the_sill_and_stay_inside_the_skin() {
        for side in [-1., 1.] {
            for height in [0.14, 0.3068, 0.54] {
                let pane = Pane {
                    sill: [side * 0.6576, -0.31295, 0.1515],
                    height,
                    room: 0.153,
                };
                let ([x, y, z], angle) = pane.fit(&[
                    pane.sill,
                    [side * (0.6576 - height * 0.45), 0., 0.1515 + height],
                ]);
                assert_eq!(y, 0.);
                assert!(z + height < -0.024);
                assert!(side * x > 0. && x.abs() < pane.room);
                assert_eq!(angle == 0., height < 0.2);
            }
        }
    }
    #[test]
    fn skip_implausible_glass() {
        assert!(Pane::measure(&[], &[], 1.).is_none());
        assert!(Pane::measure(&[[0.7, 0., 0.], [0.6, 0.5, 1.2]], &[], 1.).is_none());
    }

    #[test]
    fn vent_track_follows_the_divider_but_limits_outward_travel() {
        for side in [-1., 1.] {
            let pane = Pane {
                sill: [side * 0.7, 0., 0.3],
                height: 0.3,
                room: 0.1,
            };
            let [x, y, z] =
                pane.along_divider(&[[side * 0.7, 0.07, 0.3], [side * 0.57, -0.03, 0.6]]);
            assert!((x * side - 0.07).abs() < 1e-6);
            assert!((y / -z - 1. / 3.).abs() < 1e-6);
        }
    }
}
