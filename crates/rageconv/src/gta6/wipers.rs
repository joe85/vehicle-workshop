//! Detect paired, parallel front wipers and a separately mounted hatch wiper.
//! A single V bone can carry both wipers, the cowl and engine accessories.
//! Only confirmed arm components may move to accommodate a new pivot.
use crate::hashes::bone_tag;
use crate::ir::{ConversionReport, Drawable, Geometry, Lod};
use crate::skeleton::derive::{apply_plan, DerivationPlan, DerivedBone, GeomView};
use crate::skeleton::la::M4;
use crate::value::NdArray;
use std::collections::{BTreeMap, HashMap, HashSet};

type Point = [f32; 3];
fn sub(a: Point, b: Point) -> Point {
    [0, 1, 2].map(|k| a[k] - b[k])
}
fn cross([a, b, c]: Point, [x, y, z]: Point) -> Point {
    [b * z - c * y, c * x - a * z, a * y - b * x]
}
fn unit(a: Point) -> Option<Point> {
    let n = a.iter().map(|v| v * v).sum::<f32>().sqrt();
    (n > 1e-5 && n.is_finite()).then(|| a.map(|v| v / n))
}

#[derive(Clone, Copy, Debug)]
struct Bounds {
    lo: Point,
    hi: Point,
}
impl Bounds {
    fn empty() -> Self {
        Self {
            lo: [f32::INFINITY; 3],
            hi: [f32::NEG_INFINITY; 3],
        }
    }
    fn push(&mut self, p: Point) {
        for k in 0..3 {
            self.lo[k] = self.lo[k].min(p[k]);
            self.hi[k] = self.hi[k].max(p[k]);
        }
    }
    fn size(self) -> Point {
        sub(self.hi, self.lo)
    }
    fn center(self) -> Point {
        [0, 1, 2].map(|k| (self.hi[k] + self.lo[k]) * 0.5)
    }
}

fn windshield(lod: &Lod, bone: usize) -> Option<Bounds> {
    let mut b = Bounds::empty();
    for g in lod.models.iter().flat_map(|m| &m.geometries) {
        if !g
            .bone_palette
            .as_ref()
            .is_some_and(|p| p.contains(&(bone as i64)))
        {
            continue;
        }
        let Some(v) = GeomView::new(g) else { continue };
        for i in 0..v.count() {
            if v.palette.get(v.dominant(i) as usize) == Some(&(bone as i64)) {
                b.push(v.positions[i]);
            }
        }
    }
    let [x, y, z] = b.size();
    ((0.9..2.5).contains(&x)
        && (0.18..1.6).contains(&y)
        && (0.24..1.3).contains(&z)
        && b.center()[0].abs() < 0.12)
        .then_some(b)
}

struct Piece {
    model: usize,
    geometry: usize,
    bone: usize,
    bounds: Bounds,
    vertices: Vec<usize>,
    ends: [Point; 2],
}

// Weld position seams for identification only. Include every triangle of a
// connected component, even when only part of it is near the windshield.
fn components(
    g: &Geometry,
    model: usize,
    geometry: usize,
    glass: Bounds,
    rear: bool,
) -> Vec<Piece> {
    let Some(v) = GeomView::new(g) else {
        return vec![];
    };
    let along = usize::from(rear);
    let near = |p: Point| {
        if rear {
            p[1] >= glass.lo[1] - 0.1
                && p[1] <= glass.hi[1] + 0.05
                && p[2] >= glass.lo[2] - 0.06
                && p[2] <= glass.hi[2] + 0.09
        } else {
            (p[1] - glass.hi[1]).abs() < 0.28 && (p[2] - glass.lo[2]).abs() < 0.16
        }
    };
    if !v.positions.iter().any(|&p| near(p)) {
        return vec![];
    }
    let mut root: Vec<usize> = (0..v.count()).collect();
    fn find(r: &mut [usize], mut i: usize) -> usize {
        while r[i] != i {
            r[i] = r[r[i]];
            i = r[i]
        }
        i
    }
    let mut welded = HashMap::new();
    for f in &v.faces {
        if f.iter().any(|&i| i >= v.count()) {
            return vec![];
        }
        for &i in f {
            let node = find(&mut root, i);
            let key = v.positions[i].map(|x| (x * 10000.).round() as i32);
            if let Some(&j) = welded.get(&key) {
                let other = find(&mut root, j);
                root[other] = node;
            } else {
                welded.insert(key, i);
            }
            let first = find(&mut root, f[0]);
            root[first] = node;
        }
    }
    let mut groups = BTreeMap::<usize, Vec<usize>>::new();
    for i in 0..v.count() {
        let j = find(&mut root, i);
        groups.entry(j).or_default().push(i);
    }
    groups
        .into_values()
        .filter_map(|vertices| {
            if vertices.len() < 4 || !near(v.positions[vertices[0]]) {
                return None;
            }
            let bone = *v.palette.get(v.dominant(vertices[0]) as usize)?;
            let mut bounds = Bounds::empty();
            for &i in &vertices {
                if v.max_weight(i) != 255 || v.palette.get(v.dominant(i) as usize) != Some(&bone) {
                    return None;
                }
                bounds.push(v.positions[i]);
            }
            let [w, l, h] = bounds.size();
            let oversized = if rear {
                w > 0.36 || l > 0.84 || h > 0.45
            } else {
                w > 0.94 || l > 0.33 || h > 0.16
            };
            if oversized || !near(bounds.center()) {
                return None;
            }
            let ends = [bounds.lo[along], bounds.hi[along]].map(|x| {
                let mut end = Bounds::empty();
                for &i in &vertices {
                    let p = v.positions[i];
                    if (p[along] - x).abs() < 0.027 {
                        end.push(p)
                    }
                }
                end.center()
            });
            Some(Piece {
                model,
                geometry,
                bone: bone as usize,
                bounds,
                vertices,
                ends,
            })
        })
        .collect()
}

