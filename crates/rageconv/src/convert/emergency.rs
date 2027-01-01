//! Map the illuminated surfaces of a police car onto common emergency light channels.
//! Keep the original rig for the housings, glass, collisions and removable extras.
use super::signals::{self, Lamp, Point};
use crate::gta6::lamp_lenses::_subset;
use crate::ir::Drawable;
use crate::value::NdArray;
use std::collections::BTreeMap;

// Pairs are left/right in vehicle space. Only channels present in both the
// parked and pursuit patterns are usable. The roof has a separate controller.
type Pair = [&'static str; 2];
const ROOF: &[Pair] = &[
    ["roof_siren1", "roof_siren4"],
    ["roof_siren_m", "roof_siren_m1"],
    ["roof_siren2", "roof_siren3"],
    ["roof_siren10", "roof_siren7"],
    ["roof_siren_m2", "roof_siren_m3"],
    ["roof_siren9", "roof_siren8"],
    ["roof_siren11", "roof_siren5"],
    ["roof_siren12", "roof_siren6"],
];
// Lateral distance from the centre and longitudinal offset on the common
// roofbar, in ROOF order. Positions scale to the imported bar. They choose
// the direction/pattern only, never the actual origin of a light.
const ROOF_OFFSETS: [[f32; 2]; 8] = [
    [0.557, 0.081],
    [0.126, 0.081],
    [0.394, 0.081],
    [0.557, -0.082],
    [0.126, -0.090],
    [0.394, -0.082],
    [0.636, 0.],
    [0.666, 0.],
];
const GRILLE: &[Pair] = &[["emg_grill_bar1_siren1", "emg_grill_bar2_siren1"]];
const FRONT: &[Pair] = &[["emg_bump_f_bar1_siren1", "emg_bump_f_bar2_siren1"]];
const REAR: &[Pair] = &[
    ["emg_bump_r_bar1_siren1", "emg_bump_r_bar2_siren1"],
    ["emg_bump_r_bar3_siren1", "emg_bump_r_bar4_siren1"],
];
const DASH: &[Pair] = &[
    ["emg_int_f_bar1_siren3", "emg_int_f_bar2_siren1"],
    ["emg_int_f_bar1_siren1", "emg_int_f_bar2_siren2"],
    ["emg_int_f_bar1_siren2", "emg_int_f_bar2_siren3"],
];
const DECK: &[Pair] = &[
    ["emg_int_r_bar1_siren1", "emg_int_r_bar2_siren1"],
    ["emg_int_r_bar1_siren2", "emg_int_r_bar2_siren2"],
    ["emg_int_r_bar1_siren3", "emg_int_r_bar2_siren3"],
];
const SIDE: &[Pair] = &[["emg_skirt_l_bar1_siren1", "emg_skirt_r_bar1_siren1"]];
pub const ROOF_TYPE: u32 = 0xcc885907;

/// The skeleton's lamp area table drives emission on the actual reflector.
/// The common roofbar includes the walls of the reflector cups. The
/// converted flat LEDs only cover the emitting strip. Bound their effective
/// area separately so wide covers don't leave the emergency lights dim.
pub(super) fn emitting_area(name: &str, area: f32) -> Option<f32> {
    const LED_SHARE: f32 = 0.09;
    Some(match light_type(name)? {
        ROOF_TYPE if name.starts_with("roof_siren_m") => (area * LED_SHARE).clamp(0.00085, 0.0025),
        ROOF_TYPE => (area * LED_SHARE).clamp(0.0005, 0.0012),
        _ if name.starts_with("emg_int_r_") => 0.002004,
        _ if name.starts_with("emg_int_f_") => area.clamp(0.001314, 0.004995),
        _ => 0.001314,
    })
}

pub fn light_type(name: &str) -> Option<u32> {
    if !(name.starts_with("roof_siren") || name.starts_with("emg_")) {
        return None;
    }
    [
        (ROOF, ROOF_TYPE),
        (GRILLE, 0x1d33b9e8),
        (FRONT, 0x24ad759d),
        (REAR, 0x7ec00a57),
        (DASH, 0x3ee1898a),
        (DECK, 0x3ee1898a),
        (SIDE, 0x2ad2f148),
    ]
    .into_iter()
    .find_map(|(pairs, id)| pairs.iter().any(|p| p.contains(&name)).then_some(id))
}

#[derive(Clone, Debug)]
struct LampSite {
    source: String,
    center: Point,
    shift: f32,
    target: &'static str,
}

/// The same joint names, order and positions are needed even on levels that
/// omit the flashers. Choose the layout once on the highest detail model.
#[derive(Default, Clone, Debug)]
pub struct Layout(Vec<LampSite>);

fn distance(a: Point, b: Point) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum()
}

