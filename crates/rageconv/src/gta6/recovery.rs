//! Opt-in repair for incomplete wheeled-vehicle fragments. Work in the
//! original bind frame before group/child and meshlet remapping.
use super::{
    damage::{clip, partition},
    window_collision::quantized_hull,
};
use crate::{
    ir::{Bone, Bound, ConversionReport, Fragment, FragmentChild, FragmentGroup},
    skeleton::{
        derive::{worlds_any, GeomView},
        la,
    },
    value::{Dict, NdArray, Value},
};
type P = [f32; 3];
type Face = [P; 3];
fn nd(p: P) -> Value {
    Value::Nd(NdArray::from_f32(vec![3], &p))
}
fn dot(a: P, b: P) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn norm(p: P) -> P {
    let l = dot(p, p).sqrt();
    p.map(|v| v / l)
}
fn limits(faces: &[Face]) -> (P, P) {
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for p in faces.iter().flatten() {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (lo, hi)
}
fn shape(half: P) -> Bound {
    let mut x = Dict::new();
    let inertia = [0, 1, 2].map(|i| (dot(half, half) - half[i] * half[i]) / 3.);
    x.set("unk_60", nd(inertia));
    x.set("volume", (8. * half[0] * half[1] * half[2]) as f64);
    x.set("box_min", nd(half.map(|v| -v)));
    x.set("box_max", nd(half));
    x.set("box_center", nd([0.; 3]));
    x.set("sphere_center", nd([0.; 3]));
    x.set("sphere_radius", dot(half, half).sqrt() as f64);
    x.set("margin", 0.002f64);
    Bound {
        kind: "box".into(),
        extras: x,
        ..Default::default()
    }
}
fn matrix(centre: P, axes: [P; 3]) -> NdArray {
    let mut m = [[0.; 4]; 4];
    for k in 0..3 {
        for i in 0..3 {
            m[k][i] = axes[i][k] as f64;
        }
        m[k][3] = centre[k] as f64;
    }
    m[3][3] = 1.;
    NdArray::from_f64(vec![4, 4], &m.concat())
}
const XYZ: [P; 3] = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];

// Glass has a type-4 mesh, a material per face and shared-edge adjacency.
// Keep the authored inner and outer faces, including wraparound corners.
// Merge coincident seam vertices and leave open edges at the glass perimeter.
fn pane_shape(pane: &Pane, front: bool) -> Option<Bound> {
    let mut bound = mesh_shape(pane, if front { 122 } else { 120 }, 0x84)?;
    bound.extras.set("fitted_pane", true);
    Some(bound)
}

fn mesh_shape(pane: &Pane, material: i64, flags: i64) -> Option<Bound> {
    use std::collections::BTreeMap;
    let mut b = shape(pane.half);
    let mut vertices = Vec::new();
    let mut weld = BTreeMap::new();
    let mut triangles = Vec::new();
    let mut edges = BTreeMap::new();
    let offset = pane.axes.map(|a| dot(a, pane.centre));
    for face in &pane.faces {
        let t = face.map(|v| {
            let p = [0, 1, 2].map(|i| v[i] - offset[i]);
            let key = p.map(|x| (x * 10000.).round() as i32);
            *weld.entry(key).or_insert_with(|| {
                let index = vertices.len();
                vertices.push(p.map(f64::from));
                index
            })
        });
        if t[0] == t[1] || t[1] == t[2] || t[2] == t[0] {
            continue;
        }
        if vertices.len() > 255 || triangles.len() >= 1024 {
            return None;
        }
        for k in 0..3 {
            edges
                .entry((t[k], t[(k + 1) % 3]))
                .and_modify(|id| *id = u16::MAX)
                .or_insert(triangles.len() as u16);
        }
        triangles.push(t);
    }
    if triangles.is_empty() {
        return None;
    }
    let shrunk = vertices.iter().map(|p| p.map(|v| v * 0.998)).collect();
    let mut x = quantized_hull(&b.extras, vertices, shrunk, 0.001)?;
    let mut raw = Vec::new();
    for t in &triangles {
        raw.extend([0; 4]);
        for &i in t {
            raw.extend((i as u16).to_le_bytes());
        }
        for k in 0..3 {
            let neighbor = edges
                .get(&(t[(k + 1) % 3], t[k]))
                .copied()
                .unwrap_or(u16::MAX);
            raw.extend(neighbor.to_le_bytes());
        }
    }
    let mut polys = Dict::new();
    polys.set(
        "raw",
        Value::Nd(NdArray::from_u8(vec![triangles.len(), 16], &raw)),
    );
    x.set("polygons", Value::Dict(polys));
    x.set(
        "polygon_material_indices",
        Value::List(vec![0i64.into(); triangles.len()]),
    );
    let mut mat = Dict::new();
    mat.set("type", material);
    mat.set("flags", flags);
    x.set("materials", Value::List(vec![Value::Dict(mat)]));
    b.kind = "geometry".into();
    b.extras = x;
    Some(b)
}
#[derive(Default)]
struct Surface {
    glass: Vec<Face>,
    solid: Vec<Face>,
    draws: Vec<u16>,
    has_body_mesh: bool,
}
fn pane_overlay(shader: Option<&str>) -> bool {
    matches!(
        shader,
        Some("vehicle_badges" | "vehicle_decal" | "vehicle_decal2" | "vehicle_vehglass_inner")
    )
}

fn surfaces(f: &Fragment) -> Option<Vec<Surface>> {
    let d = &f.drawable;
    let mut out: Vec<_> = d
        .skeleton
        .as_ref()?
        .bones
        .iter()
        .map(|_| Surface::default())
        .collect();
    let model = d.lods.iter().flatten().next()?.models.first()?;
    for (index, g) in model.geometries.iter().enumerate() {
        let Some(v) = GeomView::new(g) else { continue };
        let shader = d.shaders.get(g.shader_index as usize)?.name.as_deref();
        let glass = shader == Some("vehicle_vehglass");
        let overlay = pane_overlay(shader);
        if v.k == 0 || v.bi.len() < v.count() * v.k || v.bw.len() < v.count() * v.k {
            continue;
        }
        let bone = |i: usize| -> Option<usize> {
            if i >= v.count() || v.max_weight(i) != 255 {
                return None;
            }
            Some(*v.palette.get(v.dominant(i) as usize)? as usize)
        };
        for &[a, b, c] in &v.faces {
            let Some(id) = bone(a) else { continue };
            if bone(b) != Some(id) || bone(c) != Some(id) {
                continue;
            }
            let tri = [a, b, c].map(|i| v.positions[i]);
            if !tri.iter().flatten().all(|v| v.abs() < 100.) {
                continue;
            }
            let part = out.get_mut(id)?;
            if glass {
                part.glass.push(tri);
                let index = u16::try_from(index).ok()?;
                if part.draws.last() != Some(&index) {
                    part.draws.push(index);
                }
            } else {
                part.has_body_mesh |= !overlay;
                part.solid.push(tri);
            }
        }
    }
    Some(out)
}
// Compare the source drawing with the authored and effective physics. This
// is a conservative screen for absent owners and obvious protrusions, not
// proof of ray contact. A chassis box can enclose an entire unbound door.
pub(super) fn audit(source: &Fragment, effective: &Fragment) -> Option<Value> {
    let bones = &source.drawable.skeleton.as_ref()?.bones;
    let parts = surfaces(source)?;
    let mut result = vec![];
    for (bone, part) in bones.iter().zip(&parts) {
        let name = bone.name.to_ascii_lowercase();
        let moving = matches!(name.as_str(), "bonnet" | "boot") || name.starts_with("door_");
        let glass = name.starts_with("window_") || name.starts_with("windscreen");
        let faces = if glass { &part.glass } else { &part.solid };
        if faces.is_empty() {
            continue;
        }
        let (lo, hi) = limits(faces);
        let count = |f: &Fragment| f.children.iter().filter(|c| c.bone_tag == bone.tag).count();
        let missing = |f: &Fragment| -> Option<f64> {
            let x = &f.bound.as_ref()?.extras;
            let min = x.get("box_min")?.as_nd()?;
            let max = x.get("box_max")?.as_nd()?;
            if min.size() < 3 || max.size() < 3 {
                return None;
            }
            Some(
                (0..3)
                    .map(|j| (min.get_f64(j) - lo[j] as f64).max(hi[j] as f64 - max.get_f64(j)))
                    .fold(0., f64::max),
            )
        };
        let before = count(source);
        let after = count(effective);
        let over = missing(source);
        let remains = missing(effective);
        if !moving && !glass && over.is_some_and(|d| d < 0.05) && before == after {
            continue;
        }
        let mut row = Dict::new();
        row.set("bone", name);
        row.set("triangles", faces.len());
        row.set("source_children", before);
        row.set("output_children", after);
        row.set(
            "source_overhang_m",
            over.map(Value::Float).unwrap_or(Value::None),
        );
        row.set(
            "output_overhang_m",
            remains.map(Value::Float).unwrap_or(Value::None),
        );
        row.set(
            "review",
            ((moving || glass) && after == 0) || remains.is_none_or(|d| d > 0.05),
        );
        result.push(Value::Dict(row));
    }
    Some(Value::List(result))
}