struct PairSide {
    blade: usize,
    arm: usize,
    base: Point,
    hinge: Point,
}
fn identify(pieces: &[Piece], glass: Bounds, direction: f32) -> Option<[PairSide; 2]> {
    let width = glass.size()[0];
    let side = |right: bool| -> Option<PairSide> {
        let mut matches = vec![];
        for (blade, p) in pieces.iter().enumerate() {
            let [w, l, h] = p.bounds.size();
            let [x, y, z] = p.bounds.center();
            if !(0.25..0.51).contains(&(w / width))
                || l > 0.38 * w
                || h > 0.055
                || !(-0.20..=0.055).contains(&(y - glass.hi[1]))
                || !(-0.015..0.115).contains(&(z - glass.lo[2]))
                || !(if right { 0.14..0.40 } else { -0.24..0.0 }).contains(&(direction * x / width))
            {
                continue;
            }
            for (arm, a) in pieces.iter().enumerate() {
                if p.bone != a.bone || p.model != a.model || blade == arm {
                    continue;
                }
                let [base, tip] = a.oriented(direction);
                let [dx, dy, dz] = sub(tip, [x, y, z]);
                let [length, _, rise] = a.bounds.size();
                if !(0.23..0.45).contains(&(length / width))
                    || rise < 0.04
                    || dx.abs() > 0.13
                    || dy.abs() > 0.087
                    || dz.abs() > 0.058
                    || !(0.025..0.16).contains(&(z - base[2]))
                    || (base[1] - glass.hi[1]).abs() > 0.16
                    || !(if right { -0.16..0.09 } else { -0.49..-0.22 })
                        .contains(&(direction * base[0] / width))
                {
                    continue;
                }
                matches.push(PairSide {
                    arm,
                    blade,
                    base,
                    hinge: [x, y, z],
                });
            }
        }
        // The rubber, frame and trim may have separate, coincident strips.
        // Reject competing pivots or separated blades rather than guessing.
        matches.sort_by(|a, b| {
            pieces[b.blade].bounds.size()[0].total_cmp(&pieces[a.blade].bounds.size()[0])
        });
        let best = matches.first()?;
        if matches
            .iter()
            .any(|m| m.arm != best.arm || sub(m.hinge, best.hinge).iter().any(|x| x.abs() > 0.045))
        {
            return None;
        }
        matches.into_iter().next()
    };
    let [a, b] = [side(false)?, side(true)?];
    let span = direction * (b.hinge[0] - a.hinge[0]);
    if !(0.26..0.56).contains(&(span / width))
        || (a.base[2] - b.base[2]).abs() > 0.09
        || a.arm == b.blade
        || b.arm == a.blade
        || a.arm == b.arm
    {
        return None;
    }
    Some([a, b])
}

impl Piece {
    fn oriented(&self, direction: f32) -> [Point; 2] {
        if direction > 0. {
            self.ends
        } else {
            [self.ends[1], self.ends[0]]
        }
    }
}

// The stock arm sweeps about local Z. Local X points along the parked
// linkage and negative local Y runs up the glass toward the roof.
fn frame(origin: Point, axis: Point, up: Point) -> Option<M4> {
    let x = unit(axis)?;
    let z = unit(cross(up, x))?;
    let y = cross(z, x);
    if z[2].abs() < 0.3 || z[1].abs() < 0.05 {
        return None;
    }
    let mut m = [[0.; 4]; 4];
    for k in 0..3 {
        m[k] = [x[k] as f64, y[k] as f64, z[k] as f64, origin[k] as f64]
    }
    m[3][3] = 1.;
    Some(m)
}

fn plan(pieces: &[Piece], pair: &[PairSide; 2], glass: Bounds) -> Option<DerivationPlan> {
    let mut plan = DerivationPlan::new("native");
    let [_, dy, dz] = glass.size();
    let up = [0., -dy, dz];
    for (side, p) in ["lf", "rf"].into_iter().zip(pair) {
        let arm = frame(p.base, sub(p.hinge, p.base), up)?;
        let [a, b] = pieces[p.blade].oriented(p.hinge[0] - p.base[0]);
        let blade = frame(p.hinge, sub(b, a), up)?;
        append_linkage(&mut plan, side, "chassis", arm, blade);
    }
    Some(plan)
}

fn append_linkage(plan: &mut DerivationPlan, side: &str, mount: &str, arm: M4, blade: M4) {
    for (part, world, parent, role) in [
        ("arm", arm, mount.to_string(), "wiper_mover"),
        ("blade", blade, format!("wiper_arm_{side}_mover"), "wiper"),
    ] {
        let leaf = format!("wiper_{part}_{side}");
        let pivot = format!("{leaf}_parent");
        let mover = format!("{leaf}_mover");
        for (name, parent, role) in [
            (&pivot, &parent, "wiper"),
            (&mover, &pivot, role),
            (&leaf, &mover, "wiper"),
        ] {
            plan.bones.push(DerivedBone::new(
                name,
                parent,
                world,
                role,
                "windshield wiper components",
                vec![mount.into()],
                "VN hierarchy, estimated pivot and sweep plane",
                vec![],
            ));
        }
    }
}

fn assignment(i: usize, pieces: &[Piece], pair: &[PairSide; 2]) -> Option<usize> {
    let part = &pieces[i];
    let mut target = None;
    for (side, w) in pair.iter().enumerate() {
        let blade = &pieces[w.blade];
        if i == w.arm {
            return Some(side * 6 + 2);
        }
        if i == w.blade {
            return Some(side * 6 + 5);
        }
        if part.model != blade.model || part.bone != blade.bone {
            continue;
        }
        // Material seams can split the arm housing, pivot cap and hook
        // from the spine. Don't leave these parked while the arm sweeps.
        let direction = w.hinge[0] - w.base[0];
        let [base, tip] = pieces[w.arm].oriented(direction);
        let close = |a, b, r: f32| sub(a, b).into_iter().map(|x| x * x).sum::<f32>() < r * r;
        let [start, end] = part.oriented(direction);
        if (close(start, tip, 0.014) && close(end, w.hinge, 0.06))
            || (part.bounds.size()[0] < 0.06 && close(part.bounds.center(), base, 0.03))
            || (close(end, tip, 0.014) && close(start, base, 0.085))
        {
            return Some(side * 6 + 2);
        }
        let [a, b] = blade.ends;
        // Include the rubber and the articulated strip supports. Test both
        // ends against the blade line so adjacent cowl trim stays fixed.
        if part.ends.iter().all(|p| {
            let u = (p[0] - a[0]) / (b[0] - a[0]);
            (-0.04..=1.04).contains(&u)
                && (1..3).all(|k| (p[k] - a[k] - u * (b[k] - a[k])).abs() < 0.046)
        }) {
            if target.is_some() {
                return None;
            }
            target = Some(side * 6 + 5);
        }
    }
    target
}

