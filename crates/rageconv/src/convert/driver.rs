//! Measure the native grip cylinder and, independently, fit a plain driver
//! marker. The steering joint can sit well in front of a deep-dish rim.
use crate::ir::{ConversionReport, Drawable, Geometry};
use crate::skeleton::derive::{local, m4_nd, worlds_any};
use crate::skeleton::la::{self, M4};
use crate::value::NdArray;

#[derive(Clone, Copy, Debug)]
pub struct Steering {
    reach: f64,
    rise: f64,
    center: [f64; 2],
}

#[derive(Clone, Copy, Debug)]
pub struct Seat([f64; 2]);

// Some exporters put the entire skeleton in every palette. A palette entry
// alone doesn't imply that a vertex moves with the joint.
fn weighted_vertices(g: &Geometry, joint: usize) -> impl Iterator<Item = usize> + '_ {
    let v = &g.vertices;
    let palette = g.bone_palette.as_deref().unwrap_or_default();
    let mut count = 0;
    let mut stride = 0;
    let blend = v.blend_indices.as_ref().zip(v.blend_weights.as_ref());
    if let Some((indices, weights)) = blend {
        if palette.contains(&(joint as i64)) {
            stride = indices.shape.get(1).copied().unwrap_or(1);
            if stride > 0 {
                count = (indices.size().min(weights.size()) / stride).min(v.positions.size() / 3);
            }
        }
    }
    (0..count).filter(move |i| {
        let (indices, weights) = blend.unwrap();
        (i * stride..(i + 1) * stride).any(|j| {
            weights.get_int(j) > 0
                && palette.get(indices.get_int(j) as usize) == Some(&(joint as i64))
        })
    })
}

fn markers(d: &Drawable) -> Option<(usize, usize, usize)> {
    let b = &d.skeleton.as_ref()?.bones;
    let id = |name| b.iter().position(|j| j.name.eq_ignore_ascii_case(name));
    let (root, seat, wheel) = (id("chassis")?, id("seat_dside_f")?, id("steeringwheel")?);
    if b[seat].parent != root as i64
        || b[wheel].parent != root as i64
        || b.iter().any(|j| j.parent == seat as i64)
        || id("steeringcolumn").is_some()
        || id("seat_base_lf_mover").is_some()
    {
        return None;
    }
    Some((root, seat, wheel))
}

// Ignore the hub and spokes. Require a roughly centred rim, supported on
// all four sides, with a narrow distribution of depth along the spin axis.
fn rim_depth(points: &[[f64; 3]]) -> Option<f64> {
    let extent = |axis: usize, sign: f64| points.iter().map(|p| sign * p[axis]).fold(0., f64::max);
    let radii = [extent(0, 1.), extent(0, -1.), extent(2, 1.), extent(2, -1.)];
    let radius = radii.iter().sum::<f64>() / 4.;
    if !(0.15..=0.215).contains(&radius) || radii.iter().any(|r| (r - radius).abs() > 0.025) {
        return None;
    }
    let mut depths: Vec<_> = points
        .iter()
        .filter(|p| p[0] * p[0] + p[2] * p[2] > (0.8 * radius).powi(2))
        .map(|p| p[1])
        .collect();
    let n = depths.len();
    if n < 64 {
        return None;
    }
    depths.sort_unstable_by(f64::total_cmp);
    let depth = depths[n / 2];
    (depth.abs() <= 0.09 && depths[n * 9 / 10] - depths[n / 10] < 0.055).then_some(depth)
}

/// The wheel bounds are centred on the grip plane, which may be well
/// behind the steering joint. Dimensions are in the wheel's bind frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Rim {
    pub depth: f32,
    pub radius: f32,
    pub half_width: f32,
    /// Rotation about the wheel's lateral axis needed to align its shaft.
    rake: f64,
}