fn group(f: &mut Fragment, name: &str, parent: i64) -> i64 {
    let id = f.groups.len();
    f.groups.push(FragmentGroup {
        name: Some(name.into()),
        parent_index: parent,
        child_index: f.children.len() as i64,
        ..Default::default()
    });
    id as i64
}
fn attach(f: &mut Fragment, b: Bound, m: NdArray, mass: f64, tag: i64, g: i64) -> Option<usize> {
    let idx = f.children.len();
    let mut child = FragmentChild {
        bone_tag: tag,
        group_index: g,
        mass,
        damaged_mass: mass,
        ..Default::default()
    };
    let inertia = b.extras.get("unk_60")?.as_nd()?;
    child.extras.set(
        "inertia_tensor",
        nd([0, 1, 2].map(|i| (mass * inertia.get_f64(i)) as f32)),
    );
    f.groups.get_mut(g as usize)?.child_count += 1;
    f.children.push(child);
    let comp = f.bound.as_mut()?;
    comp.children.push(b);
    comp.transforms.push(m);
    Some(idx)
}

struct Pane {
    axes: [P; 3],
    centre: P,
    half: P,
    faces: Vec<Face>,
}
impl Pane {
    fn fit(faces: &[Face], side: bool) -> Option<Self> {
        let (u, v) = if side { (1, 0) } else { (0, 1) };
        let (lo, hi) = limits(faces);
        if hi[u] - lo[u] < 0.14 || hi[2] - lo[2] < 0.12 {
            return None;
        }
        let basis: Vec<_> = faces
            .iter()
            .flatten()
            .map(|p| [p[u] as f64, p[2] as f64, 1.])
            .collect();
        let values: Vec<_> = faces.iter().flatten().map(|p| p[v] as f64).collect();
        let ([a, b, _], rank) = la::lstsq_n3(&basis, &values);
        // A sloping rear screen can run more than three metres horizontally
        // per metre of rise. Keep the projected thickness and size checks.
        let max_slope = if side { 3. } else { 5. };
        if rank != 3 || a.abs() > 1. || b.abs() > max_slope {
            return None;
        }
        let mut x = [0.; 3];
        x[u] = 1.;
        x[v] = a as f32;
        let mut y = [0.; 3];
        y[2] = -1.;
        y[v] = -b as f32;
        let x = norm(x);
        let y = norm([0, 1, 2].map(|k| y[k] - x[k] * dot(x, y)));
        let z =
            [0, 1, 2].map(|k| x[(k + 1) % 3] * y[(k + 2) % 3] - x[(k + 2) % 3] * y[(k + 1) % 3]);
        let axes = [x, y, z];
        let faces: Vec<_> = faces
            .iter()
            .map(|t| t.map(|p| axes.map(|axis| dot(axis, p))))
            .collect();
        let (lo, hi) = limits(&faces);
        let mid = [0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5);
        let mut half = [0, 1, 2].map(|k| (hi[k] - lo[k]) * 0.5);
        if half[2] > 0.35 || half[0] > 1.6 || half[1] > 1.25 {
            return None;
        }
        half[2] = half[2].max(0.008);
        let centre = [0, 1, 2].map(|k| (0..3).map(|j| mid[j] * axes[j][k]).sum());
        Some(Self {
            axes,
            centre,
            half,
            faces,
        })
    }
    // Project the closed pane in model space. Each row encodes its occupied
    // span, with the two-span sentinel 255. Edge falloff approximates a
    // shatter mask when the source has no authored texture.
    fn record(&self, child: usize, draw: u16) -> Option<Vec<u8>> {
        let (lo, hi) = limits(&self.faces);
        let [w, h] = [0, 1].map(|i| ((hi[i] - lo[i]) * 40.).ceil().clamp(2., 112.) as usize);
        let scale = [w as f32 / (hi[0] - lo[0]), h as f32 / (hi[1] - lo[1]), 1.];
        let mut r = vec![];
        for k in 0..3 {
            for j in 0..3 {
                r.extend((self.axes[j][k] * scale[j]).to_le_bytes());
            }
            r.extend([0; 4]);
        }
        for v in [
            -lo[0] * scale[0],
            -lo[1] * scale[1],
            -(lo[2] + hi[2]) * 0.5,
            (w + h) as f32 / 18.,
        ] {
            r.extend(v.to_le_bytes());
        }
        r.extend(b"CWGV");
        for n in [u16::try_from(child).ok()?, draw, w as u16, h as u16] {
            r.extend(n.to_le_bytes());
        }
        r.resize(112, 0);
        r[98] = 2;
        let diagonal = 2. * dot(self.half, self.half).sqrt();
        r[100..104].copy_from_slice(&(diagonal * 4.).to_le_bytes());
        let mut rows = Vec::new();
        let mut data = Vec::new();
        for j in 0..h {
            let mut left = w - 1;
            let mut right = 0;
            let floor = lo[1] + j as f32 / scale[1];
            let ceiling = floor + 1. / scale[1];
            let mut found = false;
            for &tri in &self.faces {
                let mut clipped = Vec::new();
                clip(tri, 1, floor, false, &mut clipped);
                let mut strip = Vec::new();
                for t in clipped {
                    clip(t, 1, ceiling, true, &mut strip);
                }
                for p in strip.iter().flatten() {
                    let x = (((p[0] - lo[0]) * scale[0]) as usize).min(w - 1);
                    left = left.min(x);
                    right = right.max(x);
                    found = true;
                }
            }
            if !found {
                return None;
            }
            rows.extend((data.len() as u16).to_le_bytes());
            data.extend([left as u8, right as u8]);
            for i in left..=right {
                let edge = (i - left).min(right - i).min(j).min(h - j - 1);
                data.push(((edge * 2 + 1) * 255 / (w.min(h).max(2))).min(255) as u8);
            }
            data.push(255);
        }
        r[76..78].copy_from_slice(&((rows.len() + data.len()) as u16).to_le_bytes());
        r.extend(rows);
        r.extend(data);
        r.resize(r.len().next_multiple_of(16), 0);
        Some(r)
    }
}
fn glass_block(records: Vec<Vec<u8>>) -> Vec<u8> {
    let mut raw = b"HWGV\x70\0".to_vec();
    raw.extend((records.len() as u16).to_le_bytes());
    raw.resize(16 + 8 * records.len().next_multiple_of(2), 0);
    for (i, record) in records.into_iter().enumerate() {
        let p = 12 + 8 * i;
        let start = raw.len() as u32;
        raw[p..p + 2].copy_from_slice(&record[68..70]);
        raw[p + 4..p + 8].copy_from_slice(&start.to_le_bytes());
        raw.extend(record);
    }
    let n = raw.len() as u32;
    raw[8..12].copy_from_slice(&n.to_le_bytes());
    raw
}