fn detect(
    d: &Drawable,
    lod: &Lod,
    wind: usize,
) -> Option<(DerivationPlan, Vec<Piece>, [PairSide; 2])> {
    let glass = windshield(lod, wind)?;
    if glass.hi[1] <= 0. {
        return None;
    }
    let bones = &d.skeleton.as_ref()?.bones;
    let mut pieces = vec![];
    for (mi, m) in lod.models.iter().enumerate() {
        for (gi, g) in m.geometries.iter().enumerate() {
            let Some(shader) = d
                .shaders
                .get(g.shader_index as usize)
                .and_then(|s| s.name.as_deref())
            else {
                continue;
            };
            if !matches!(
                shader,
                "vehicle_mesh" | "vehicle_detail2" | "vehicle_detail"
            ) {
                continue;
            }
            pieces.extend(components(g, mi, gi, glass, false).into_iter().filter(|c| {
                bones.get(c.bone).is_some_and(|b| {
                    let name = b.name.to_ascii_lowercase();
                    matches!(name.as_str(), "chassis" | "bodyshell" | "body")
                        || name.starts_with("misc_")
                        || name.contains("wiper")
                })
            }));
        }
    }
    let pair = match (identify(&pieces, glass, 1.), identify(&pieces, glass, -1.)) {
        (Some(p), None) | (None, Some(p)) => p,
        _ => return None,
    };
    let mut rig = plan(&pieces, &pair, glass)?;
    let pane = surface(d, lod, wind);
    let [_, dy, dz] = glass.size();
    let up = unit([0., -dy, dz])?;
    for (i, p) in pair.iter().enumerate() {
        let direction = (p.hinge[0] - p.base[0]).signum();
        let strips: Vec<_> = pieces
            .iter()
            .enumerate()
            .filter(|(k, part)| {
                part.bounds.size()[0] > 0.8 * pieces[p.blade].bounds.size()[0]
                    && assignment(*k, &pieces, &pair) == Some(i * 6 + 5)
            })
            .map(|(_, part)| part)
            .collect();
        if let Some(frame) = fitted_arm(
            lod,
            &pane,
            &strips,
            p,
            up,
            FRONT_SWEEP[i],
            direction,
            i == 0,
        ) {
            for b in &mut rig.bones[i * 6..i * 6 + 3] {
                b.world = frame;
            }
        }
    }
    Some((rig, pieces, pair))
}

pub(super) fn prepare(d: &Drawable, report: &mut ConversionReport) -> Option<Drawable> {
    let mut result = prepare_front(d, report);
    bind_rear(d, &mut result, report)?;
    result
}

fn prepare_front(d: &Drawable, report: &mut ConversionReport) -> Option<Drawable> {
    let sk = d.skeleton.as_ref()?;
    let wind = sk
        .bones
        .iter()
        .position(|b| b.name.eq_ignore_ascii_case("windscreen"))?;
    if !sk
        .bones
        .iter()
        .any(|b| b.name.eq_ignore_ascii_case("chassis"))
        || sk
            .bones
            .iter()
            .any(|b| b.name.to_ascii_lowercase().starts_with("wiper_arm_"))
    {
        return None;
    }
    let mut result: Option<Drawable> = None;
    let mut mounts = None;
    let mut driver_mount = [0.; 3];
    for (li, lod) in d
        .lods
        .iter()
        .enumerate()
        .filter_map(|(i, l)| l.as_ref().map(|l| (i, l)))
    {
        let Some((plan, pieces, pair)) = detect(d, lod, wind) else {
            continue;
        };
        if result.is_none() {
            let mut tags: HashSet<_> = sk.bones.iter().map(|b| bone_tag(&b.name)).collect();
            if plan.bones.iter().any(|b| !tags.insert(bone_tag(&b.name))) {
                return None;
            }
            let rig = apply_plan(sk, &plan).ok()?;
            driver_mount = crate::skeleton::la::trans(&plan.bones[0].world).map(|x| x as f32);
            let mut rebound = d.clone();
            rebound.skeleton = Some(rig);
            mounts = Some([pair[0].base, pair[1].base]);
            result = Some(rebound);
        }
        if mounts
            .as_ref()?
            .iter()
            .zip(&pair)
            .any(|(&p, w)| sub(p, w.base).iter().any(|v| v.abs() > 0.05))
        {
            continue;
        }
        let mut bindings = Bindings::new();
        for (i, part) in pieces.iter().enumerate() {
            if let Some(target) = assignment(i, &pieces, &pair) {
                bindings
                    .entry((part.model, part.geometry))
                    .or_default()
                    .extend(part.vertices.iter().map(|&v| (v, target)));
            }
        }
        let driver = &pair[0];
        bind(
            result.as_mut()?.lods[li].as_mut()?,
            bindings,
            sk.bones.len(),
            Some((driver.base, driver.hinge[0], driver_mount)),
        )?;
        report.add("approximation","skeleton",format!("LOD {li}: paired front wipers, driver pivot {driver_mount:.3?}, passenger pivot {:.3?}",pair[1].base));
    }
    result
}

type Bindings = BTreeMap<(usize, usize), Vec<(usize, usize)>>;
fn bind(
    lod: &mut Lod,
    bindings: Bindings,
    first: usize,
    adjustment: Option<(Point, f32, Point)>,
) -> Option<()> {
    for ((mi, gi), bind) in bindings {
        let g = &mut lod.models[mi].geometries[gi];
        let view = GeomView::new(g)?;
        let pal = g.bone_palette.as_mut()?;
        let bi = g.vertices.blend_indices.as_mut()?;
        let mut ids: Vec<u16> = view.bi.iter().map(|&v| v as u16).collect();
        let mut positions = None;
        for (vertex, role) in bind {
            // Move only the arm base with its new pivot, tapering the
            // correction to zero at the blade linkage.
            if let Some((old, tip, new)) =
                adjustment.filter(|(old, _, new)| role == 2 && (old[0] - new[0]).abs() > 0.001)
            {
                let xyz = positions.get_or_insert_with(|| g.vertices.positions.to_f32());
                let t = ((xyz[vertex * 3] - old[0]) / (tip - old[0])).clamp(0., 1.);
                for k in 0..2 {
                    xyz[vertex * 3 + k] += (new[k] - old[k]) * (1. - t);
                }
            }
            let j = (first + role) as i64;
            let slot = match pal.iter().position(|&b| b == j) {
                Some(i) => i,
                None => {
                    pal.push(j);
                    pal.len() - 1
                }
            };
            ids[vertex * view.k + view.argmax(vertex)] = u16::try_from(slot).ok()?;
        }
        *bi = NdArray::from_u16(bi.shape.clone(), &ids);
        if let Some(xyz) = positions {
            g.vertices.positions = NdArray::from_f32(g.vertices.positions.shape.clone(), &xyz);
        }
    }
    Some(())
}