// One ELS extra can drive lamps at both ends of the vehicle. Split on the
// largest span of empty space between faces, never across a single lens.
fn sites(source: &str, lamps: &mut [&Lamp], out: &mut Vec<LampSite>) {
    let mut best = 0.;
    let mut split = None;
    let mut center = [0.; 3];
    for k in 0..3 {
        let lo = |l: &&Lamp| l.corners.iter().map(|p| p[k]).fold(f32::INFINITY, f32::min);
        lamps.sort_by(|a, b| lo(a).total_cmp(&lo(b)));
        let start = lo(&lamps[0]);
        let mut hi = start;
        for (i, l) in lamps.iter().enumerate() {
            let gap = lo(l) - hi;
            // A single siren bone often carries both faces of a shallow bar.
            let minimum = if k == 1 { 0.065 } else { 0.24 };
            if gap > minimum && gap > best {
                best = gap;
                split = Some((k, i));
            }
            hi = l.corners.iter().map(|p| p[k]).fold(hi, f32::max);
        }
        center[k] = (start + hi) * 0.5;
    }
    if let Some((k, at)) = split {
        let lo = |l: &&Lamp| l.corners.iter().map(|p| p[k]).fold(f32::INFINITY, f32::min);
        lamps.sort_by(|a, b| lo(a).total_cmp(&lo(b)));
        let (left, right) = lamps.split_at_mut(at);
        sites(source, left, out);
        sites(source, right, out);
    } else {
        out.push(LampSite {
            source: source.to_owned(),
            center,
            shift: 0.,
            target: "",
        });
    }
}

fn channels([x, y, z]: Point, top: f32) -> &'static [Pair] {
    if y.abs() < 1.1 && x.abs() > 0.8 {
        SIDE
    } else if y.abs() < 1.1 && top - z < 0.12 {
        ROOF
    } else if y > 1.1 && top - z > 0.32 {
        if x.abs() < 0.55 {
            GRILLE
        } else {
            FRONT
        }
    } else if y < -1.1 && top - z > 0.45 {
        REAR
    } else if y < 0. {
        DECK
    } else {
        DASH
    }
}

fn assign_roof(sites: &mut [LampSite], top: f32) {
    let roof = |s: &LampSite| channels(s.center, top) == ROOF;
    let mut width = 0.01_f32;
    let (mut front, mut back) = (f32::NEG_INFINITY, f32::INFINITY);
    for site in sites.iter().filter(|s| roof(s)) {
        width = width.max(site.center[0].abs());
        front = front.max(site.center[1]);
        back = back.min(site.center[1]);
    }
    for side in 0..2 {
        let mut pending: Vec<usize> = sites
            .iter()
            .enumerate()
            .filter(|(_, s)| roof(s) && usize::from(s.center[0] > 0.) == side)
            .map(|(i, _)| i)
            .collect();
        if pending.is_empty() {
            continue;
        }
        // For more lenses than channels, cover the whole bar before
        // sharing. Select the most distant unserved lens at each step.
        let mut selected = vec![pending.remove(0)];
        let gap = |i: usize, selected: &[usize]| {
            selected
                .iter()
                .map(|&j| distance(sites[i].center, sites[j].center))
                .fold(f32::INFINITY, f32::min)
        };
        while !pending.is_empty() && selected.len() < ROOF.len() {
            let at = (0..pending.len())
                .max_by(|&a, &b| gap(pending[a], &selected).total_cmp(&gap(pending[b], &selected)))
                .unwrap();
            selected.push(pending.remove(at));
        }
        let mut slots: Vec<_> = (0..ROOF.len()).collect();
        let mut unassigned = selected.clone();
        while !unassigned.is_empty() {
            let mut best = (f32::INFINITY, 0, 0);
            for (a, &index) in unassigned.iter().enumerate() {
                let [x, y, _] = sites[index].center;
                // Small bars use the forward and rear channels. Reserve
                // the sideways channels for bars with extra end modules.
                let half = if selected.len() <= 6 { 0.557 } else { 0.666 };
                let across = x.abs() * half / width;
                let along = if front - back < 0.04 {
                    0.081
                } else {
                    0.163 * (y - back) / (front - back) - 0.082
                };
                for (b, &slot) in slots.iter().enumerate() {
                    let [dx, dy] = ROOF_OFFSETS[slot];
                    let error = (dx - across).powi(2) + (dy - along).powi(2);
                    if error < best.0 {
                        best = (error, a, b);
                    }
                }
            }
            sites[unassigned.remove(best.1)].target = ROOF[slots.remove(best.2)][side];
        }
        for index in pending {
            let nearest = selected
                .iter()
                .min_by(|&&a, &&b| {
                    distance(sites[index].center, sites[a].center)
                        .total_cmp(&distance(sites[index].center, sites[b].center))
                })
                .unwrap();
            sites[index].target = sites[*nearest].target;
        }
    }
}