// Some exporters provide a child and draw per pane, but no usable projection
// or shatter map. A curved or ambiguous pane must not prevent recovery of
// the other panes. Preserve its record and any authored maps byte for byte.
fn project_empty_glass(src: &Fragment, parts: &[Surface]) -> Option<Vec<u8>> {
    let raw = src
        .extras
        .get("vehicle_glass_windows")?
        .get("raw")?
        .as_bytes()?;
    let bones = &src.drawable.skeleton.as_ref()?.bones;
    let mut records = Vec::new();
    let mut changed = false;
    for (child, draw, r) in super::window_collision::glass_records(raw, src.children.len())? {
        let project = || {
            if !super::window_collision::empty_glass_record(r) {
                return None;
            }
            let tag = src.children.get(child)?.bone_tag;
            let id = bones.iter().position(|b| b.tag == tag)?;
            let name = bones[id].name.to_ascii_lowercase();
            let side = name.starts_with("window_");
            let part = parts.get(id)?;
            if (!side && !matches!(name.as_str(), "windscreen" | "windscreen_r"))
                || part.draws != [draw]
                || part.glass.len() < 2
            {
                return None;
            }
            Pane::fit(&part.glass, side)?.record(child, draw)
        };
        let replacement = project();
        changed |= replacement.is_some();
        records.push(replacement.unwrap_or_else(|| r.to_vec()));
    }
    changed.then(|| glass_block(records))
}

// All 14 front hinges in the seven local car references use the same
// 6 cm cube, material 0x317b, 7.5 mm margin and density 300 kg/m³.
// Only attach to a derived skeleton parent of an existing door group.
pub(super) fn hinges(
    f: &mut Fragment,
    rig: &crate::ir::Skeleton,
    report: &mut ConversionReport,
) -> Result<(), String> {
    let Some(b) = f.bound.as_ref() else {
        return Ok(());
    };
    if b.kind != "composite"
        || b.children.len() != f.children.len()
        || b.transforms.len() != f.children.len()
    {
        return Ok(());
    }
    let bones = &rig.bones;
    let worlds = worlds_any(bones)?;
    let mut added = 0;
    for side in ["dside", "pside"] {
        let door = format!("door_{side}_f");
        let hinge = format!("door_droop_{side}_f");
        let Some(panel) = bones.iter().find(|p| p.name.eq_ignore_ascii_case(&door)) else {
            continue;
        };
        let Some(pivot) = bones.get(panel.parent as usize) else {
            continue;
        };
        if !pivot.name.eq_ignore_ascii_case(&hinge)
            || pivot.parent != 0
            || f.children.iter().any(|c| c.bone_tag == pivot.tag)
            || bones.iter().filter(|b| b.tag == pivot.tag).count() != 1
        {
            continue;
        }
        let Some(c) = f.children.iter().find(|c| c.bone_tag == panel.tag) else {
            continue;
        };
        let di = c.group_index as usize;
        if f.groups.get(di).map(|g| g.parent_index) != Some(0)
            || f.children
                .iter()
                .any(|c| c.group_index as usize == di && c.bone_tag != panel.tag)
            || f.groups.len() >= 255
            || f.children.len() >= 255
        {
            continue;
        }
        let index = group(f, &hinge, 0);
        let mut cube = shape([0.03; 3]);
        cube.extras.set("margin", 0.0075f64);
        let m = NdArray::from_f64(vec![4, 4], &worlds[panel.parent as usize].concat());
        attach(f, cube, m, 0.0648, pivot.tag, index).ok_or("Cannot add door hinge")?;
        f.groups[di].parent_index = index;
        added += 1;
    }
    if added > 0 {
        // The physics translator resolves tags against the input rig before
        // applying the skeleton index remap. Derived bones are appended.
        f.drawable.skeleton = Some(rig.clone());
        report.add(
            "approximation",
            "physics",
            format!("Linked {added} door groups through their native hinge frames"),
        );
    }
    Ok(())
}

// Horizontal sections give a closed collision mesh, even on imported
// equipment with seams and disconnected cap geometry.
fn prism(centre: P, half: P, outline: &[[f32; 2]]) -> Option<(Bound, NdArray)> {
    let sides = outline.len();
    if !(3..=120).contains(&sides) {
        return None;
    }
    let mut faces = vec![];
    let at = |i: usize, sign: f32| {
        let [x, y] = outline[i % sides];
        [x, y, centre[2] + sign * half[2]]
    };
    for i in 0..sides {
        let (a, b, c, d) = (at(i, -1.), at(i + 1, -1.), at(i + 1, 1.), at(i, 1.));
        faces.extend([[a, b, c], [a, c, d]]);
        if i > 0 && i + 1 < sides {
            faces.extend([[at(0, -1.), b, a], [at(0, 1.), d, c]]);
        }
    }
    let mesh = Pane {
        axes: XYZ,
        centre,
        half,
        faces,
    };
    Some((mesh_shape(&mesh, 116, 0)?, matrix(centre, XYZ)))
}

fn door_bodies(f: &mut Fragment, surfaces: &[Surface], notes: &mut Vec<String>) -> Option<f64> {
    let bones = f.drawable.skeleton.as_ref()?.bones.clone();
    let mut mass = 0.;
    for (id, bone) in bones.iter().enumerate() {
        let name = bone.name.to_ascii_lowercase();
        if !matches!(
            name.as_str(),
            "door_dside_f" | "door_pside_f" | "door_dside_r" | "door_pside_r"
        ) || bone.flags & 8 == 0
        {
            continue;
        }
        if let Some(i) = f.children.iter().position(|c| c.bone_tag == bone.tag) {
            // Keep the author's topology. Restrict the metal fallback to
            // a single default material on an articulated vehicle door.
            let b = f.bound.as_mut()?.children.get_mut(i)?;
            if b.kind == "geometry" {
                if let Some(Value::List(materials)) = b.extras.get_mut("materials") {
                    if let [Value::Dict(mat)] = materials.as_mut_slice() {
                        if mat.get("type").and_then(Value::as_int) == Some(0)
                            && mat.get("flags").and_then(Value::as_int) == Some(0)
                        {
                            mat.set("type", 116i64);
                            notes.push(format!(
                                "Mapped unassigned {name} collision surface to vehicle metal"
                            ));
                        }
                    }
                }
            }
            continue;
        }
        let Some(glass) = bones
            .iter()
            .position(|p| p.parent == id as i64 && p.name.starts_with("window_"))
        else {
            continue;
        };
        let sill = limits(&surfaces[glass].glass).0[2];
        if !sill.is_finite() {
            continue;
        }
        let mut lower = vec![];
        for &t in &surfaces[id].solid {
            clip(t, 2, sill, true, &mut lower)
        }
        let (lo, hi) = limits(&lower);
        let half = [0, 1, 2].map(|i| (hi[i] - lo[i]) * 0.5);
        let centre = [0, 1, 2].map(|i| (hi[i] + lo[i]) * 0.5);
        if !(0.02..0.22).contains(&half[0])
            || !(0.2..1.2).contains(&half[1])
            || !(0.12..0.7).contains(&half[2])
            || lo[0] * hi[0] <= 0.
        {
            continue;
        }
        let outline = footprint(&lower);
        let Some((bound, tr)) = prism(centre, half, &outline) else {
            continue;
        };
        let g = chassis::joint_group(f, &name, id)?;
        let weight = (4. * half[1] * half[2] * 50.) as f64;
        attach(f, bound, tr, weight, bone.tag, g)?;
        mass += weight;
        notes.push(format!("Fitted missing {name} collision below its window"));
    }
    Some(mass)
}