// An upright blade and a separate arm on the hatch. Require the arm
// to connect a lower pivot to the blade, away from the centre brake lamp.
fn rear_parts(
    d: &Drawable,
    lod: &Lod,
    wind: usize,
    boot: usize,
) -> Option<(DerivationPlan, Bindings)> {
    let glass = windshield(lod, wind)?;
    let [width, dy, dz] = glass.size();
    let up = unit([0., dy, dz])?;
    let mut parts = vec![];
    for (mi, m) in lod.models.iter().enumerate() {
        for (gi, g) in m.geometries.iter().enumerate() {
            if !g
                .bone_palette
                .as_ref()
                .is_some_and(|p| p.contains(&(boot as i64)))
                || !matches!(
                    d.shaders
                        .get(g.shader_index as usize)
                        .and_then(|s| s.name.as_deref()),
                    Some("vehicle_mesh" | "vehicle_detail2" | "vehicle_detail")
                )
            {
                continue;
            }
            parts.extend(
                components(g, mi, gi, glass, true)
                    .into_iter()
                    .filter(|p| p.bone == boot),
            );
        }
    }
    let mut matches = vec![];
    for (i, p) in parts.iter().enumerate() {
        let [x, _, _] = p.bounds.center();
        let [w, l, h] = p.bounds.size();
        if !(0.22..0.47).contains(&(x.abs() / width))
            || w > 0.055
            || !(0.38..0.82).contains(&(l / dy))
            || (h / l - dz / dy).abs() > 0.19
            || p.ends[0][2] >= p.ends[1][2]
        {
            continue;
        }
        for (a, arm) in parts.iter().enumerate() {
            let [base, end] = arm.ends;
            if arm.model != p.model
                || arm.bounds.size()[1] < 0.19
                || base[0] * x <= 0.
                || !(0.055..0.34).contains(&(x.abs() - base[0].abs()))
                || (base[1] - glass.lo[1]).abs() > 0.16
                || (base[2] - glass.lo[2]).abs() > 0.12
                || (end[0] - x).abs() > 0.04
                || (end[1] - p.bounds.center()[1]).abs() > 0.075
                || (end[2] - p.bounds.center()[2]).abs() > 0.06
            {
                continue;
            }
            matches.push(PairSide {
                blade: i,
                arm: a,
                base,
                hinge: p.bounds.center(),
            });
        }
    }
    matches.sort_by_key(|p| parts[p.blade].vertices.len());
    let p = matches.first()?;
    if matches
        .iter()
        .any(|m| m.arm != p.arm || sub(m.hinge, p.hinge).iter().any(|x| x.abs() > 0.035))
    {
        return None;
    }
    let strip = &parts[p.blade];
    let direction = p.hinge[0].signum();
    let pane = surface(d, lod, wind);
    let arm = fitted_arm(lod, &pane, &[strip], p, up, REAR_SWEEP, direction, false)?;
    let [a, b] = strip.ends;
    let tangent = unit(sub(b, a))?;
    let blade = frame(p.hinge, tangent, [direction, 0., 0.])?;
    let mut plan = DerivationPlan::new("native");
    append_linkage(&mut plan, "lr", "boot", arm, blade);
    let mut bindings = Bindings::new();
    for (i, part) in parts.iter().enumerate() {
        if part.model != strip.model {
            continue;
        }
        let target = if i == p.arm {
            2
        } else if part.ends.iter().all(|&q| {
            let r = sub(q, a);
            let t = dot(r, tangent);
            (-0.02..=dot(sub(b, a), tangent) + 0.02).contains(&t)
                && (q[0] - a[0]).abs() < 0.022
                && (q[2] - a[2] - t * tangent[2]).abs() < 0.048
        }) {
            5
        } else {
            continue;
        };
        bindings
            .entry((part.model, part.geometry))
            .or_default()
            .extend(part.vertices.iter().map(|&v| (v, target)));
    }
    Some((plan, bindings))
}

fn bind_rear(
    d: &Drawable,
    result: &mut Option<Drawable>,
    report: &mut ConversionReport,
) -> Option<()> {
    let bones = &d.skeleton.as_ref()?.bones;
    let joint = |name: &str| bones.iter().position(|b| b.name.eq_ignore_ascii_case(name));
    let (Some(wind), Some(boot)) = (joint("windscreen_r"), joint("boot")) else {
        return Some(());
    };
    if joint("wiper_arm_lr_parent").is_some() {
        return Some(());
    }
    let mut start = None;
    for (li, level) in d.lods.iter().enumerate() {
        let Some((plan, bindings)) = level
            .as_ref()
            .and_then(|lod| rear_parts(d, lod, wind, boot))
        else {
            continue;
        };
        let base = crate::skeleton::la::trans(&plan.bones[0].world);
        if start.is_none() {
            let rig = result.as_ref().unwrap_or(d).skeleton.as_ref()?;
            let mut tags: HashSet<_> = rig.bones.iter().map(|b| bone_tag(&b.name)).collect();
            if plan.bones.iter().any(|b| !tags.insert(bone_tag(&b.name))) {
                return Some(());
            }
            start = Some((rig.bones.len(), base));
            let next = apply_plan(rig, &plan).ok()?;
            result.get_or_insert_with(|| d.clone()).skeleton = Some(next);
        }
        let (first, mount) = start?;
        if (0..3).any(|k| (base[k] - mount[k]).abs() > 0.04) {
            continue;
        }
        bind(result.as_mut()?.lods[li].as_mut()?, bindings, first, None)?;
        report.add(
            "approximation",
            "skeleton",
            format!("LOD {li}: hatch wiper at {mount:.3?}"),
        );
    }
    Some(())
}

// Native glass carries a separate bucket-1 sweep surface skinned to the
// windshield. Project a radial grid onto the *source* pane. Reject samples
// outside the glass instead of extending the mask onto the pillars or hood.
fn dot(a: Point, b: Point) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn project(glass: &[[Point; 3]], up: Point, x: f32, y: f32) -> Option<Point> {
    let normal = if up[1] > 0. {
        [0., -up[2], up[1]]
    } else {
        [0., up[2], -up[1]]
    };
    let mut best = None;
    for &[a, b, c] in glass {
        let ab = sub(b, a);
        let ac = sub(c, a);
        let by = dot(ab, up);
        let cy = dot(ac, up);
        let det = ab[0] * cy - ac[0] * by;
        if det.abs() < 1e-8 {
            continue;
        }
        let dx = x - a[0];
        let dy = y - dot(a, up);
        let u = (dx * cy - dy * ac[0]) / det;
        let v = (ab[0] * dy - by * dx) / det;
        if u >= 0. && v >= 0. && u + v <= 1. {
            let p = [0, 1, 2].map(|k| a[k] + u * ab[k] + v * ac[k]);
            if best.is_none_or(|old| dot(p, normal) > dot(old, normal)) {
                best = Some(p)
            }
        }
    }
    best
}

// Stock sweep endpoints estimated from the parked and fully swept edges
// of the native windshield mask, measured in each arm's local frame.
const FRONT_SWEEP: [f32; 2] = [-1.86, -1.36];
// Estimate for an upright hatch wiper rotating toward the opposite side.
const REAR_SWEEP: f32 = 1.85;