fn assign(sites: &mut [LampSite]) {
    let top = sites
        .iter()
        .map(|s| s.center[2])
        .fold(f32::NEG_INFINITY, f32::max);
    // Start with the outermost pair. Give an extra row of grille strobes
    // the bumper channels before sharing any channels.
    sites.sort_by(|a, b| b.center[0].abs().total_cmp(&a.center[0].abs()));
    assign_roof(sites, top);
    for i in 0..sites.len() {
        let (used, rest) = sites.split_at_mut(i);
        let site = &mut rest[0];
        if !site.target.is_empty() {
            continue;
        }
        let side = usize::from(site.center[0] > 0.);
        let group = channels(site.center, top);
        let alternate: &[Pair] = if group == GRILLE {
            FRONT
        } else if group == FRONT {
            GRILLE
        } else {
            &[]
        };
        let choices = group.iter().chain(alternate).map(|p| p[side]);
        site.target = choices
            .clone()
            .find(|&t| !used.iter().any(|s| s.target == t))
            .or_else(|| {
                used.iter()
                    .filter(|s| choices.clone().any(|t| s.target == t))
                    .min_by(|a, b| {
                        distance(a.center, site.center).total_cmp(&distance(b.center, site.center))
                    })
                    .map(|s| s.target)
            })
            .unwrap();
    }
}

// Many V bars have their LEDs recessed behind opaque reflector cups. Find
// the cover in front of the emitter at its actual height and lateral position.
fn cover_depth([x, y, z]: Point, [a, b, c]: [Point; 3]) -> Option<f32> {
    let cross = |p: Point, q: Point| (p[0] - a[0]) * (q[2] - a[2]) - (p[2] - a[2]) * (q[0] - a[0]);
    let det = cross(b, c);
    if det.abs() < 1e-8 {
        return None;
    }
    let p = [x, y, z];
    let u = cross(p, c) / det;
    let v = cross(b, p) / det;
    if u < 0. || v < 0. || u + v > 1. {
        return None;
    }
    Some(a[1] + u * (b[1] - a[1]) + v * (c[1] - a[1]) - y)
}

fn numbered(name: &str, prefix: &str) -> Option<u8> {
    name.strip_prefix(prefix)?.parse().ok().filter(|&n| n > 0)
}

impl Layout {
    pub fn measure(d: &Drawable, extras: Option<&[u8]>) -> Self {
        let Some(rig) = &d.skeleton else {
            return Self::default();
        };
        let names: Vec<_> = rig
            .bones
            .iter()
            .map(|b| b.name.to_ascii_lowercase())
            .collect();
        for lod in d.lods.iter().flatten() {
            let lamps = signals::lamps(lod, &d.shaders);
            // ELS conversions can retain empty siren dummies from the donor.
            let sirens = lamps.iter().any(|l| {
                l.number == signals::ALWAYS_ON
                    && names
                        .get(l.bone)
                        .is_some_and(|s| numbered(s, "siren").is_some())
            });
            let mut groups: BTreeMap<&str, Vec<&Lamp>> = BTreeMap::new();
            for lamp in lamps.iter().filter(|l| l.number == signals::ALWAYS_ON) {
                let Some(name) = names.get(lamp.bone) else {
                    continue;
                };
                let extra = if name == "extra_ten" {
                    Some(10)
                } else {
                    numbered(name, "extra_")
                };
                if numbered(name, "siren").is_some()
                    || (!sirens
                        && extra.is_some_and(|n| {
                            extras.map_or(n <= 12, |enabled| enabled.contains(&n))
                        }))
                {
                    groups.entry(name).or_default().push(lamp);
                }
            }
            if groups.len() < 2 {
                continue;
            }
            let mut result = vec![];
            for (name, mut lamps) in groups {
                sites(name, &mut lamps, &mut result);
            }
            assign(&mut result);
            let cover = |i: usize| names.get(i).is_some_and(|n| n.starts_with("siren_glass"));
            let glass = signals::faces(
                lod,
                |g| g.bone_palette.iter().flatten().any(|&b| cover(b as usize)),
                false,
            );
            for site in result
                .iter_mut()
                .filter(|s| s.target.starts_with("roof_siren"))
            {
                let depths = glass
                    .iter()
                    .filter(|f| cover(f.bone))
                    .filter_map(|f| cover_depth(site.center, f.corners));
                if let Some(d) = depths
                    .filter(|d| d.abs() < 0.12)
                    .min_by(|a, b| a.abs().total_cmp(&b.abs()))
                {
                    site.shift = d.signum() * (d.abs() - 0.006).max(0.);
                }
            }
            return Self(result);
        }
        Self::default()
    }