// Split by shared positions, including seams whose vertices have different
// normals or UVs. A large assembly and its aerial should not become one box.
pub(super) fn islands(faces: &[Face]) -> Vec<Vec<Face>> {
    island_indices(faces).into_iter().map(|island| island.into_iter().map(|i| faces[i]).collect()).collect()
}

/// The positions in `faces` of the triangles of each connected piece.
pub(crate) fn island_indices(faces: &[Face]) -> Vec<Vec<usize>> {
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut parent: Vec<_> = (0..faces.len()).collect();
    let mut vertices = std::collections::HashMap::with_capacity(faces.len());
    for (i, face) in faces.iter().enumerate() {
        for p in face {
            let key = p.map(|x| (x * 1000.).round() as i32);
            let other = *vertices.entry(key).or_insert(i);
            let a = find(&mut parent, other);
            let b = find(&mut parent, i);
            parent[a.max(b)] = a.min(b);
        }
    }
    // The root of a piece is its first triangle, so the pieces are in the order of those.
    let mut groups: Vec<Vec<usize>> = vec![];
    let mut group = vec![0; faces.len()];
    for i in 0..faces.len() {
        let root = find(&mut parent, i);
        if root == i {
            group[i] = groups.len();
            groups.push(vec![]);
        }
        groups[group[root]].push(i);
    }
    groups
}