fn offset(p: Point, axis: Point, amount: f32) -> Point {
    [0, 1, 2].map(|k| p[k] + axis[k] * amount)
}

fn rotate(p: Point, pivot: Point, axis: Point, angle: f32) -> Point {
    let r = sub(p, pivot);
    let (s, c) = angle.sin_cos();
    offset(
        offset(offset(pivot, r, c), cross(axis, r), s),
        axis,
        dot(axis, r) * (1. - c),
    )
}

fn surface(d: &Drawable, lod: &Lod, wind: usize) -> Vec<[Point; 3]> {
    let mut pane = vec![];
    for g in lod.models.iter().flat_map(|m| &m.geometries) {
        if !g
            .bone_palette
            .as_ref()
            .is_some_and(|p| p.contains(&(wind as i64)))
            || !d
                .shaders
                .get(g.shader_index as usize)
                .and_then(|s| s.name.as_deref())
                .is_some_and(|s| s.contains("glass"))
        {
            continue;
        }
        let Some(v) = GeomView::new(g) else { continue };
        for f in &v.faces {
            if f.iter()
                .all(|&i| i < v.count() && v.dominant_bone(i) == wind as i64)
            {
                pane.push(f.map(|i| v.positions[i]));
            }
        }
    }
    pane
}

// Estimate one fixed hinge axis from the actual curved glass. Compare
// the rubber's inside edge at several points throughout the stroke.
// A penetration costs more than the same amount of clearance.
fn fitted_arm(
    lod: &Lod,
    pane: &[[Point; 3]],
    strips: &[&Piece],
    p: &PairSide,
    up: Point,
    angle: f32,
    direction: f32,
    driver: bool,
) -> Option<M4> {
    if pane.is_empty() || pane.len() > 6000 {
        return None;
    }
    let rear = angle > 0.;
    let normal = if rear {
        [0., -up[2], up[1]]
    } else {
        [0., up[2], -up[1]]
    };
    let k = if rear { 1 } else { 0 };
    let mut strip = [None; 17];
    let blade = strips.first()?;
    for component in strips {
        let g = &lod.models[component.model].geometries[component.geometry];
        let view = GeomView::new(g)?;
        for &i in &component.vertices {
            let v = view.positions[i];
            let u = (v[k] - blade.bounds.lo[k]) / blade.bounds.size()[k];
            let slot = &mut strip[(u * 16.).round().clamp(0., 16.) as usize];
            if slot.is_none_or(|q| dot(v, normal) < dot(q, normal)) {
                *slot = Some(v)
            }
        }
    }
    let samples: Vec<_> = strip.into_iter().flatten().collect();
    if samples.len() < 3 {
        return None;
    }
    let mut base = p.base;
    if driver {
        // The game supplies the animation angle. Find the smallest inboard
        // pivot correction that keeps the long blade off the A-pillar.
        let tip = blade.oriented(direction)[1];
        let travel = (p.hinge[0] - base[0]).abs() * 0.46;
        for step in 0..=32 {
            let shift = travel * step as f32 / 32.;
            base[0] = p.base[0] + direction * shift;
            // Moving the pivot inboard also shortens the inner blade's
            // radius. Keep that end clear of the bottom edge of the pane.
            base[1] = p.base[1] - 0.08 * shift;
            let end = rotate(tip, base, normal.map(|x| direction * x), angle);
            if project(pane, up, end[0] - 0.015 * direction, dot(end, up)).is_some() {
                break;
            }
        }
    }
    let axis = |x: f32, y: f32| {
        unit(offset(offset(normal, [1., 0., 0.], x), up, y))
            .unwrap()
            .map(|v| v * direction)
    };
    let mut best = (f32::INFINITY, 0., 0.);
    for step in [0.08, 0.025, 0.007, 0.002] {
        let (_, cx, cy) = best;
        for i in -2..=2 {
            for j in -2..=2 {
                let x = cx + step * i as f32;
                let y = cy + step * j as f32;
                let z = axis(x, y);
                let mut sum = 0.;
                let mut worst = 0f32;
                let mut count = 0;
                for phase in 1..=10 {
                    for &r in &samples {
                        let v = rotate(r, base, z, angle * phase as f32 / 10.);
                        if let Some(hit) = project(pane, up, v[0], dot(v, up)) {
                            let gap = dot(sub(v, hit), normal) - 0.003;
                            sum += gap * gap;
                            worst = worst.min(gap);
                            count += 1;
                        }
                    }
                }
                if count < samples.len() * 6 {
                    continue;
                }
                let score = sum / count as f32 + 25. * worst * worst;
                if score < best.0 {
                    best = (score, x, y)
                }
            }
        }
    }
    if !best.0.is_finite() {
        return None;
    }
    let z = axis(best.1, best.2);
    let link = sub(p.hinge, base);
    let x = unit(offset(link, z, -dot(link, z)))?;
    let y = cross(z, x);
    let mut m = [[0.; 4]; 4];
    for i in 0..3 {
        m[i] = [x[i] as f64, y[i] as f64, z[i] as f64, base[i] as f64]
    }
    m[3][3] = 1.;
    Some(m)
}