impl Rim {
    /// Only use the conventional, rigid car wheel that gained a native column.
    pub(crate) fn measure(
        d: &Drawable,
        plan: &crate::skeleton::derive::DerivationPlan,
    ) -> Option<Self> {
        let (name, _, _) = plan.reparented.iter().find(|(name, _, parent)| {
            name.eq_ignore_ascii_case("steeringwheel") && parent == "steeringcolumn"
        })?;
        let bones = &d.skeleton.as_ref()?.bones;
        let wheel = bones.iter().position(|b| b.name == *name)?;
        // Use the same inverse bind as the skin, including authored offsets.
        let inverse = match &bones[wheel].inverse_bind {
            Some(bind) if bind.size() == 16 => crate::skeleton::vi_skeleton::m4_of_nd(bind),
            Some(_) => return None,
            None => la::try_inv4(&worlds_any(bones).ok()?[wheel]).ok()?,
        };
        let mut points = Vec::new();
        for m in &d.lods.iter().flatten().next()?.models {
            // Mirror bind_rigid_steering. Model-only positions are already local.
            let rigid = !m.skinned
                && m.bone_index == wheel as i64
                && m.geometries.iter().all(|g| {
                    g.vertices.blend_indices.is_none() && g.vertices.blend_weights.is_none()
                });
            for g in &m.geometries {
                let positions = &g.vertices.positions;
                let vertex = |i: usize| [0, 1, 2].map(|r| positions.get_f64(3 * i + r));
                if rigid {
                    points.extend((0..positions.size() / 3).map(vertex));
                    continue;
                }
                let Some(weights) = &g.vertices.blend_weights else {
                    continue;
                };
                let stride = weights.shape.get(1).copied().unwrap_or(1);
                for i in weighted_vertices(g, wheel) {
                    if stride == 0
                        || (i + 1) * stride > weights.size()
                        || (0..stride)
                            .filter(|j| weights.get_int(i * stride + j) > 0)
                            .count()
                            != 1
                    {
                        return None;
                    }
                    let p = vertex(i);
                    let local = [0, 1, 2]
                        .map(|r| inverse[r][3] + (0..3).map(|c| inverse[r][c] * p[c]).sum::<f64>());
                    points.push(local);
                }
            }
        }
        Self::fit(&points)
    }

    fn fit(points: &[[f64; 3]]) -> Option<Self> {
        Self::fit_frame(points, 0.)
    }

    fn fit_frame(points: &[[f64; 3]], rake: f64) -> Option<Self> {
        if points.len() < 64 || !points.iter().flatten().all(|x| x.is_finite()) {
            return None;
        }
        // Give every part of the rim equal influence, even on a dense hub,
        // a wheel with a flattened bottom or a heavily tessellated logo.
        const N: usize = 12;
        let mut sectors: [Vec<(f64, f64, f64)>; N] = std::array::from_fn(|_| vec![]);
        for &[x, y, z] in points {
            let angle = (z.atan2(x) / std::f64::consts::TAU + 1.).fract();
            sectors[(angle * N as f64) as usize % N].push((x.hypot(z), y, z));
        }
        let mut radii = [0.; N];
        let mut depths = [0.; N];
        let mut heights = [0.; N];
        let mut widths = [0.; N];
        for (i, sector) in sectors.iter_mut().enumerate() {
            sector.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            let outer = sector.get(sector.len() * 99 / 100)?.0;
            if !(0.12..=0.26).contains(&outer) {
                return None;
            }
            let edge = &sector[sector.partition_point(|p| p.0 < outer * 0.84)..];
            let n = edge.len();
            if n < 4 {
                return None;
            }
            heights[i] = edge.iter().map(|p| p.2).sum::<f64>() / n as f64;
            let mut ys: Vec<_> = edge.iter().map(|p| p.1).collect();
            ys.sort_unstable_by(f64::total_cmp);
            let (near, far) = (ys[n / 20], ys[n - 1 - n / 20]);
            radii[i] = outer;
            depths[i] = (near + far) * 0.5;
            widths[i] = (far - near) * 0.5;
        }
        let median = |mut v: [f64; N]| {
            v.sort_unstable_by(f64::total_cmp);
            (v[N / 2 - 1] + v[N / 2]) * 0.5
        };
        let radius = median(radii);
        let depth = median(depths);
        let half = median(widths);
        if !(0.14..=0.24).contains(&radius)
            || depth.abs() >= radius
            || !(0.006..=0.032).contains(&half)
            || radii.iter().any(|r| (r - radius).abs() > 0.2 * radius)
        {
            return None;
        }
        // A tilted rim can be circular even when its authored spin axis is
        // wrong. Only retry a rejected fit if the whole ring agrees on one
        // plane. A protruding spoke or a stepped rim must not steer the shaft.
        if depths.iter().any(|y| (y - depth).abs() > 0.025) {
            if rake != 0. {
                return None;
            }
            let z = heights.iter().sum::<f64>() / N as f64;
            let y = depths.iter().sum::<f64>() / N as f64;
            let slope = (0..N)
                .map(|i| (heights[i] - z) * (depths[i] - y))
                .sum::<f64>()
                / heights.iter().map(|h| (h - z).powi(2)).sum::<f64>();
            let angle = -slope.atan();
            if !(0.10..=0.35).contains(&angle.abs())
                || (0..N).any(|i| (depths[i] - y - slope * (heights[i] - z)).abs() > 0.008)
            {
                return None;
            }
            let (s, c) = angle.sin_cos();
            let aligned: Vec<_> = points
                .iter()
                .map(|&[x, y, z]| [x, c * y + s * z, c * z - s * y])
                .collect();
            return Self::fit_frame(&aligned, angle);
        }
        Some(Self {
            depth: depth as f32,
            radius: radius as f32,
            half_width: half as f32,
            rake,
        })
    }