// A convex footprint and two caps produce a watertight type-4 collider.
// Use the actual outline instead of assuming either a box or a cylinder.
fn footprint(faces: &[Face]) -> Vec<[f32; 2]> {
    let mut points: Vec<_> = faces.iter().flatten().map(|p| [p[0], p[1]]).collect();
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    let mut hull: Vec<[f32; 2]> = vec![];
    for _ in 0..2 {
        let start = hull.len();
        for &p in &points {
            while hull.len() >= start + 2 {
                let a = hull[hull.len() - 2];
                let b = hull[hull.len() - 1];
                if (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]) > 1e-7 {
                    break;
                }
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
        points.reverse();
    }
    hull
}

fn equipment_island(faces: &[Face], top: f32, old: f32) -> bool {
    let (lo, hi) = limits(faces);
    let size = [0, 1, 2].map(|i| hi[i] - lo[i]);
    faces.len() >= 8
        && lo[2] > top - 0.08
        && hi[2] > old + 0.06
        && hi[2] < top + 3.
        && size[0] >= 0.12
        && size[1] >= 0.12
        && size[2] >= 0.1
        && size[0] < 2.5
        && size[1] < 4.
        && size.iter().product::<f32>() > 0.008
}

fn boot_limit(joints: &mut Dict, tag: i64) {
    let mut limits = joints
        .get("rotation_limits")
        .and_then(Value::as_seq)
        .unwrap_or_default()
        .to_vec();
    if limits
        .iter()
        .any(|l| l.get("bone_id").and_then(Value::as_int) == Some(tag as i128))
    {
        return;
    }
    let mut limit = Dict::new();
    limit.set("bone_id", tag);
    limit.set("min", nd([-80f32.to_radians(), 0., 0.]));
    limit.set("max", nd([0.; 3]));
    limits.push(Value::Dict(limit));
    joints.set("rotation_limits", Value::List(limits));
}

pub(super) mod chassis;
pub mod popup_door;
mod quarters;

pub(super) fn recover(src: &Fragment, report: &mut ConversionReport) -> Option<Fragment> {
    if let Some(split) = quarters::split_shared_pair(src) {
        // Publish the extra joints only when every pane acquired a damage
        // record. A partial fit must leave the original attachment intact.
        let mut trial = ConversionReport::default();
        if let Some(f) = recover_parts(&split, &mut trial) {
            if f.extras
                .get("recovered_glass_raw")
                .and_then(Value::as_bytes)
                .and_then(|raw| super::window_collision::glass_records(raw, f.children.len()))
                .is_some_and(|records| records.len() == 6)
            {
                report.items.extend(trial.items);
                report.add(
                    "approximation",
                    "physics",
                    "Separated the shared rear quarter panes and their tint",
                );
                return Some(f);
            }
        }
    }
    recover_parts(src, report)
}

fn recover_parts(src: &Fragment, report: &mut ConversionReport) -> Option<Fragment> {
    let b = src.bound.as_ref()?;
    let bones = &src.drawable.skeleton.as_ref()?.bones;
    let names: Vec<_> = bones.iter().map(|x| x.name.to_ascii_lowercase()).collect();
    let find = |name: &str| names.iter().position(|n| n == name);
    if b.kind != "composite"
        || src.extras.get("recovered_glass_raw").is_some()
        || src.extras.get("projected_glass_raw").is_some()
        || b.children.len() != src.children.len()
        || b.transforms.len() != src.children.len()
        || names.first()? != "chassis"
        || src.groups.first()?.parent_index != 255 && src.groups[0].parent_index != -1
        || ["wheel_lf", "wheel_rf", "wheel_lr", "wheel_rr", "windscreen"]
            .iter()
            .any(|n| find(n).is_none())
    {
        return None;
    }
    let child = |id: usize| {
        src.children
            .iter()
            .position(|c| c.bone_tag == bones[id].tag)
    };
    let root = child(0)?;
    if src.children[root].group_index != 0 {
        return None;
    }
    let worlds = worlds_any(bones).ok()?;
    let surfaces = surfaces(src)?;
    let mut f = src.clone();
    let mut notes = vec![];
    let mut stock_mass = door_bodies(&mut f, &surfaces, &mut notes)?;
    let mut equipment = vec![];
    let mut add_boxes =
        |f: &mut Fragment, boxes: Vec<(P, P)>, id: usize, g: i64, density: f64| -> Option<()> {
            for (centre, half) in boxes {
                let mass = (density * 8. * half.iter().product::<f32>() as f64).max(0.05);
                attach(f, shape(half), matrix(centre, XYZ), mass, bones[id].tag, g)?;
                stock_mass += mass;
            }
            Some(())
        };
    // A rigid hatch hanging behind and below a transverse, upper hinge.
    // Do not impose this axis on tailgates with bottom or side hinges.
    if let Some(id) = find("boot") {
        let faces = &surfaces[id].solid;
        let (lo, hi) = limits(faces);
        let m = worlds[id];
        let pivot = [0, 1, 2].map(|k| m[k][3] as f32);
        if child(id).is_none()
            && bones[id].parent == 0
            && m[0][0] > 0.98
            && faces.len() > 4
            && hi[0] - lo[0] > 0.4
            && (pivot[0] - (lo[0] + hi[0]) * 0.5).abs() < 0.15
            && pivot[1] >= hi[1] - 0.18
            && pivot[1] - lo[1] > 0.16
            && pivot[2] >= hi[2] - 0.15
            && pivot[2] - lo[2] > 0.2
        {
            let mut boxes = Vec::new();
            partition(faces, 4, &mut boxes);
            let g = chassis::joint_group(&mut f, "boot", id)?;
            add_boxes(&mut f, boxes, id, g, 85.)?;
            let mut joints = f
                .drawable
                .extras
                .get("joints")
                .and_then(Value::as_dict)
                .cloned()
                .unwrap_or_default();
            boot_limit(&mut joints, bones[id].tag);
            f.drawable.extras.set("joints", Value::Dict(joints));
            notes.push("Recovered top-hinged boot collision and joint".to_owned());
        }
    }
    // Clip rigid equipment above the body shell. Keep these shapes in the
    // chassis group rather than creating detachable parts for fixed gear.
    if let Some(shell) = find("bodyshell") {
        let top = limits(&surfaces[shell].solid).1[2];
        let old = b.extras.get("box_max")?.as_nd()?.get_f64(2) as f32;
        let screen = limits(&surfaces[find("windscreen")?].glass).1[2];
        if top.is_finite() && screen.is_finite() && (screen - 0.05..screen + 0.55).contains(&top) {
            let mut roof = vec![];
            for (id, s) in surfaces.iter().enumerate() {
                // Lamp lenses may be nested under an equipment carrier.
                // Don't make doors or other independently moving pieces solid here.
                let mut parent = id;
                while parent != 0
                    && child(parent).is_none()
                    && ["extra_", "misc_", "siren", "roof"]
                        .iter()
                        .any(|prefix| names[parent].starts_with(prefix))
                {
                    let next = bones[parent].parent as usize;
                    if next >= parent {
                        break;
                    }
                    parent = next;
                }
                if parent != 0 {
                    continue;
                }
                for island in islands(&s.solid) {
                    if equipment_island(&island, top, old) {
                        let (lo, hi) = limits(&island);
                        let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5);
                        let half = [0, 1, 2].map(|k| (hi[k] - lo[k]) * 0.5);
                        if let Some((bound, tr)) = prism(centre, half, &footprint(&island)) {
                            equipment.push((id, bound, tr, half));
                            continue;
                        }
                    }
                    for t in island {
                        clip(t, 2, top - 0.01, false, &mut roof);
                    }
                }
                for &t in s.glass.iter().filter(|_| names[id].starts_with("siren")) {
                    clip(t, 2, top - 0.01, false, &mut roof);
                }
            }
            let (lo, hi) = limits(&roof);
            if hi[2] > old + 0.08 && hi[2] < top + 3. && hi[0] - lo[0] < 3.5 && hi[1] - lo[1] < 6. {
                let mut boxes = vec![];
                partition(&roof, 5, &mut boxes);
                notes.push(format!(
                    "Fitted {} chassis collision shapes to roof equipment",
                    boxes.len()
                ));
                add_boxes(&mut f, boxes, 0, 0, 12.)?;
            }
        }
    }
    let mut carriers = std::collections::BTreeMap::from([(0usize, 0i64)]);
    for (id, bound, tr, half) in equipment {
        let g = match carriers.get(&id) {
            Some(&g) => g,
            None => chassis::joint_group(&mut f, &names[id], id)?,
        };
        carriers.insert(id, g);
        let mass = (8. * half[0] * half[1] * half[2] * 12.) as f64;
        attach(&mut f, bound, tr, mass, bones[id].tag, g)?;
        stock_mass += mass;
        notes.push(format!(
            "Fitted closed collision mesh to rigid equipment on {}",
            names[id]
        ));
    }
    let glass_missing = src
        .extras
        .get("vehicle_glass_windows")
        .and_then(|v| v.get("raw"))
        .is_none()
        && src.extras.get("quarter_glass_raw").is_none();
    let mut records = vec![];
    if glass_missing {
        for (id, s) in surfaces.iter().enumerate() {
            let mut name = names[id].clone();
            // A separate tint/decal on the same glass bone must follow it
            // when it shatters. Keep rejecting actual body geometry.
            if s.draws.len() != 1 || s.glass.len() < 2 || s.has_body_mesh {
                continue;
            }
            let (lo, hi) = limits(&s.glass);
            if name.starts_with("misc_")
                && s.solid.is_empty()
                && bones[id].parent == 0
                && child(id).is_none()
                && !bones.iter().any(|b| b.parent == id as i64)
            {
                let (rear, fixed) = if hi[0] < -0.35 {
                    ("window_lr", "window_quarter_lr")
                } else if lo[0] > 0.35 {
                    ("window_rr", "window_quarter_rr")
                } else {
                    continue;
                };
                let Some(i) = find(rear) else { continue };
                let (rlo, rhi) = limits(&surfaces[i].glass);
                if (rlo[1] - hi[1]).abs() > 0.16
                    || (rlo[2] - lo[2]).abs() > 0.14
                    || (rhi[2] - hi[2]).abs() > 0.14
                    || f.drawable
                        .skeleton
                        .as_ref()?
                        .bones
                        .iter()
                        .any(|b| b.name.eq_ignore_ascii_case(fixed))
                {
                    continue;
                }
                name = fixed.into();
            } else if !matches!(
                name.as_str(),
                "window_lf"
                    | "window_rf"
                    | "window_lr"
                    | "window_rr"
                    | "windscreen"
                    | "windscreen_r"
                    | "window_quarter_lr"
                    | "window_quarter_rr"
            ) {
                continue;
            }
            let Some(pane) = Pane::fit(&s.glass, name.starts_with("window_")) else {
                continue;
            };
            let old = child(id);
            let idx = old.unwrap_or(f.children.len());
            let Some(record) = pane.record(idx, s.draws[0]) else {
                continue;
            };
            let transform = matrix(pane.centre, pane.axes);
            if old.is_some() {
                let original = &b.children[idx];
                if original.kind != "geometry"
                    || src
                        .children
                        .iter()
                        .filter(|c| c.bone_tag == bones[id].tag)
                        .count()
                        != 1
                {
                    continue;
                }
                let mats = original.extras.get("materials")?.as_seq()?;
                if mats
                    .iter()
                    .all(|m| m.get("type").and_then(Value::as_int) == Some(0))
                {
                    // Existing glass collision needs only a damage map. The
                    // 255-vertex limit applies only to a newly built bound.
                    let Some(collision) = pane_shape(&pane, name == "windscreen") else {
                        continue;
                    };
                    let comp = f.bound.as_mut()?;
                    comp.children[idx] = collision;
                    comp.transforms[idx] = transform;
                } else if !mats
                    .iter()
                    .all(|m| matches!(m.get("type").and_then(Value::as_int), Some(120..=122)))
                {
                    continue;
                }
            } else {
                let Some(collision) = pane_shape(&pane, name == "windscreen") else {
                    continue;
                };
                let parent = chassis::group_above(&f, bones, id).unwrap_or(0);
                let g = group(&mut f, &name, parent);
                let mass = (4. * pane.half[0] * pane.half[1] * 10.) as f64;
                attach(&mut f, collision, transform, mass, bones[id].tag, g)?;
                stock_mass += mass;
            }
            f.drawable.skeleton.as_mut()?.bones[id].name = name;
            records.push(record);
        }
    }
    if !records.is_empty() {
        notes.push(format!(
            "Rebuilt {} pane records with projected shatter masks",
            records.len()
        ));
        f.extras
            .set("recovered_glass_raw", Value::Bytes(glass_block(records)));
    }
    let projected = if src.extras.get("quarter_glass_raw").is_none() {
        project_empty_glass(src, &surfaces)
    } else {
        None
    };
    if let Some(raw) = projected {
        f.extras.set("projected_glass_raw", Value::Bytes(raw));
        report.add(
            "approximation",
            "physics",
            "Projected empty window damage maps from exterior pane geometry",
        );
    }
    if notes.is_empty() {
        return f.extras.get("projected_glass_raw").is_some().then_some(f);
    }
    if f.children.len() > 255 || f.groups.len() > 255 || stock_mass >= f.children[root].mass * 0.25
    {
        return None;
    }
    // The added parts were already included in the source chassis mass.
    let root_child = &mut f.children[root];
    let ratio = 1. - stock_mass / root_child.mass;
    root_child.mass -= stock_mass;
    root_child.damaged_mass *= ratio;
    if let Some(a) = root_child
        .extras
        .get("inertia_tensor")
        .and_then(Value::as_nd)
    {
        let scaled: Vec<_> = a.as_f64_vec().iter().map(|v| v * ratio).collect();
        root_child.extras.set(
            "inertia_tensor",
            Value::Nd(NdArray::from_f64(a.shape.clone(), &scaled)),
        );
    }
    expand(f.bound.as_mut()?, |i, c| {
        i >= src.children.len() || c.extras.get("fitted_pane").is_some()
    })?;
    for note in notes {
        report.add("approximation", "physics", note);
    }
    Some(f)
}