fn mask(d: &Drawable, lod: &Lod) -> Option<(usize, Geometry)> {
    let sk = d.skeleton.as_ref()?;
    let joint = |s: &str| sk.bones.iter().position(|b| b.name.eq_ignore_ascii_case(s));
    let blades = [joint("wiper_blade_lf")?, joint("wiper_blade_rf")?];
    let wind = joint("windscreen")?;
    let [_, dy, dz] = windshield(lod, wind)?.size();
    let up = unit([0., -dy, dz])?;
    let worlds = crate::skeleton::derive::worlds_any(&sk.bones).ok()?;
    let mut pane = vec![];
    let mut model = None;
    let mut strips = [Bounds::empty(); 2];
    for (mi, m) in lod.models.iter().enumerate() {
        for g in &m.geometries {
            if !g.bone_palette.as_ref().is_some_and(|p| {
                p.iter()
                    .any(|&i| i == wind as i64 || blades.contains(&(i as usize)))
            }) {
                continue;
            }
            let Some(v) = GeomView::new(g) else { continue };
            let glass = d
                .shaders
                .get(g.shader_index as usize)?
                .name
                .as_deref()?
                .contains("glass");
            for face in &v.faces {
                let ids = face.map(|i| v.dominant_bone(i) as usize);
                if ids != [ids[0]; 3] {
                    continue;
                }
                if ids[0] == wind && glass {
                    pane.push(face.map(|i| v.positions[i]));
                    model = Some(mi);
                } else if let Some(j) = blades.iter().position(|&b| b == ids[0]) {
                    for &i in face {
                        strips[j].push(v.positions[i]);
                    }
                }
            }
        }
    }
    let model = model?;
    let mut xyz = vec![];
    let mut uv = vec![];
    let mut colors = vec![];
    let mut indices = vec![];
    for (j, side) in ["lf", "rf"].iter().enumerate() {
        let base = crate::skeleton::la::trans(&worlds[joint(&format!("wiper_arm_{side}_parent"))?])
            .map(|v| v as f32);
        let delta = sub(strips[j].center(), base);
        let along = dot(delta, up);
        let radius = along.hypot(delta[0]);
        let half = strips[j].size()[0] * 0.5;
        if !radius.is_finite() || half < 0.1 || radius < 0.1 {
            return None;
        }
        let direction = delta[0].signum();
        let pivot = &worlds[joint(&format!("wiper_arm_{side}_parent"))?];
        let axis = [0, 1, 2].map(|k| pivot[k][2] as f32);
        let blade = &worlds[joint(&format!("wiper_blade_{side}_parent"))?];
        let tangent = [0, 1, 2].map(|k| blade[k][0] as f32);
        // A long strip can extend past the new spindle. Stop the mask
        // before the sweep reverses winding on the far side of the pivot.
        let inner = half.min(dot(delta, tangent) - 0.005);
        if inner <= 0. {
            return None;
        }
        let first = indices.len();
        let mut grid = [[None; 5]; 25];
        for row in 0..25 {
            let phase = row as f32 / 24.;
            for (col, u) in [0., 0.016, 0.5, 0.984, 1.].into_iter().enumerate() {
                let rest = offset(strips[j].center(), tangent, u * (half + inner) - inner);
                let swept = rotate(rest, base, axis, phase * FRONT_SWEEP[j]);
                let Some(p) = project(&pane, up, swept[0], dot(swept, up)) else {
                    continue;
                };
                grid[row][col] = Some((xyz.len() / 3) as u32);
                xyz.extend(p);
                uv.extend([u, 1. - phase]);
                // Right/left sweep progress in R/G, edge falloff in B.
                let mut color = [0u8, 0, 0, 255];
                color[1 - j] = (phase * 254.).round() as u8;
                if col == 0 || col == 4 || row == 0 || row == 24 {
                    color[2] = 254
                }
                colors.extend(color);
            }
        }
        for row in 1..25 {
            for col in 1..5 {
                if let (Some(a), Some(b), Some(c), Some(e)) = (
                    grid[row - 1][col - 1],
                    grid[row - 1][col],
                    grid[row][col],
                    grid[row][col - 1],
                ) {
                    indices.extend(if direction > 0. {
                        [a, c, b, a, e, c]
                    } else {
                        [a, b, c, a, c, e]
                    });
                }
            }
        }
        if indices.len() - first < 3 * 80 {
            return None;
        }
    }
    let n = xyz.len() / 3;
    let raw = Geometry {
        vertices: crate::ir::VertexData {
            positions: NdArray::from_f32(vec![n, 3], &xyz),
            colors: vec![Some(NdArray::from_u8(vec![n, 4], &colors))],
            uvs: vec![Some(NdArray::from_f32(vec![n, 2], &uv))],
            ..Default::default()
        },
        indices: NdArray::from_u32(vec![indices.len() / 3, 3], &indices),
        bone_palette: Some(vec![wind as i64]),
        ..Default::default()
    };
    let used = vec![true; indices.len() / 3];
    Some((model, super::lamp_lenses::_subset(&raw, &used)))
}

// Even a mask attached entirely to one windshield needs the native
// four-weight declaration. The default rigid layout elides slot 6.
fn encode_mask(g: &mut Geometry, wind: i64, bone_count: usize) -> Result<(), String> {
    use crate::geometry::encode::{encode_geometry, EncodeOptions};
    let joint = u16::try_from(wind).map_err(|_| "Invalid wiper mask joint")?;
    if joint as usize >= bone_count {
        return Err("Wiper mask joint outside skeleton".into());
    }
    let v = &mut g.vertices;
    let n = v.count();
    v.blend_indices = Some(NdArray::from_u16(vec![n, 4], &[joint, 0, 0, 0].repeat(n)));
    v.blend_weights = Some(NdArray::from_u8(vec![n, 4], &[255, 0, 0, 0].repeat(n)));
    let palette_count = Some(bone_count as i64);
    let mut layout = crate::geometry::vertexblock::default_layout(v, palette_count);
    layout.set(6, 0x26);
    layout.set(8, if bone_count > 256 { 0x4a } else { 0x25 });
    let options = EncodeOptions {
        palette_count,
        layout: Some(&layout),
        ..Default::default()
    };
    let enc = encode_geometry(v, &g.indices, &options)?;
    let metrics = crate::convert::geometry::metrics(v, &g.indices, &enc)?;
    g.extras.set("metrics", crate::value::Value::Dict(metrics));
    g.bone_palette = Some(if wind == 0 { vec![0] } else { vec![0, wind] });
    g.encoded = Some(Box::new(enc));
    Ok(())
}