    /// Rotate the derived column and counter-rotate the skin's inverse bind.
    /// The neutral mesh stays put. A model stored in wheel-local coordinates
    /// still needs its original bind when converted to skinned vertices.
    pub(crate) fn align(
        self,
        bones: &mut [crate::ir::Bone],
        report: &mut ConversionReport,
    ) -> Result<Option<M4>, String> {
        use crate::skeleton::{
            derive::set_local,
            vi_skeleton::{local_affine_parts, m4_of_nd},
        };
        if self.rake == 0. {
            return Ok(None);
        }
        let wheel = bones
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case("steeringwheel"))
            .ok_or("Missing steering wheel")?;
        let column = bones[wheel].parent as usize;
        if !bones
            .get(column)
            .is_some_and(|b| b.name == "steeringcolumn")
        {
            return Err("Missing derived steering column".into());
        }
        // A coarser detail file can add children after the high-detail
        // wheel was measured. Rotating their parent would move them too.
        if bones
            .iter()
            .enumerate()
            .any(|(i, b)| b.parent == wheel as i64 || (b.parent == column as i64 && i != wheel))
        {
            return Err("Additional joints on steering assembly".into());
        }
        let world = worlds_any(bones)?;
        let parent = world
            .get(bones[column].parent as usize)
            .ok_or("Missing steering column parent")?;
        let (s, c) = (self.rake * 0.5).sin_cos();
        let turn = local_affine_parts([s, 0., 0., c], [0.; 3], [1.; 3]);
        let axis = la::matmul4(&world[wheel], &turn);
        let (t, q) = local(parent, &axis)?;
        let inverse = match &bones[wheel].inverse_bind {
            Some(m) => m4_of_nd(m),
            None => la::try_inv4(&world[wheel])?,
        };
        let original = la::try_inv4(&inverse)?;
        let skin = la::matmul4(&la::transpose4(&turn), &inverse);
        let column_inverse = la::try_inv4(&axis)?;
        set_local(&mut bones[column], t, q);
        bones[column].inverse_bind = Some(m4_nd(&column_inverse));
        set_local(&mut bones[wheel], [0.; 3], [0., 0., 0., 1.]);
        bones[wheel].inverse_bind = Some(m4_nd(&skin));
        report.add(
            "approximation",
            "skeleton",
            format!(
                "Aligned steering shaft to rim ({:+.2} degrees)",
                self.rake.to_degrees()
            ),
        );
        Ok(Some(original))
    }
}

impl Steering {
    pub fn measure(d: &Drawable) -> Option<Self> {
        let (_, seat, wheel) = markers(d)?;
        let worlds = worlds_any(&d.skeleton.as_ref()?.bones).ok()?;
        let w = &worlds[wheel];
        let s = &worlds[seat];
        // Only the conventional left-hand, forward-facing car pose was measured.
        if s[0][3] > -0.15
            || (s[0][3] - w[0][3]).abs() > 0.025
            || s[1][1] < 0.99
            || w[1][1] < 0.88
            || w[0][1].abs() > 0.03
            || !(-0.48..=-0.12).contains(&w[2][1])
        {
            return None;
        }
        let mut points = Vec::new();
        for g in d
            .lods
            .iter()
            .flatten()
            .next()?
            .models
            .iter()
            .flat_map(|m| &m.geometries)
        {
            for i in weighted_vertices(g, wheel) {
                let p = [0, 1, 2].map(|r| g.vertices.positions.get_f64(3 * i + r));
                points.push(
                    [0, 1, 2].map(|axis| (0..3).map(|r| (p[r] - w[r][3]) * w[r][axis]).sum()),
                );
            }
        }
        Self::from_depth(s, w, rim_depth(&points)?)
    }