    pub fn joints(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.0.iter().map(|s| s.target)
    }

    pub(super) fn bind(&self, d: &mut Drawable) -> Result<usize, String> {
        if self.0.is_empty() {
            return Ok(0);
        }
        let rig = d.skeleton.as_ref().ok_or("Missing emergency light rig")?;
        let names: Vec<_> = rig
            .bones
            .iter()
            .map(|b| b.name.to_ascii_lowercase())
            .collect();
        let mut targets = BTreeMap::new();
        for site in &self.0 {
            if targets.contains_key(site.target) {
                continue;
            }
            if names.iter().any(|n| n == site.target) {
                return Err(format!("Already has joint {}", site.target));
            }
            let parent = names
                .iter()
                .position(|s| *s == site.source)
                .or_else(|| names.iter().position(|s| s == "chassis"))
                .unwrap_or(0);
            let points: Vec<_> = self
                .0
                .iter()
                .filter(|s| s.target == site.target)
                .map(|s| [s.center[0], s.center[1] + s.shift, s.center[2]])
                .collect();
            let index = signals::add_joint(d, site.target, parent, &points)?
                .ok_or_else(|| format!("Cannot place {}", site.target))?;
            targets.insert(site.target, index);
        }
        let mut count = 0;
        for lod in d.lods.iter_mut().flatten() {
            let mut masks = BTreeMap::new();
            for lamp in signals::lamps(lod, &d.shaders) {
                if lamp.number != signals::ALWAYS_ON {
                    continue;
                }
                let Some(source) = names.get(lamp.bone) else {
                    continue;
                };
                let Some((site_id, site)) = self
                    .0
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.source == *source)
                    .min_by(|(_, a), (_, b)| {
                        distance(a.center, lamp.at).total_cmp(&distance(b.center, lamp.at))
                    })
                else {
                    continue;
                };
                let key = (lamp.model, lamp.geometry);
                let n = lod.models[lamp.model].geometries[lamp.geometry]
                    .indices
                    .size()
                    / 3;
                let parts: &mut BTreeMap<(usize, usize), Vec<bool>> = masks.entry(key).or_default();
                parts
                    .entry((targets[site.target], site_id))
                    .or_insert_with(|| vec![false; n])[lamp.face] = true;
                count += 1;
            }
            for ((m, g), parts) in masks {
                let geometries = &mut lod.models[m].geometries;
                let original = &geometries[g];
                let mut keep = vec![true; original.indices.size() / 3];
                let mut added = Vec::new();
                for ((joint, site), mask) in parts {
                    let mut own = _subset(original, &mask);
                    let shift = self.0[site].shift;
                    if shift.abs() > 0.0001 {
                        let mut pts = crate::gta6::lamp_lenses::rows3_f32(&own.vertices.positions);
                        for p in &mut pts {
                            p[1] += shift;
                        }
                        own.vertices.positions =
                            NdArray::from_f32(vec![pts.len(), 3], &pts.concat());
                    }
                    for (k, &marked) in keep.iter_mut().zip(&mask) {
                        *k &= !marked;
                    }
                    // All selected faces have one full-weight joint. Keep their weights.
                    let indices = own.vertices.blend_indices.as_mut().unwrap();
                    *indices = NdArray::from_u8(indices.shape.clone(), &vec![0; indices.size()]);
                    own.bone_palette = Some(vec![joint as i64]);
                    // Remove V's always-on lamp number before daytime strips
                    // and turn signals claim these faces. VI uses the joint.
                    own.vertices.colors.clear();
                    own.extras.set("emergency_reflector", true);
                    added.push(own);
                }
                geometries[g] = if keep.contains(&true) {
                    _subset(original, &keep)
                } else {
                    added.pop().unwrap()
                };
                geometries.extend(added);
            }
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::signals::tests::car;
    use super::*;

    #[test]
    fn els_splits_one_extra_across_ends_and_ignores_dummies_and_disabled_lamps(
    ) -> Result<(), String> {
        let mut frag = car(&[
            (3, 0, [-0.4, 2.5, 0.3], 0.1, 0.02),
            (3, 0, [0.4, -2.5, 0.2], 0.1, 0.02),
            (4, 0, [0.2, -0.4, 1.3], 0.1, 0.02),
            (5, 0, [0.3, -0.4, 1.3], 0.1, 0.02),
            (3, 14, [-0.4, 2.5, 0.3], 0.1, 0.02),
        ]);
        let d = &mut frag.drawable;
        let bones = &mut d.skeleton.as_mut().unwrap().bones;
        for (i, name) in [
            (1, "siren1"),
            (2, "siren6"),
            (3, "extra_5"),
            (4, "extra_ten"),
            (5, "extra_12"),
        ] {
            bones[i].name = name.into();
        }
        let layout = Layout::measure(d, Some(&[5, 10]));
        assert_eq!(layout.joints().count(), 3);
        assert_eq!(layout.bind(d)?, 6);
        let bones = &d.skeleton.as_ref().unwrap().bones;
        let geos = &d.lods[0].as_ref().unwrap().models[0].geometries;
        let names: Vec<_> = geos
            .iter()
            .map(|g| {
                bones[g.bone_palette.as_ref().unwrap()[0] as usize]
                    .name
                    .as_str()
            })
            .collect();
        assert_eq!(
            names,
            [
                "emg_grill_bar1_siren1",
                "emg_bump_r_bar2_siren1",
                "roof_siren4",
                "extra_12",
                "extra_5"
            ]
        );
        assert_eq!(geos[4].vertices.colors[0].as_ref().unwrap().get_int(3), 14);
        Ok(())
    }

    #[test]
    fn opposite_faces_on_one_bar_use_independent_channels() {
        let mut frag = car(&[
            (3, 0, [-0.2, 0.07, 1.0], 0.08, 0.02),
            (3, 0, [-0.2, -0.07, 1.0], 0.08, 0.02),
            (4, 0, [0.2, 0.07, 1.0], 0.08, 0.02),
            (4, 0, [0.2, -0.07, 1.0], 0.08, 0.02),
        ]);
        let d = &mut frag.drawable;
        let bones = &mut d.skeleton.as_mut().unwrap().bones;
        bones[3].name = "siren1".into();
        bones[4].name = "siren2".into();
        let layout = Layout::measure(d, None);
        assert_eq!(
            layout
                .joints()
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            4
        );
    }

    #[test]
    fn cover_intersection_tracks_sloped_glass_only_over_the_lamp() {
        let glass = [[0., 0.05, 0.9], [0.3, 0.08, 0.9], [0., 0.05, 1.1]];
        assert!((cover_depth([0.1, 0., 1.], glass).unwrap() - 0.06).abs() < 1e-5);
        assert_eq!(cover_depth([0.2, 0., 1.], glass), None);
        assert_eq!(cover_depth([0.1, 0., 1.], [[0.; 3]; 3]), None);
    }

    #[test]
    fn dense_roof_shares_only_with_nearby_lamps_on_the_same_side() {
        let mut sites: Vec<_> = (-10..=10)
            .filter(|&x| x != 0)
            .map(|x| LampSite {
                source: format!("siren{x}"),
                center: [x as f32 * 0.05, 0., 1.],
                shift: 0.,
                target: "",
            })
            .collect();
        assign(&mut sites);
        let unique: std::collections::BTreeSet<_> = sites.iter().map(|s| s.target).collect();
        assert_eq!(unique.len(), 16);
        for s in &sites {
            assert_eq!(light_type(s.target), Some(ROOF_TYPE));
            assert!(ROOF
                .iter()
                .any(|p| p[usize::from(s.center[0] > 0.)] == s.target));
        }
    }
}