pub(super) fn add_mask(
    d: &Drawable,
    lod: &Lod,
    models: &mut [crate::ir::Model],
    shaders: &mut Vec<crate::ir::Shader>,
    stage: &super::from_v::SkeletonStage,
    reg: &crate::materials::registry::ShaderRegistry,
    report: &mut ConversionReport,
) -> Result<(), String> {
    let Some((model, mut g)) = mask(d, lod) else {
        return Ok(());
    };
    let name = "windshield_wipermask";
    let wind = stage.remap[g.bone_palette.as_ref().unwrap()[0] as usize];
    encode_mask(&mut g, wind, stage.bones.len())?;
    let shader = if let Some(i) = shaders.iter().position(|s| s.name.as_deref() == Some(name)) {
        i
    } else {
        let mat = reg.instantiate(name, Some(1))?;
        shaders.push(crate::ir::Shader {
            name: mat.schema.name.clone(),
            name_hash: mat.schema.hash,
            draw_bucket: 1,
            material: Some(Box::new(mat)),
            ..Default::default()
        });
        shaders.len() - 1
    };
    g.shader_index = shader as i64;
    models[model].geometries.push(g);
    report.add(
        "approximation",
        "geometry",
        "Projected front wiper sweep mask onto the windshield",
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skeleton::derive::worlds_any;
    fn check_mask_streams(block: &crate::geometry::vertexblock::VertexBlock, wind: usize) {
        let registry = crate::validate::registry::load().unwrap();
        let shader = &registry["bd71bdbf"];
        for &slot in &shader.required_slots {
            assert!(
                block.slots.contains(slot as u32),
                "missing required mask slot {slot}"
            );
        }
        for (slot, _) in &block.slots.0 {
            assert!(shader.seen_slots.contains(&(*slot as i64)));
        }
        let data = crate::geometry::vertexblock::to_vertexdata(block).unwrap();
        let n = data.count();
        let bi = data.blend_indices.unwrap();
        let bw = data.blend_weights.unwrap();
        assert_eq!(bi.shape, [n, 4]);
        assert_eq!(bw.shape, [n, 4]);
        for i in 0..n {
            assert_eq!(bi.get_int(i * 4) as usize, wind);
            assert_eq!([0, 1, 2, 3].map(|k| bw.get_int(i * 4 + k)), [255, 0, 0, 0]);
        }
    }
    #[test]
    fn rigid_mask_preserves_required_streams_for_both_joint_widths() {
        for wind in [42, 322] {
            let mut g = Geometry {
                vertices: crate::ir::VertexData {
                    positions: NdArray::from_f32(vec![3, 3], &[0., 0., 0., 1., 0., 0., 0., 1., 1.]),
                    colors: vec![Some(NdArray::from_u8(
                        vec![3, 4],
                        &[0, 0, 254, 255].repeat(3),
                    ))],
                    uvs: vec![Some(NdArray::from_f32(
                        vec![3, 2],
                        &[0., 0., 1., 0., 0., 1.],
                    ))],
                    ..Default::default()
                },
                indices: NdArray::from_u32(vec![1, 3], &[0, 1, 2]),
                ..Default::default()
            };
            encode_mask(&mut g, wind as i64, wind + 1).unwrap();
            let enc = g.encoded.unwrap();
            let block =
                crate::geometry::vertexblock::parse(&enc.vertex_block, Some(&enc.declaration))
                    .unwrap();
            check_mask_streams(&block, wind);
        }
    }
    #[test]
    fn paired_links_require_two_unambiguous_pivots_in_either_direction() {
        let glass = Bounds {
            lo: [-0.75, 0.2, 0.65],
            hi: [0.75, 1., 1.15],
        };
        for dir in [1., -1.] {
            let piece = |mut a: Point, mut b: Point| {
                a[0] *= dir;
                b[0] *= dir;
                let mut bounds = Bounds::empty();
                bounds.push(a);
                bounds.push(b);
                let ends = if dir > 0. { [a, b] } else { [b, a] };
                Piece {
                    model: 0,
                    geometry: 0,
                    bone: 1,
                    bounds,
                    vertices: vec![],
                    ends,
                }
            };
            let arm = || piece([-0.59, 1., 0.65], [-0.12, 0.95, 0.72]);
            let mut parts = vec![
                arm(),
                piece([-0.36, 0.94, 0.71], [0.12, 0.96, 0.73]),
                piece([0., 1., 0.65], [0.43, 0.91, 0.72]),
                piece([0.22, 0.90, 0.71], [0.64, 0.92, 0.73]),
            ];
            assert!(identify(&parts[..3], glass, dir).is_none());
            let pair = identify(&parts, glass, dir).unwrap();
            assert_eq!(pair[0].arm, 0);
            assert_eq!(pair[1].blade, 3);
            assert_eq!(plan(&parts, &pair, glass).unwrap().bones.len(), 12);
            assert!(identify(&parts, glass, -dir).is_none());
            parts.push(arm());
            assert!(identify(&parts, glass, dir).is_none());
        }
    }
    #[test]
    fn opposite_glass_slopes_choose_the_exterior_and_keep_the_hinge_fixed() {
        let rear = [0., 0.8, 0.6];
        let outward = [0., -0.6, 0.8];
        let pane = [0., 0.01]
            .map(|gap| [[0., 0., 0.], [1., 0., 0.], rear].map(|v| offset(v, outward, gap)));
        let hit = project(&pane, rear, 0.2, 0.2).unwrap();
        assert!((dot(hit, outward) - 0.01).abs() < 1e-5);
        assert_eq!(rotate(hit, hit, outward, REAR_SWEEP), hit);
        let tip = rotate(rear, [0.; 3], outward, REAR_SWEEP);
        assert!(tip[0] < 0. && (dot(tip, tip) - 1.).abs() < 1e-5);
    }

    #[test]
    fn mask_projection_stays_on_the_outer_pane() {
        let glass = [0., 0.01].map(|y| [[0., y, 0.], [1., y, 0.], [0., y, 1.]]);
        let up = [0., 0., 1.];
        assert_eq!(project(&glass, up, 0.25, 0.25), Some([0.25, 0.01, 0.25]));
        assert_eq!(project(&glass, up, 0.75, 0.75), None);
    }
    #[test]
    fn sweep_frame_is_right_handed_and_rejects_degenerate_links() {
        let f = frame([0.; 3], [1., 0., 0.], [0., -2., 1.]).unwrap();
        assert!(f[1][2] > 0. && f[2][2] > 0.);
        assert!(frame([0.; 3], [0.; 3], [0., -1., 1.]).is_none());
    }
    #[test]
    #[ignore = "set WIPER_YFT to a car with two parallel front wipers"]
    fn paired_wipers_keep_source_mesh_and_use_native_joints() {
        let src = crate::gta5::read_yft(std::env::var_os("WIPER_YFT").unwrap()).unwrap();
        let mut report = ConversionReport::default();
        let quartered = crate::gta6::window_collision::quarter_windows(&src.fragment);
        let original = quartered.as_ref().unwrap_or(&src.fragment);
        let recovered = crate::gta6::recovery::recover(original, &mut report);
        let d = &recovered.as_ref().unwrap_or(original).drawable;
        let Some(draw) = prepare(d, &mut report) else {
            assert!(
                std::env::var_os("EXPECT_STATIC").is_some(),
                "No pair detected"
            );
            return;
        };
        assert!(
            std::env::var_os("EXPECT_STATIC").is_none(),
            "Unexpected detection"
        );
        let sk = draw.skeleton.as_ref().unwrap();
        let n = d.skeleton.as_ref().unwrap().bones.len();
        let rear = sk.bones.len() == n + 18;
        if std::env::var_os("EXPECT_REAR").is_some() {
            assert!(rear, "rear assembly missing");
        }
        assert_eq!(sk.bones.len(), n + if rear { 18 } else { 12 });
        let world = worlds_any(&sk.bones).unwrap();
        for (k, tag) in [
            65203, 58560, 26921, 55920, 31647, 40220, 50355, 59616, 28041, 5601, 30591, 39100,
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(sk.bones[n + k].tag, tag);
            assert_eq!(sk.bones[n + k].flags, if k % 6 == 1 { 0x77 } else { 7 });
            if k % 3 == 0 {
                eprintln!(
                    "{} {:.4?}",
                    sk.bones[n + k].name,
                    crate::skeleton::la::trans(&world[n + k])
                );
            }
        }
        if rear {
            assert_eq!(
                sk.bones[n + 12..].iter().map(|b| b.tag).collect::<Vec<_>>(),
                [64755, 32847, 26933, 55728, 18517, 40232]
            );
            assert_eq!(sk.bones[sk.bones[n + 12].parent as usize].name, "boot");
        }
        let mut counts = [0usize; 18];
        for (a, b) in d.lods.iter().flatten().zip(draw.lods.iter().flatten()) {
            for (ga, gb) in a
                .models
                .iter()
                .flat_map(|m| &m.geometries)
                .zip(b.models.iter().flat_map(|m| &m.geometries))
            {
                assert_eq!(ga.indices.data, gb.indices.data);
                let Some(v) = GeomView::new(gb) else { continue };
                if ga.vertices.positions.data != gb.vertices.positions.data {
                    let old = GeomView::new(ga).unwrap();
                    for i in 0..v.count() {
                        if old.positions[i] != v.positions[i] {
                            assert_eq!(v.dominant_bone(i) as usize, n + 2);
                            assert_eq!(old.positions[i][2], v.positions[i][2]);
                        }
                    }
                }
                for f in &v.faces {
                    let ids = f.map(|i| v.dominant_bone(i) as usize);
                    if ids.iter().any(|&i| i >= n) {
                        assert_eq!(ids, [ids[0]; 3]);
                        counts[ids[0] - n] += 1;
                    }
                }
            }
        }
        eprintln!("faces by joint {counts:?}");
        let lod = draw.lods.iter().flatten().next().unwrap();
        for (j, angle) in [FRONT_SWEEP[0], FRONT_SWEEP[1], REAR_SWEEP]
            .into_iter()
            .enumerate()
            .take(if rear { 3 } else { 2 })
        {
            let win = if j == 2 { "windscreen_r" } else { "windscreen" };
            let wind = sk
                .bones
                .iter()
                .position(|b| b.name.eq_ignore_ascii_case(win))
                .unwrap();
            let pane = surface(&draw, lod, wind);
            let glass = windshield(lod, wind).unwrap();
            let [_, dy, dz] = glass.size();
            let up = unit([0., if j == 2 { dy } else { -dy }, dz]).unwrap();
            let normal = if j == 2 {
                [0., -up[2], up[1]]
            } else {
                [0., up[2], -up[1]]
            };
            let arm = n + j * 6;
            let base = crate::skeleton::la::trans(&world[arm]).map(|x| x as f32);
            let axis = [0, 1, 2].map(|k| world[arm][k][2] as f32);
            let mut gap = 1f32;
            let mut outside = 0f32;
            let mut misses = 0;
            let mut total = 0;
            let mut end = 0f32;
            for g in lod.models.iter().flat_map(|m| &m.geometries) {
                if !g
                    .bone_palette
                    .as_ref()
                    .is_some_and(|p| p.contains(&((arm + 5) as i64)))
                {
                    continue;
                }
                let Some(v) = GeomView::new(g) else { continue };
                for i in 0..v.count() {
                    if v.dominant_bone(i) as usize != arm + 5 {
                        continue;
                    }
                    for phase in 1..=20 {
                        let q = rotate(v.positions[i], base, axis, angle * phase as f32 / 20.);
                        outside = outside.max(q[0] - glass.hi[0]).max(glass.lo[0] - q[0]);
                        if phase == 20 {
                            end = end.max(q[0].abs())
                        }
                        total += 1;
                        if let Some(hit) = project(&pane, up, q[0], dot(q, up)) {
                            gap = gap.min(dot(sub(q, hit), normal));
                        } else {
                            misses += 1;
                        }
                    }
                }
            }
            eprintln!("blade {j}: axis {axis:.4?} min gap {gap:.5} beyond width {outside:.4} misses {misses}/{total} end {end:.4}");
            if std::env::var_os("CHECK_SWEEP").is_some() {
                assert!(total > 0 && gap >= 0.);
                assert_eq!(misses, 0);
                assert_eq!(outside, 0.);
            }
        }
        for j in [2, 5, 8, 11] {
            assert!(counts[j] > 0)
        }
        assert!(prepare(&draw, &mut report).is_none());
        crate::skeleton::translate::translate_skeleton(sk, None, None).unwrap();
        // Read the encoded joint stream as well as the source weights.
        use super::super::from_v::{materials_and_geometry, PrepareOptions, SkeletonStage};
        use crate::{
            geometry::vertexblock as vb, materials::registry::ShaderRegistry, value::Value,
        };
        let stage = SkeletonStage {
            bones: sk.bones.clone(),
            skeleton: sk.clone(),
            source_bones: sk.bones.clone(),
            remap: (0..sk.bones.len() as i64).collect(),
            joint_limits: Value::None,
            derived_bones: Value::None,
        };
        let mut isolated = draw.clone();
        for m in isolated
            .lods
            .iter_mut()
            .flatten()
            .flat_map(|l| &mut l.models)
        {
            m.geometries.retain(|g| {
                g.bone_palette.as_ref().is_some_and(|p| {
                    p.iter()
                        .any(|&i| i >= n as i64 || sk.bones[i as usize].name == "windscreen")
                })
            });
        }
        let opt = PrepareOptions {
            lods: Some(vec![0]),
            ..Default::default()
        };
        let (shaders, lods, _) = materials_and_geometry(
            &src,
            &isolated,
            &stage,
            &ShaderRegistry::load().unwrap(),
            &opt,
            &mut report,
            &mut vec![],
        )
        .unwrap();
        let mut active = HashSet::new();
        let mut masks = 0;
        for g in lods
            .iter()
            .flatten()
            .flat_map(|l| &l.models)
            .flat_map(|m| &m.geometries)
        {
            let enc = g.encoded.as_ref().unwrap();
            let block = vb::parse(&enc.vertex_block, Some(&enc.declaration)).unwrap();
            if shaders[g.shader_index as usize].name.as_deref() == Some("windshield_wipermask") {
                assert_eq!(
                    shaders[g.shader_index as usize].name_hash as u32,
                    0xbd71bdbf
                );
                check_mask_streams(
                    &block,
                    sk.bones
                        .iter()
                        .position(|b| b.name == "windscreen")
                        .unwrap(),
                );
                eprintln!("sweep mask triangles {}", g.indices.size() / 3);
                masks += 1;
            }
            if let Some(indices) = vb::to_vertexdata(&block).unwrap().blend_indices {
                for i in 0..indices.size() {
                    let j = indices.get_int(i) as usize;
                    if j >= n {
                        active.insert(j - n);
                    }
                }
            }
        }
        let mut expected = HashSet::from([2, 5, 8, 11]);
        if rear {
            expected.extend([14, 17]);
        }
        assert_eq!(active, expected);
        assert_eq!(masks, 1);
    }
}