// A swapped disc still fits the body at rest. Once expressed relative to
// the wrong wheel, however, it steers around a pivot a full track away.
pub(super) fn align_crossed_wheels(
    f: &mut Fragment,
    rig: &crate::ir::Skeleton,
    report: &mut ConversionReport,
) -> Result<(), String> {
    let Some(b) = f.bound.as_mut() else {
        return Ok(());
    };
    if b.kind != "composite"
        || b.children.len() != f.children.len()
        || b.transforms.len() != f.children.len()
    {
        return Ok(());
    }
    let worlds = worlds_any(&rig.bones)?;
    let mut changed = Vec::new();
    for axle in [["wheel_lf", "wheel_rf"], ["wheel_lr", "wheel_rr"]] {
        let wheel = |name: &str| {
            let bone = rig
                .bones
                .iter()
                .position(|x| x.name.eq_ignore_ascii_case(name))?;
            let tag = rig.bones[bone].tag;
            let mut matches = f
                .children
                .iter()
                .enumerate()
                .filter(|(_, c)| c.bone_tag == tag);
            let (i, child) = matches.next()?;
            let disc = &b.children[i];
            if matches.next().is_some()
                || disc.kind != "disc"
                || rig.bones.iter().filter(|x| x.tag == tag).count() != 1
                || f.children
                    .iter()
                    .any(|c| c.group_index == child.group_index && c.bone_tag != tag)
            {
                return None;
            }
            let radius = disc.extras.get("sphere_radius")?.as_f64()?;
            let half = disc.extras.get("margin")?.as_f64()?;
            if !(half > 0. && half < radius && radius.is_finite()) {
                return None;
            }
            // Leave off-centre primitives and non-tyre shapes alone.
            for key in ["box_center", "sphere_center"] {
                let c = disc.extras.get(key)?.as_nd()?;
                if c.size() != 3 || !(0..3).all(|k| c.get_f64(k).abs() <= 0.001) {
                    return None;
                }
            }
            for (key, sign) in [("box_min", -1.), ("box_max", 1.)] {
                let a = disc.extras.get(key)?.as_nd()?;
                if a.size() != 3
                    || (sign * a.get_f64(0) - half).abs() > 0.001
                    || (sign * a.get_f64(1) - radius).abs() > 0.001
                    || !(0.75..=1.01).contains(&(sign * a.get_f64(2) / radius))
                {
                    return None;
                }
            }
            let t = &b.transforms[i];
            let centre = [0, 1, 2].map(|k| t.get_f64(4 * k + 3));
            Some((
                i,
                worlds[bone],
                centre,
                [half as f32, radius as f32, radius as f32],
            ))
        };
        let [Some(left), Some(right)] = axle.map(wheel) else {
            continue;
        };
        let (_, left_world, left_centre, [left_half, ..]) = left;
        let (_, right_world, right_centre, [right_half, ..]) = right;
        let l = la::trans(&left_world);
        let r = la::trans(&right_world);
        // Require both centres to be within one tyre half-width of the opposite joint.
        let near = |p: [f64; 3], q: [f64; 3], half: f32| {
            la::norm3([0, 1, 2].map(|k| p[k] - q[k])) <= half as f64
        };
        if !(l[0] < 0.
            && r[0] > 0.
            && r[0] - l[0] > 2. * (left_half + right_half) as f64
            && near(left_centre, r, left_half)
            && near(right_centre, l, right_half))
        {
            continue;
        }
        for (i, world, _, half) in [left, right] {
            b.transforms[i] = crate::skeleton::derive::m4_nd(&world);
            // Native discs extend by the registered radius in both radial directions.
            b.children[i].extras.set("box_max", nd(half));
            b.children[i].extras.set("box_min", nd(half.map(|x| -x)));
            changed.push(i);
        }
        report.add(
            "approximation",
            "physics",
            format!(
                "Centred crossed tyre collision on {} and {}",
                axle[0], axle[1]
            ),
        );
    }
    if !changed.is_empty() {
        expand(b, |i, _| changed.contains(&i)).ok_or("Cannot update wheel collision bounds")?;
    }
    Ok(())
}

/// Give the wheel collision shapes the width that the game should draw the tyres with. The shapes only change along
/// the axle, so the radius and the height of the car stay the same.
pub(super) fn fit_tyres(
    f: &mut Fragment,
    rig: &crate::ir::Skeleton,
    fit: crate::convert::wheels::TyreFit,
    report: &mut ConversionReport,
) {
    let Some(b) = f.bound.as_mut().filter(|b| b.kind == "composite") else {
        return;
    };
    let mut fitted = 0;
    for (shape, child) in b.children.iter_mut().zip(&f.children) {
        let wheel = rig
            .bones
            .iter()
            .filter(|bone| bone.tag == child.bone_tag)
            .find_map(|bone| crate::convert::wheels::wheel_name(&bone.name.to_lowercase()));
        let Some((_, axle)) = wheel else { continue };
        if !matches!(shape.kind.as_str(), "disc" | "cylinder") {
            continue;
        }
        let own = fit.widths.map(|widths| widths[usize::from(axle != "f")]);
        let x = &mut shape.extras;
        let side = |key: &str| Some(x.get(key)?.as_nd()?.as_f64_vec());
        let (Some(mut lo), Some(mut hi)) = (side("box_min"), side("box_max")) else {
            continue;
        };
        let half = own.unwrap_or(hi[0] - lo[0]) * fit.scale / 2.;
        if !(half > 0. && half < hi[1]) {
            continue;
        }
        let centre = (lo[0] + hi[0]) / 2.;
        (lo[0], hi[0]) = (centre - half, centre + half);
        for (key, v) in [("box_min", lo), ("box_max", hi)] {
            x.set(key, nd([0, 1, 2].map(|k| v[k] as f32)));
        }
        // A disc stores its half width as the margin. The margin of a cylinder only rounds its edges.
        if shape.kind == "disc" {
            x.set("margin", half);
        }
        fitted += 1;
    }
    if fitted > 0 {
        report.add(
            "approximation",
            "physics",
            format!("Fitted {fitted} wheel collision shapes to the drawn tyre width"),
        );
    }
}

