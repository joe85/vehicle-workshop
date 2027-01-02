//! Per-island light role and emissive intensity overrides (`workshop-lights.json`).
use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::lamps::{attach, LAMP_SHADER};
use super::signals::{add_joint, is_front_joint, is_headlight_joint, Beams};
use crate::geometry::encode::permute_vertexdata;
use crate::gta6::lamp_lenses::{dominant, tris};
use crate::ir::{Bone, Drawable, Fragment, Geometry, Shader};
use crate::value::NdArray;

pub const FILE: &str = "workshop-lights.json";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct LightOverrideEntry {
    pub id: String,
    pub center: [f32; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intensity: Option<f32>,
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct LightOverridesFile {
    #[serde(default)]
    pub overrides: Vec<LightOverrideEntry>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub halogen_fade: bool,
}

impl LightOverridesFile {
    pub fn load(source_dir: &Path) -> Result<Option<Self>, String> {
        let path = source_dir.join(FILE);
        if !path.is_file() {
            return Ok(None);
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let parsed: Self = serde_json::from_slice(&bytes)
            .map_err(|e| format!("{FILE}: {e}"))?;
        if parsed.is_empty() {
            return Ok(None);
        }
        Ok(Some(parsed))
    }

    pub fn is_empty(&self) -> bool {
        self.overrides.is_empty() && !self.halogen_fade
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct InspectedIsland {
    pub id: String,
    pub center: [f32; 3],
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
    pub tris: usize,
    pub detected_role: String,
    pub role: Option<String>,
    pub intensity: Option<f32>,
    pub positions: Vec<f32>,
    pub indices: Vec<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct InspectedMesh {
    pub positions: Vec<f32>,
    pub indices: Vec<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct LightsInspectReport {
    pub body: InspectedMesh,
    pub islands: Vec<InspectedIsland>,
    pub overrides: Vec<LightOverrideEntry>,
    pub halogen_fade: bool,
}

/// Disjoint-set union-find for O(V + F) connected island partitioning.
struct DisjointSet {
    parent: Vec<usize>,
}

impl DisjointSet {
    fn new(n: usize) -> Self {
        Self { parent: (0..n).collect() }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            let p = self.parent[x];
            self.parent[x] = self.parent[p];
            x = p;
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            self.parent[rb] = ra;
        }
    }
}

fn quantize(p: [f32; 3]) -> [i32; 3] {
    p.map(|v| (v * 10_000.0).round() as i32)
}

/// Partition `faces` into edge/vertex-connected islands in O(V + F).
pub fn connected_islands(positions: &[f32], faces: &[[usize; 3]]) -> Vec<Vec<usize>> {
    if faces.is_empty() {
        return vec![];
    }
    let mut dsu = DisjointSet::new(faces.len());
    let mut first_face_at_pos: HashMap<[i32; 3], usize> = HashMap::with_capacity(faces.len() * 2);
    for (fi, f) in faces.iter().enumerate() {
        for &vi in f {
            let p = [positions[3 * vi], positions[3 * vi + 1], positions[3 * vi + 2]];
            let key = quantize(p);
            match first_face_at_pos.get(&key) {
                Some(&other) => dsu.union(fi, other),
                None => {
                    first_face_at_pos.insert(key, fi);
                }
            }
        }
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for fi in 0..faces.len() {
        let root = dsu.find(fi);
        groups.entry(root).or_default().push(fi);
    }
    let mut islands: Vec<Vec<usize>> = groups.into_values().collect();
    islands.sort_by_key(|v| v[0]);
    islands
}

fn island_bounds(positions: &[f32], faces: &[[usize; 3]], island: &[usize]) -> ([f32; 3], [f32; 3], [f32; 3]) {
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for &fi in island {
        for &vi in &faces[fi] {
            for k in 0..3 {
                let v = positions[3 * vi + k];
                lo[k] = lo[k].min(v);
                hi[k] = hi[k].max(v);
            }
        }
    }
    let center = [0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5);
    (center, lo, hi)
}

fn island_id(center: [f32; 3], tris_count: usize, idx: usize) -> String {
    format!("{:.3},{:.3},{:.3}:{}:{}", center[0], center[1], center[2], tris_count, idx)
}

fn is_lamp_shader(shaders: &[Shader], shader_index: i64) -> bool {
    shaders
        .get(shader_index as usize)
        .and_then(|s| s.name.as_deref())
        .is_some_and(|n| n == LAMP_SHADER)
}

fn dominant_bone_name(g: &Geometry, bones: &[Bone], faces: &[[usize; 3]], island: &[usize]) -> String {
    let Some(palette) = g.bone_palette.as_deref() else {
        return "always_on".to_string();
    };
    let (ids, _) = dominant(&g.vertices);
    let mut counts: HashMap<usize, usize> = HashMap::new();
    for &fi in island {
        for &vi in &faces[fi] {
            if let Some(&bi) = palette.get(ids[vi]) {
                *counts.entry(bi as usize).or_default() += 1;
            }
        }
    }
    let Some((best_bi, _)) = counts.into_iter().max_by_key(|&(_, c)| c) else {
        return "always_on".to_string();
    };
    let name = bones[best_bi].name.to_ascii_lowercase();
    if is_lamp_role(&name) {
        name
    } else {
        "always_on".to_string()
    }
}

pub fn is_lamp_role(name: &str) -> bool {
    is_front_joint(name)
        || is_headlight_joint(name)
        || matches!(
            name,
            "taillight_l"
                | "taillight_r"
                | "taillight_m"
                | "taillight_m1"
                | "brakelight_l"
                | "brakelight_r"
                | "brakelight_m"
                | "brakelight_m1"
                | "brakelight_m2"
                | "indicator_lr"
                | "indicator_rr"
                | "indicator_lm"
                | "indicator_rm"
                | "indicator_lm1"
                | "indicator_rm1"
                | "reversinglight_l"
                | "reversinglight_r"
                | "reversinglight_m"
                | "reversinglight_m1"
        )
}

fn compact_island_mesh(positions: &[f32], faces: &[[usize; 3]], island: &[usize]) -> (Vec<f32>, Vec<u32>) {
    let mut remap: HashMap<usize, u32> = HashMap::with_capacity(island.len() * 2);
    let mut out_pos = Vec::with_capacity(island.len() * 6);
    let mut out_idx = Vec::with_capacity(island.len() * 3);
    for &fi in island {
        for &vi in &faces[fi] {
            let new_idx = match remap.get(&vi) {
                Some(&idx) => idx,
                None => {
                    let idx = (out_pos.len() / 3) as u32;
                    remap.insert(vi, idx);
                    for k in 0..3 {
                        out_pos.push((positions[3 * vi + k] * 1000.0).round() / 1000.0);
                    }
                    idx
                }
            };
            out_idx.push(new_idx);
        }
    }
    (out_pos, out_idx)
}

/// Extract a compact body mesh (from the coarsest populated LOD) and all LOD0 lamp islands,
/// with active mod kits, hidden extras, and shell attachments applied.
pub fn inspect_vehicle(
    source_dir: &Path,
    mods: &[super::mods::ModAttachment],
    hidden_extras: &std::collections::BTreeSet<String>,
    shells: &[std::path::PathBuf],
) -> Result<LightsInspectReport, String> {
    let base = source_dir
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Invalid vehicle folder")?;
    let hi_path = source_dir.join(format!("{base}_hi.yft"));
    let base_path = source_dir.join(format!("{base}.yft"));
    let primary_path = if hi_path.is_file() { &hi_path } else { &base_path };
    if !primary_path.is_file() {
        return Err(format!("Missing vehicle model in {}", source_dir.display()));
    }
    let mut report = crate::ir::ConversionReport::default();
    let apply_customs = |f: &mut Fragment, src_path: &Path, rpt: &mut crate::ir::ConversionReport| -> Result<(), String> {
        if !mods.is_empty() {
            super::mods::apply_mods(f, &src_path.to_string_lossy(), mods, None, rpt)?;
        }
        if !hidden_extras.is_empty() {
            super::mods::hide_bones(f, hidden_extras);
        }
        if !shells.is_empty() {
            super::shell::attach_shells(f, shells, src_path, rpt);
        }
        Ok(())
    };

    let mut frag = crate::gta5::read_yft(primary_path)
        .map_err(|e| format!("{e:?}"))?
        .fragment;
    apply_customs(&mut frag, primary_path, &mut report)?;

    // Run standard lamp detection so `detected_role` reflects what automatic conversion picks.
    let _ = super::signals::place_signals(&mut frag, Beams::LowAndHigh)?;
    let _ = super::tail_lamps::place_tail_lamps(&mut frag)?;
    let _ = super::lamps::bind_lamps_to_joints(&mut frag, true)?;

    let saved = LightOverridesFile::load(source_dir)?.unwrap_or_default();

    // Extract LOD0 lamp islands.
    let mut islands = Vec::new();
    let d = &frag.drawable;
    let bones = d.skeleton.as_ref().map(|s| s.bones.as_slice()).unwrap_or(&[]);
    if let Some(lod) = d.lods.iter().flatten().next() {
        for model in &lod.models {
            for g in &model.geometries {
                if !is_lamp_shader(&d.shaders, g.shader_index) {
                    continue;
                }
                let pos = g.vertices.positions.to_f32();
                let faces = tris(&g.indices);
                for (local_idx, island) in connected_islands(&pos, &faces).into_iter().enumerate() {
                    let (center, bbox_min, bbox_max) = island_bounds(&pos, &faces, &island);
                    let id = island_id(center, island.len(), local_idx);
                    let detected_role = dominant_bone_name(g, bones, &faces, &island);
                    let matched = match_override(&saved.overrides, &id, center, 0.05);
                    let (out_pos, out_idx) = compact_island_mesh(&pos, &faces, &island);
                    islands.push(InspectedIsland {
                        id,
                        center,
                        bbox_min,
                        bbox_max,
                        tris: island.len(),
                        detected_role,
                        role: matched.and_then(|m| m.role.clone()),
                        intensity: matched.and_then(|m| m.intensity),
                        positions: out_pos,
                        indices: out_idx,
                    });
                }
            }
        }
    }

    // Extract coarsest body mesh for fast WebGL2 rendering, with mods applied.
    let body_frag = if base_path.is_file() && primary_path != &base_path {
        match crate::gta5::read_yft(&base_path) {
            Ok(mut bf) => {
                let _ = apply_customs(&mut bf.fragment, &base_path, &mut report);
                bf.fragment
            }
            Err(_) => frag,
        }
    } else {
        frag
    };
    let body = extract_body_mesh(&body_frag.drawable);

    Ok(LightsInspectReport {
        body,
        islands,
        overrides: saved.overrides,
        halogen_fade: saved.halogen_fade,
    })
}

fn extract_body_mesh(d: &Drawable) -> InspectedMesh {
    let mut out_pos = Vec::new();
    let mut out_idx = Vec::new();
    // Prefer LOD2 or LOD1 for lightweight silhouette; fall back to whatever is populated.
    let lod = d.lods.iter().rev().flatten().next();
    let Some(lod) = lod else {
        return InspectedMesh { positions: out_pos, indices: out_idx };
    };
    for model in &lod.models {
        for g in &model.geometries {
            if is_lamp_shader(&d.shaders, g.shader_index) {
                continue;
            }
            let pos = g.vertices.positions.to_f32();
            let faces = tris(&g.indices);
            let base = (out_pos.len() / 3) as u32;
            out_pos.extend(pos.iter().map(|v| (v * 1000.0).round() / 1000.0));
            for f in faces {
                out_idx.push(base + f[0] as u32);
                out_idx.push(base + f[1] as u32);
                out_idx.push(base + f[2] as u32);
            }
        }
    }
    InspectedMesh { positions: out_pos, indices: out_idx }
}

fn dist_sq(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    dx * dx + dy * dy + dz * dz
}

fn match_override<'a>(
    overrides: &'a [LightOverrideEntry],
    id: &str,
    center: [f32; 3],
    max_dist: f32,
) -> Option<&'a LightOverrideEntry> {
    if let Some(exact) = overrides.iter().find(|o| o.id == id) {
        return Some(exact);
    }
    let max_sq = max_dist * max_dist;
    overrides
        .iter()
        .filter(|o| dist_sq(o.center, center) <= max_sq)
        .min_by(|a, b| dist_sq(a.center, center).total_cmp(&dist_sq(b.center, center)))
}

fn find_or_create_lamp_joint(
    d: &mut Drawable,
    name: &str,
    center: [f32; 3],
) -> Result<Option<usize>, String> {
    let Some(sk) = &d.skeleton else { return Ok(None) };
    if let Some(idx) = sk.bones.iter().position(|b| b.name.eq_ignore_ascii_case(name)) {
        return Ok(Some(idx));
    }
    // Create a new joint under chassis (bone 0) at `center`.
    let static_name: &'static str = match name {
        "headlight_l" => "headlight_l",
        "headlight_r" => "headlight_r",
        "headlight_hi_l" => "headlight_hi_l",
        "headlight_hi_r" => "headlight_hi_r",
        "drlight_lf" => "drlight_lf",
        "drlight_rf" => "drlight_rf",
        "indicator_lf" => "indicator_lf",
        "indicator_rf" => "indicator_rf",
        "indicator_lr" => "indicator_lr",
        "indicator_rr" => "indicator_rr",
        "taillight_l" => "taillight_l",
        "taillight_r" => "taillight_r",
        "brakelight_l" => "brakelight_l",
        "brakelight_r" => "brakelight_r",
        "brakelight_m" => "brakelight_m",
        "reversinglight_l" => "reversinglight_l",
        "reversinglight_r" => "reversinglight_r",
        _ => return Ok(None),
    };
    add_joint(d, static_name, 0, &[center])
}

/// Apply user light role and intensity overrides across all LODs of `frag`.
pub fn apply_overrides(frag: &mut Fragment, overrides: &LightOverridesFile) -> Result<usize, String> {
    if overrides.overrides.is_empty() {
        return Ok(0);
    }
    let d = &mut frag.drawable;
    let mut applied = 0usize;

    // Pre-pass: ensure all requested target bones exist on the skeleton.
    let mut target_bones: HashMap<String, usize> = HashMap::new();
    for entry in &overrides.overrides {
        let Some(role) = entry.role.as_deref() else { continue };
        if matches!(role, "always_on" | "off") {
            target_bones.insert(role.to_string(), 0);
        } else if !target_bones.contains_key(role) {
            if let Some(bi) = find_or_create_lamp_joint(d, role, entry.center)? {
                target_bones.insert(role.to_string(), bi);
            }
        }
    }

    // Apply role (bone rebinding) and intensity (shader split) per LOD/model/geometry.
    for lod_idx in 0..d.lods.len() {
        let Some(lod) = &mut d.lods[lod_idx] else { continue };
        let max_dist = if lod_idx == 0 { 0.05 } else { 0.14 };
        for model in &mut lod.models {
            let mut extra_geoms: Vec<Geometry> = Vec::new();
            for g in &mut model.geometries {
                if !is_lamp_shader(&d.shaders, g.shader_index) {
                    continue;
                }
                let pos = g.vertices.positions.to_f32();
                let faces = tris(&g.indices);
                let islands = connected_islands(&pos, &faces);
                if islands.is_empty() {
                    continue;
                }

                // Group faces that need an intensity split (intensity != 1.0 or role == "off").
                let mut intensity_groups: HashMap<i32, Vec<bool>> = HashMap::new();
                let mut any_split = false;

                for (local_idx, island) in islands.into_iter().enumerate() {
                    let (center, _, _) = island_bounds(&pos, &faces, &island);
                    let id = island_id(center, island.len(), local_idx);
                    let Some(ov) = match_override(&overrides.overrides, &id, center, max_dist) else {
                        continue;
                    };

                    if let Some(role) = ov.role.as_deref() {
                        if let Some(&bone_idx) = target_bones.get(role) {
                            let mut marked = vec![false; faces.len()];
                            for &fi in &island {
                                marked[fi] = true;
                            }
                            if matches!(role, "always_on" | "off") {
                                // Clear vertex alpha so rear/signal lamp numbers don't linger.
                                clear_alpha(g, &faces, &island);
                            }
                            attach(g, &marked, bone_idx);
                            applied += 1;
                        }
                    }

                    let eff_intensity = if ov.role.as_deref() == Some("off") {
                        Some(0.0f32)
                    } else {
                        ov.intensity.filter(|&v| (v - 1.0).abs() > 1e-3)
                    };
                    if let Some(scale) = eff_intensity {
                        let key = (scale * 1000.0).round() as i32;
                        let mask = intensity_groups.entry(key).or_insert_with(|| vec![false; faces.len()]);
                        for &fi in &island {
                            mask[fi] = true;
                        }
                        any_split = true;
                        applied += 1;
                    }
                }

                if any_split {
                    let mut keep_main = vec![true; faces.len()];
                    for (key, mask) in intensity_groups {
                        let scale = key as f32 / 1000.0;
                        for (fi, &m) in mask.iter().enumerate() {
                            if m {
                                keep_main[fi] = false;
                            }
                        }
                        let mut sub = subset_geometry(g, &mask);
                        let orig_idx = g.shader_index;
                        let mut sh = d.shaders[orig_idx as usize].clone();
                        sh.extras.set("emissive_scale", f64::from(scale));
                        sh.extras.set("light_override_source", orig_idx);
                        d.shaders.push(sh);
                        sub.shader_index = (d.shaders.len() - 1) as i64;
                        extra_geoms.push(sub);
                    }
                    if keep_main.contains(&true) {
                        *g = subset_geometry(g, &keep_main);
                    } else {
                        // Replace in-place with the first extra_geom so we don't leave an empty geometry.
                        if let Some(first) = extra_geoms.pop() {
                            *g = first;
                        }
                    }
                }
            }
            model.geometries.extend(extra_geoms);
        }
    }
    Ok(applied)
}

fn clear_alpha(g: &mut Geometry, faces: &[[usize; 3]], island: &[usize]) {
    let Some(Some(col)) = g.vertices.colors.first_mut() else {
        return;
    };
    let n_verts = g.vertices.positions.len();
    let mut marked = vec![false; n_verts];
    for &fi in island {
        for &vi in &faces[fi] {
            marked[vi] = true;
        }
    }
    let mut data = col.as_f64_vec();
    for (vi, &m) in marked.iter().enumerate() {
        if m && 4 * vi + 3 < data.len() {
            data[4 * vi + 3] = 0.0;
        }
    }
    *col = NdArray::from_u8(
        vec![n_verts, 4],
        &data.into_iter().map(|v| v.clamp(0.0, 255.0).round() as u8).collect::<Vec<_>>(),
    );
}

fn subset_geometry(g: &Geometry, keep_faces: &[bool]) -> Geometry {
    let faces = tris(&g.indices);
    let n_verts = g.vertices.positions.len();
    let mut used = vec![false; n_verts];
    let mut kept_tris = Vec::new();
    for (fi, &keep) in keep_faces.iter().enumerate() {
        if keep {
            for &vi in &faces[fi] {
                used[vi] = true;
                kept_tris.push(vi);
            }
        }
    }
    let mut remap = vec![usize::MAX; n_verts];
    let mut order: Vec<i64> = Vec::new();
    for (vi, &u) in used.iter().enumerate() {
        if u {
            remap[vi] = order.len();
            order.push(vi as i64);
        }
    }
    let new_indices: Vec<u16> = kept_tris.into_iter().map(|vi| remap[vi] as u16).collect();
    let mut out = g.clone();
    out.vertices = permute_vertexdata(&g.vertices, &order);
    out.indices = NdArray::from_u16(vec![new_indices.len()], &new_indices);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Lod, Model, Skeleton, VertexData};

    #[test]
    fn connected_islands_separates_disconnected_quads() {
        let pos = [
            0.0f32, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 0.0, 1.0, 1.0,
            -2.0, -1.0, 0.0, -1.0, -1.0, 0.0, -1.0, -1.0, 1.0, -2.0, -1.0, 1.0,
        ];
        let faces = [[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]];
        let islands = connected_islands(&pos, &faces);
        assert_eq!(islands.len(), 2);
        assert_eq!(islands[0], vec![0, 1]);
        assert_eq!(islands[1], vec![2, 3]);
    }

    #[test]
    fn apply_overrides_rebinds_bone_and_splits_intensity() -> Result<(), String> {
        let bone = |name: &str, t: [f32; 3]| Bone {
            name: name.into(),
            parent: -1,
            rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
            scale: NdArray::from_f32(vec![3], &[1., 1., 1.]),
            translation: NdArray::from_f32(vec![3], &t),
            ..Default::default()
        };
        let pos = [
            -1.0f32, 2.0, 0.0, -0.8, 2.0, 0.0, -0.9, 2.0, 0.2,
            1.0, 2.0, 0.0, 0.8, 2.0, 0.0, 0.9, 2.0, 0.2,
        ];
        let g = Geometry {
            shader_index: 0,
            bone_palette: Some(vec![0]),
            indices: NdArray::from_u16(vec![6], &[0, 1, 2, 3, 4, 5]),
            vertices: VertexData {
                positions: NdArray::from_f32(vec![6, 3], &pos),
                blend_indices: Some(NdArray::from_u8(vec![6, 4], &[0; 24])),
                blend_weights: Some(NdArray::from_u8(vec![6, 4], &[255, 0, 0, 0].repeat(6))),
                colors: vec![Some(NdArray::from_u8(vec![6, 4], &[0; 24]))],
                ..Default::default()
            },
            ..Default::default()
        };
        let mut frag = Fragment {
            drawable: Drawable {
                skeleton: Some(Skeleton {
                    bones: vec![bone("chassis", [0., 0., 0.]), bone("indicator_lf", [-0.9, 2.0, 0.1])],
                    ..Default::default()
                }),
                shaders: vec![Shader { name: Some(LAMP_SHADER.into()), ..Default::default() }],
                lods: vec![Some(Lod { models: vec![Model { geometries: vec![g], ..Default::default() }], ..Default::default() }), None, None, None],
                ..Default::default()
            },
            ..Default::default()
        };
        let overrides = LightOverridesFile {
            halogen_fade: false,
            overrides: vec![LightOverrideEntry {
                id: "x".into(),
                center: [-0.9, 2.0, 0.1],
                role: Some("indicator_lf".into()),
                intensity: Some(2.5),
            }],
        };
        let applied = apply_overrides(&mut frag, &overrides)?;
        assert_eq!(applied, 2);
        let geoms = &frag.drawable.lods[0].as_ref().unwrap().models[0].geometries;
        assert_eq!(geoms.len(), 2);
        let scaled_sh = &frag.drawable.shaders[geoms[1].shader_index as usize];
        assert_eq!(scaled_sh.extras.get("emissive_scale").and_then(crate::value::Value::as_f64), Some(2.5));
        Ok(())
    }
}