    fn from_depth(s: &M4, w: &M4, depth: f64) -> Option<Self> {
        let center = [1, 2].map(|r| w[r][3] + w[r][1] * depth);
        let reach = center[0] - s[1][3];
        let rise = center[1] - s[2][3];
        ((0.20..0.28).contains(&reach) && (0.28..0.40).contains(&rise)).then_some(Self {
            reach,
            rise,
            center,
        })
    }

    pub fn fit(self, donor: &str) -> Option<Seat> {
        // Measured seat-to-rim distances for the two driving animations, in metres.
        // Leave usable reach alone and bound the change for headroom and seat backs.
        let target = match donor {
            "dominator" => 0.325,
            "banshee" => 0.285,
            _ => return None,
        };
        if target - self.reach < 0.04 || target - self.reach > 0.11 {
            return None;
        }
        let height = 0.330f64.clamp(self.rise - 0.055, self.rise + 0.055);
        Some(Seat([self.center[0] - target, self.center[1] - height]))
    }
}

impl Seat {
    // Reuse the high-detail measurement even when lower levels omit the wheel mesh.
    pub(super) fn apply(self, d: &mut Drawable, report: &mut ConversionReport) {
        let Some((root, seat, _)) = markers(d) else {
            return;
        };
        if d.lods
            .iter()
            .flatten()
            .flat_map(|l| &l.models)
            .flat_map(|m| &m.geometries)
            .any(|g| weighted_vertices(g, seat).next().is_some())
        {
            return;
        }
        let bones = &mut d.skeleton.as_mut().unwrap().bones;
        let Ok(worlds) = worlds_any(bones) else {
            return;
        };
        let mut pose = worlds[seat];
        let dy = self.0[0] - pose[1][3];
        let dz = self.0[1] - pose[2][3];
        if !(-0.111..=0.).contains(&dy) || dz.abs() > 0.056 {
            return;
        }
        pose[1][3] = self.0[0];
        pose[2][3] = self.0[1];
        let Ok((t, _)) = local(&worlds[root], &pose) else {
            return;
        };
        let Ok(inv) = la::try_inv4(&pose) else { return };
        bones[seat].translation = NdArray::from_f32(vec![3], &t);
        bones[seat].inverse_bind = Some(m4_nd(&inv));
        report.add(
            "approximation",
            "skeleton",
            format!("Fitted driver to steering rim (Y {dy:+.3} m, Z {dz:+.3} m)"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Bone, Geometry, Lod, Model, Skeleton};

    fn cabin(seat_y: f32) -> Drawable {
        let bone = |name: &str, parent, p: [f32; 3]| Bone {
            name: name.into(),
            parent,
            translation: NdArray::from_f32(vec![3], &p),
            scale: NdArray::from_f32(vec![3], &[1.; 3]),
            rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
            ..Default::default()
        };
        let mut wheel = bone("steeringwheel", 0, [-0.39, 0.22, 0.536]);
        let (s, c) = (-0.125f32).sin_cos();
        wheel.rotation = NdArray::from_f32(vec![4], &[s, 0., 0., c]);
        let bones = vec![
            bone("chassis", -1, [0.; 3]),
            bone("seat_dside_f", 0, [-0.39, seat_y, 0.164]),
            wheel,
        ];
        let m = worlds_any(&bones).unwrap()[2];
        let mut vertices = Vec::new();
        for i in 0..96 {
            let (z, x) = (std::f64::consts::TAU * i as f64 / 96.).sin_cos();
            vertices.extend(
                m[..3]
                    .iter()
                    .map(|r| (r[3] + 0.165 * (x * r[0] + z * r[2]) - 0.057 * r[1]) as f32),
            );
        }
        let mut g = Geometry::default();
        g.bone_palette = Some(vec![0, 2, 1]);
        g.indices = NdArray::from_u16(vec![0], &[]);
        g.vertices.positions = NdArray::from_f32(vec![96, 3], &vertices);
        g.vertices.blend_indices = Some(NdArray::from_u8(vec![96, 1], &[1; 96]));
        g.vertices.blend_weights = Some(NdArray::from_u8(vec![96, 1], &[255; 96]));
        let model = Model {
            geometries: vec![g],
            ..Default::default()
        };
        Drawable {
            skeleton: Some(Skeleton {
                bones,
                ..Default::default()
            }),
            lods: vec![Some(Lod {
                models: vec![model],
                ..Default::default()
            })],
            ..Default::default()
        }
    }

    #[test]
    fn tilted_grip_follows_the_rim_without_moving_the_rest_mesh() {
        use crate::skeleton::{derive::plate_tests::bone, vi_skeleton::m4_of_nd};
        let mut points = vec![];
        for i in 0..120 {
            let (z, x) = (std::f64::consts::TAU * (i as f64 + 0.5) / 120.).sin_cos();
            for side in [-0.016, 0.016] {
                points.push([0.18 * x, 0.18 * z * 0.2 + side, 0.18 * z]);
            }
        }
        let rim = Rim::fit(&points).unwrap();
        assert!((rim.rake + 0.2f64.atan()).abs() < 0.005);
        assert!(rim.depth.abs() < 0.001);
        let mut bones = cabin(-0.1).skeleton.unwrap().bones;
        bones[2].name = "steeringcolumn".into();
        bones.push(bone("steeringwheel", 2, [0.; 3]));
        let old = worlds_any(&bones).unwrap()[3];
        let mut inv = la::try_inv4(&old).unwrap();
        inv[1][3] += 0.012;
        bones[3].inverse_bind = Some(m4_nd(&inv));
        let mut shared = bones.clone();
        shared.push(bone("switch", 3, [0.1, 0., 0.]));
        assert!(rim
            .align(&mut shared, &mut ConversionReport::default())
            .is_err());
        assert_eq!(worlds_any(&shared).unwrap()[3], old);
        let rigid = rim
            .align(&mut bones, &mut ConversionReport::default())
            .unwrap()
            .unwrap();
        let world = worlds_any(&bones).unwrap();
        let skin = la::matmul4(
            &world[3],
            &m4_of_nd(bones[3].inverse_bind.as_ref().unwrap()),
        );
        let before = la::matmul4(&old, &inv);
        let bind = la::try_inv4(&inv).unwrap();
        assert_eq!(world[2], world[3]);
        assert!((world[3][2][1] - (-0.25 + rim.rake).sin()).abs() < 1e-6);
        for row in 0..3 {
            for col in 0..4 {
                assert!((skin[row][col] - before[row][col]).abs() < 1e-6);
                assert!((rigid[row][col] - bind[row][col]).abs() < 1e-6);
            }
        }
        // A single displaced sector is not evidence of a tilted shaft.
        for p in &mut points[..20] {
            p[1] += 0.05;
        }
        assert!(Rim::fit(&points).is_none());
    }

    #[test]
    fn grip_plane_uses_the_full_rim_in_shaft_space() {
        let mut d = cabin(-0.1);
        let w = worlds_any(&d.skeleton.as_ref().unwrap().bones).unwrap()[2];
        let g = &mut d.lods[0].as_mut().unwrap().models[0].geometries[0];
        let mut points = vec![];
        for i in 0..96 {
            let (z, x) = (std::f64::consts::TAU * (i as f64 + 0.5) / 48.).sin_cos();
            let y = if i < 48 { -0.135 } else { -0.105 };
            points.extend(
                w[..3]
                    .iter()
                    .map(|r| (r[3] + 0.18 * (x * r[0] + z * r[2]) + y * r[1]) as f32),
            );
        }
        g.vertices.positions = NdArray::from_f32(vec![96, 3], &points);
        let mut plan = crate::skeleton::derive::DerivationPlan::default();
        assert!(Rim::measure(&d, &plan).is_none());
        plan.reparented.push((
            "steeringwheel".into(),
            "chassis".into(),
            "steeringcolumn".into(),
        ));
        let rim = Rim::measure(&d, &plan).unwrap();
        assert_eq!(rim.rake, 0.);
        assert!((rim.depth + 0.12).abs() < 1e-6);
        assert!((rim.radius - 0.18).abs() < 1e-6);
        assert!((rim.half_width - 0.015).abs() < 1e-6);
        let mut rigid = d.clone();
        let m = &mut rigid.lods[0].as_mut().unwrap().models[0];
        m.skinned = false;
        m.bone_index = 2;
        let v = &mut m.geometries[0].vertices;
        v.blend_weights = None;
        v.blend_indices = None;
        let inv = la::try_inv4(&w).unwrap();
        for p in points.chunks_exact_mut(3) {
            let src = [p[0], p[1], p[2]];
            for r in 0..3 {
                p[r] = (inv[r][3] + (0..3).map(|c| inv[r][c] * src[c] as f64).sum::<f64>()) as f32;
            }
        }
        v.positions = NdArray::from_f32(vec![96, 3], &points);
        let local = Rim::measure(&rigid, &plan).unwrap();
        assert!((local.depth - rim.depth).abs() < 1e-6);
        assert!((local.radius - rim.radius).abs() < 1e-6);
        let mut offset = inv;
        offset[1][3] += 0.04;
        d.skeleton.as_mut().unwrap().bones[2].inverse_bind = Some(m4_nd(&offset));
        assert!((Rim::measure(&d, &plan).unwrap().depth + 0.08).abs() < 1e-6);
        let g = &mut d.lods[0].as_mut().unwrap().models[0].geometries[0];
        g.vertices.blend_indices = Some(NdArray::from_u8(vec![96, 2], &[1, 2].repeat(96)));
        g.vertices.blend_weights = Some(NdArray::from_u8(vec![96, 2], &[254, 1].repeat(96)));
        assert!(Rim::measure(&d, &plan).is_none());
        assert!(Rim::fit(&[[0.18, 0., 0.]; 100]).is_none());
        assert!(Rim::fit(&[[f64::NAN, 0., 0.]; 100]).is_none());
    }

    #[test]
    fn tilted_rim_fits_only_the_driver_across_levels() {
        let mut d = cabin(-0.065);
        let fit = Steering::measure(&d).unwrap();
        assert!(fit.fit("other").is_none());
        let pose = fit.fit("dominator").unwrap();
        let w = worlds_any(&d.skeleton.as_ref().unwrap().bones).unwrap()[2];
        let mut low = d.clone();
        low.lods.clear();
        for body in [&mut d, &mut low] {
            pose.apply(body, &mut ConversionReport::default());
            let b = &body.skeleton.as_ref().unwrap().bones;
            let result = worlds_any(b).unwrap();
            assert_eq!(result[2], w);
            assert!((result[1][1][3] + 0.160).abs() < 0.002);
            assert!((result[1][2][3] - 0.219).abs() < 0.001);
            let inv = b[1].inverse_bind.as_ref().unwrap();
            let expected = m4_nd(&la::try_inv4(&result[1]).unwrap());
            assert!((0..16).all(|i| (inv.get_f64(i) - expected.get_f64(i)).abs() < 1e-6));
        }
        assert!(Steering::measure(&d).is_none());
    }

    #[test]
    fn protect_weighted_seats_and_use_the_selected_pose() {
        let mut d = cabin(-0.065);
        let fit = Steering::measure(&d).unwrap();
        let pose = fit.fit("banshee").unwrap();
        assert!((pose.0[0] - fit.fit("dominator").unwrap().0[0] - 0.04).abs() < 1e-6);
        let g = &mut d.lods[0].as_mut().unwrap().models[0].geometries[0];
        g.vertices.blend_indices = Some(NdArray::from_u8(vec![96, 2], &[1, 2].repeat(96)));
        g.vertices.blend_weights = Some(NdArray::from_u8(vec![96, 2], &[254, 1].repeat(96)));
        let before = d.skeleton.as_ref().unwrap().bones[1].translation.clone();
        pose.apply(&mut d, &mut ConversionReport::default());
        assert_eq!(d.skeleton.unwrap().bones[1].translation, before);
    }

    #[test]
    fn leave_spaced_seats_and_authored_rigs_alone() {
        assert!(Steering::measure(&cabin(-0.18)).is_none());
        let mut d = cabin(-0.065);
        let b = &mut d.skeleton.as_mut().unwrap().bones;
        let mut child = b[1].clone();
        child.name = "seat_back".into();
        child.parent = 1;
        b.push(child);
        assert!(Steering::measure(&d).is_none());
        assert!(rim_depth(&[[0.16, 0., 0.]; 100]).is_none());
    }
}