fn expand(b: &mut Bound, include: impl Fn(usize, &Bound) -> bool) -> Option<()> {
    let vec = |x: &Dict, key: &str| -> Option<P> {
        let a = x.get(key)?.as_nd()?;
        Some([0, 1, 2].map(|j| a.get_f64(j) as f32))
    };
    let mut lo = vec(&b.extras, "box_min")?;
    let mut hi = vec(&b.extras, "box_max")?;
    let origin = vec(&b.extras, "sphere_center")?;
    let mut radius = b.extras.get("sphere_radius")?.as_f64()? as f32;
    for (i, (c, tr)) in b.children.iter().zip(&b.transforms).enumerate() {
        if !include(i, c) {
            continue;
        }
        let half = vec(&c.extras, "box_max")?;
        let centre = [0, 1, 2].map(|k| tr.get_f64(k * 4 + 3) as f32);
        for k in 0..3 {
            let ext = (0..3)
                .map(|i| half[i] * (tr.get_f64(k * 4 + i) as f32).abs())
                .sum::<f32>();
            lo[k] = lo[k].min(centre[k] - ext);
            hi[k] = hi[k].max(centre[k] + ext);
        }
        let delta = [0, 1, 2].map(|i| centre[i] - origin[i]);
        radius =
            radius.max(dot(delta, delta).sqrt() + c.extras.get("sphere_radius")?.as_f64()? as f32);
    }
    b.extras.set("box_min", nd(lo));
    b.extras.set("box_max", nd(hi));
    b.extras
        .set("box_center", nd([0, 1, 2].map(|i| (lo[i] + hi[i]) * 0.5)));
    b.extras.set("sphere_radius", radius as f64);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_keep_the_order_of_their_first_triangle() {
        let at = |x: f32| [[x, 0., 0.], [x + 1., 0., 0.], [x, 1., 0.]];
        // The last triangle joins the first and third.
        let faces = [at(0.), at(10.), at(20.), at(10.), [[0., 0., 0.], [20., 0., 0.], [5., 5., 5.]]];
        assert_eq!(super::island_indices(&faces), [vec![0, 2, 4], vec![1, 3]]);
    }

    #[test]
    fn crossed_discs_follow_their_own_pivots_and_expand_ground_bounds() {
        use crate::ir::{Bone, Skeleton};
        let mut f = Fragment::default();
        let mut rig = Skeleton::default();
        let mut b = shape([1., 2., 0.09]);
        b.kind = "composite".into();
        for (name, x, y, swap) in [
            ("wheel_lf", -0.78, 1.3, true),
            ("wheel_rf", 0.78, 1.3, true),
            ("wheel_lr", -0.78, -1.3, false),
            ("wheel_rr", 0.78, -1.3, false),
        ] {
            let tag = rig.bones.len() as i64 + 1;
            rig.bones.push(Bone {
                tag,
                name: name.into(),
                parent: -1,
                translation: NdArray::from_f32(vec![3], &[x, y, 0.19]),
                scale: NdArray::from_f32(vec![3], &[1.; 3]),
                rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
                ..Default::default()
            });
            f.children.push(FragmentChild {
                bone_tag: tag,
                group_index: tag - 1,
                ..Default::default()
            });
            let mut disc = shape([0.11, 0.31, 0.27]);
            disc.kind = "disc".into();
            disc.extras.set("margin", 0.11f64);
            disc.extras.set("sphere_radius", 0.31f64);
            b.children.push(disc);
            b.transforms
                .push(matrix([if swap { -x } else { x + 0.02 }, y, 0.20], XYZ));
        }
        f.bound = Some(b);
        let mut log = ConversionReport::default();
        align_crossed_wheels(&mut f, &rig, &mut log).unwrap();
        align_crossed_wheels(&mut f, &rig, &mut log).unwrap();
        assert_eq!(log.items.len(), 1);
        let b = f.bound.unwrap();
        for i in 0..2 {
            assert_eq!(
                b.transforms[i].get_f64(3),
                rig.bones[i].translation.get_f64(0)
            );
            assert!((b.transforms[i].get_f64(11) - 0.19).abs() < 1e-6);
            assert!(
                (b.children[i]
                    .extras
                    .get("box_min")
                    .unwrap()
                    .as_nd()
                    .unwrap()
                    .get_f64(2)
                    + 0.31)
                    .abs()
                    < 1e-6
            );
        }
        assert!((b.extras.get("box_min").unwrap().as_nd().unwrap().get_f64(2) + 0.12).abs() < 1e-6);
        assert!((b.transforms[2].get_f64(3) + 0.76).abs() < 1e-6);
        assert!((b.transforms[3].get_f64(3) - 0.80).abs() < 1e-6);
    }

    #[test]
    fn wheel_shapes_take_the_tyre_width_and_keep_their_radius() {
        use crate::{convert::wheels::TyreFit, ir::Bone};
        let car = |kind: &str| {
            let mut f = Fragment::default();
            let mut rig = crate::ir::Skeleton::default();
            let mut b = Bound {
                kind: "composite".into(),
                ..Default::default()
            };
            for (i, name) in ["wheel_lf", "wheel_rr", "chassis"].into_iter().enumerate() {
                let tag = i as i64 + 1;
                rig.bones.push(Bone {
                    tag,
                    name: name.into(),
                    ..Default::default()
                });
                f.children.push(FragmentChild {
                    bone_tag: tag,
                    ..Default::default()
                });
                let mut wheel = shape([0.16, 0.33, 0.30]);
                wheel.kind = kind.into();
                wheel.extras.set("margin", 0.16f64);
                b.children.push(wheel);
            }
            f.bound = Some(b);
            (f, rig)
        };
        let read = |f: &Fragment, i: usize| {
            let x = &f.bound.as_ref().unwrap().children[i].extras;
            let row = |key: &str| x.get(key).unwrap().as_nd().unwrap().as_f64_vec();
            let margin = x.get("margin").unwrap().as_f64().unwrap();
            (row("box_min"), row("box_max"), margin)
        };
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} is not {b}");
        for (kind, widths, halves) in [
            ("disc", Some([0.264, 0.308]), [0.12, 0.14]),
            ("disc", None, [0.16 / 1.1; 2]),
            ("cylinder", Some([0.264, 0.308]), [0.12, 0.14]),
        ] {
            let (mut f, rig) = car(kind);
            let before = read(&f, 2);
            let mut log = ConversionReport::default();
            let scale = 1. / 1.1;
            fit_tyres(&mut f, &rig, TyreFit { widths, scale }, &mut log);
            assert_eq!(log.items.len(), 1);
            for (i, half) in halves.into_iter().enumerate() {
                let (lo, hi, margin) = read(&f, i);
                near(lo[0], -half);
                near(hi[0], half);
                near(hi[1], 0.33);
                near(hi[2], 0.30);
                near(margin, if kind == "disc" { half } else { 0.16 });
            }
            assert_eq!(read(&f, 2), before);
        }
        // A width that no wheel of this radius can have is not used.
        let (mut f, rig) = car("disc");
        let before = read(&f, 0);
        let mut log = ConversionReport::default();
        let (widths, scale) = (Some([0.7; 2]), 1.);
        fit_tyres(&mut f, &rig, TyreFit { widths, scale }, &mut log);
        assert_eq!(read(&f, 0), before);
        assert!(log.items.is_empty());
    }

    #[test]
    fn only_empty_damage_maps_with_matching_draws_are_projected() {
        let mut src = Fragment::default();
        src.drawable.skeleton = Some(crate::ir::Skeleton {
            bones: vec![crate::ir::Bone {
                name: "window_rf".into(),
                tag: 17,
                ..Default::default()
            }],
            ..Default::default()
        });
        src.children.push(FragmentChild {
            bone_tag: 17,
            ..Default::default()
        });
        let mut placeholder = vec![0; 112];
        placeholder[64..78].copy_from_slice(b"CWGV\0\0\x07\0\x01\0\x01\0\0\0");
        let set = |src: &mut Fragment, bytes: Vec<u8>| {
            let mut glass = Dict::new();
            glass.set("raw", Value::Bytes(bytes));
            src.extras.set("vehicle_glass_windows", Value::Dict(glass));
        };
        set(&mut src, glass_block(vec![placeholder.clone()]));
        let [a, b, c, d] = [
            [0.9, -0.5, 0.8],
            [0.9, 0.5, 0.8],
            [0.8, 0.5, 1.2],
            [0.8, -0.5, 1.2],
        ];
        let mut parts = [Surface {
            glass: vec![[a, b, c], [c, d, a]],
            draws: vec![6],
            ..Default::default()
        }];
        assert!(project_empty_glass(&src, &parts).is_none());
        parts[0].draws = vec![7];
        let raw = project_empty_glass(&src, &parts).unwrap();
        let panes = super::super::window_collision::glass_records(&raw, 1).unwrap();
        assert_eq!((panes[0].0, panes[0].1), (0, 7));
        assert!(panes[0].2.len() > 112);
        let authored = panes[0].2.to_vec();
        set(&mut src, raw);
        assert!(project_empty_glass(&src, &parts).is_none());

        // One usable placeholder beside an unfittable pane and a real map.
        src.children.extend([FragmentChild::default(), FragmentChild::default()]);
        let mut unusable = placeholder.clone();
        unusable[68] = 1;
        let mut original = authored;
        original[68] = 2;
        set(&mut src, glass_block(vec![placeholder, unusable.clone(), original.clone()]));
        let raw = project_empty_glass(&src, &parts).unwrap();
        let panes = super::super::window_collision::glass_records(&raw, 3).unwrap();
        assert!(panes[0].2.len() > 112);
        assert_eq!(panes[1].2, unusable);
        assert_eq!(panes[2].2, original);
    }

    #[test]
    fn pane_mesh_and_rows_follow_the_slope() {
        let [a, b, c, d] = [
            [-0.9, -0.5, 0.8],
            [-0.9, 0.5, 0.8],
            [-0.8, 0.5, 1.2],
            [-0.8, -0.5, 1.2],
        ];
        let pane = Pane::fit(&[[a, b, c], [c, d, a]], true).unwrap();
        let bound = pane_shape(&pane, false).unwrap();
        assert_eq!(
            bound.extras.get("vertices").unwrap().as_nd().unwrap().len(),
            4
        );
        let raw = glass_block(vec![pane.record(2, 10).unwrap()]);
        let remapped = super::super::window_collision::remap_glass(&raw, &[0, 2, 1], |id, g| {
            assert_eq!((id, g), (1, 10));
            Some(6)
        })
        .unwrap();
        let word = |i: usize| u16::from_le_bytes(remapped[i..i + 2].try_into().unwrap()) as usize;
        let at = word(16);
        assert_eq!((word(at + 68), word(at + 70)), (1, 6));
        let (w, h) = (word(at + 72), word(at + 74));
        assert!(w > 1 && h > 1);
        let mut consumed = 0;
        for i in 0..h {
            assert_eq!(word(at + 112 + 2 * i), consumed);
            let p = at + 112 + 2 * h + consumed;
            assert_eq!((remapped[p], remapped[p + 1] as usize), (0, w - 1));
            assert_eq!(remapped[p + w + 2], 255);
            consumed += w + 3;
        }
        assert_eq!(word(at + 76), consumed + 2 * h);
    }

    #[test]
    fn authored_limit_survives_missing_collision_repair() {
        let mut j = Dict::new();
        let mut authored = Dict::new();
        authored.set("bone_id", 123i64);
        authored.set("min", nd([-0.4, 0., 0.]));
        j.set("rotation_limits", Value::List(vec![Value::Dict(authored)]));
        let before = j.clone();
        boot_limit(&mut j, 123);
        assert_eq!(j, before);
    }

    #[test]
    fn degenerate_glass_has_no_damage_record() {
        assert!(Pane::fit(&[[[0.; 3]; 3]], false).is_none());
    }

    #[test]
    fn separate_meshes_get_closed_shapes_without_bridging_air() {
        let a = [[0., 0., 1.], [1., 0., 1.], [1., 1., 1.]];
        let b = [[0., 0., 1.], [1., 1., 1.], [0., 1., 1.]];
        let groups = islands(&[a, b, a.map(|[x, y, z]| [x + 3., y, z])]);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].len(), 2);
        let outline = footprint(&groups[0]);
        assert_eq!(outline.len(), 4);
        let (mesh, _) = prism([0.5, 0.5, 1.], [0.5, 0.5, 0.2], &outline).unwrap();
        let raw = mesh
            .extras
            .get("polygons")
            .unwrap()
            .get("raw")
            .unwrap()
            .as_nd()
            .unwrap();
        assert_eq!(raw.len(), 12);
        for row in raw.data.chunks_exact(16) {
            for edge in row[10..].chunks_exact(2) {
                assert!(u16::from_le_bytes(edge.try_into().unwrap()) < 12);
            }
        }
    }

    #[test]
    fn roof_detection_requires_a_substantial_uncovered_mesh() {
        let part = [[[0., 0., 1.5], [0.7, 0., 1.9], [0.7, 0.7, 2.1]]; 12];
        assert!(equipment_island(&part, 1.46, 1.75));
        assert!(!equipment_island(&part, 1.46, 2.2));
        assert!(!equipment_island(&part, 1.9, 1.75));
        assert!(!equipment_island(&part[..1], 1.46, 1.75));
    }

    #[test]
    #[ignore = "set RECOVERY_YFT to an incomplete eight-pane estate car fixture"]
    fn recovers_only_the_missing_physics() {
        let source = crate::gta5::read_yft(std::env::var("RECOVERY_YFT").unwrap()).unwrap();
        let original = &source.fragment;
        let f = recover(original, &mut ConversionReport::default()).unwrap();
        let audit = audit(original, &f).unwrap();
        let rows = audit.as_seq().unwrap();
        let get = |name: &str| {
            rows.iter()
                .find(|r| r.get("bone").and_then(Value::as_str) == Some(name))
                .unwrap()
        };
        for n in ["door_pside_f", "door_dside_r", "extra_2"] {
            let row = get(n);
            assert_eq!(row.at("source_children").as_int(), Some(0));
            assert!(row.at("output_children").as_int().unwrap() > 0);
        }
        assert!(get("extra_2").at("source_overhang_m").as_f64().unwrap() > 1.);
        let (sk, _) = crate::skeleton::derive::derive_skeleton(
            f.drawable.skeleton.as_ref().unwrap(),
            "native",
            Some(&f.drawable),
            None,
        )
        .unwrap();
        let mut linked = f.clone();
        let mut log = ConversionReport::default();
        hinges(&mut linked, &sk, &mut log).unwrap();
        hinges(&mut linked, &sk, &mut log).unwrap();
        assert_eq!(linked.children.len(), f.children.len() + 2);
        for side in ["dside", "pside"] {
            let tag = sk
                .bones
                .iter()
                .find(|b| b.name == format!("door_{side}_f"))
                .unwrap()
                .tag;
            let c = linked.children.iter().find(|c| c.bone_tag == tag).unwrap();
            let g = &linked.groups[c.group_index as usize];
            assert_eq!(
                linked.groups[g.parent_index as usize].name,
                Some(format!("door_droop_{side}_f"))
            );
        }
        let comp = f.bound.as_ref().unwrap();
        assert_eq!(f.children.len(), comp.children.len());
        assert_eq!(f.children.len(), comp.transforms.len());
        let mass = |a: &Fragment| a.children.iter().map(|c| c.mass).sum::<f64>();
        assert!((mass(original) - mass(&f)).abs() < 1e-5);
        assert!(f.groups[0].child_count > 1);
        assert!(f
            .groups
            .iter()
            .any(|g| g.name.as_deref() == Some("boot") && g.child_count > 0));
        let raw = f
            .extras
            .get("recovered_glass_raw")
            .unwrap()
            .as_bytes()
            .unwrap();
        assert_eq!(raw[6], 8);
        assert!(recover(&f, &mut ConversionReport::default()).is_none());
    }
}
