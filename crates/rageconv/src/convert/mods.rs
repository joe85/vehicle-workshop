//! Apply GTA V carcols.meta visual mods (turnOffBones hiding + bone-attached mod YFTs).
use crate::ir::{Bone, ConversionReport, Fragment, Geometry, Model, Shader};
use crate::materials::shadergroup::ShaderRecord;
use crate::pyobj::ToValue;
use crate::skeleton::derive::worlds_any;
use crate::value::{NdArray, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
pub struct CachedMod {
    pub fragment: Fragment,
    pub shader_records: Vec<ShaderRecord>,
}

pub type ModCache = Arc<Mutex<HashMap<PathBuf, CachedMod>>>;

#[derive(Hash, PartialEq, Eq)]
struct ShaderDedupKey {
    ir_name: Option<String>,
    ir_hash: i64,
    draw_bucket: i64,
    rec_hash: i64,
    rec_raw: Vec<u8>,
    buffers: Vec<Vec<u8>>,
    textures: Vec<Option<(i64, Option<u64>, Option<u32>, Option<String>, Option<String>)>>,
}

fn shader_dedup_key(s: &Shader, rec: &ShaderRecord) -> ShaderDedupKey {
    ShaderDedupKey {
        ir_name: s.name.clone(),
        ir_hash: s.name_hash,
        draw_bucket: s.draw_bucket,
        rec_hash: rec.name_hash,
        rec_raw: rec.raw.clone(),
        buffers: rec.buffers.clone(),
        textures: rec
            .textures
            .iter()
            .map(|t| {
                t.as_ref().map(|slot| {
                    (
                        slot.slot,
                        slot.key64,
                        slot.name_hash,
                        slot.name.clone(),
                        slot.inline_name.clone(),
                    )
                })
            })
            .collect(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModAttachment {
    pub yft_path: PathBuf,
    pub kit_livery: bool,
    pub bone: String,
    pub turn_off_bones: Vec<String>,
}

pub const KIT_TEXTURE: &str = "rvc_kit_livery";

fn second_diffuse(shader: &Shader) -> Option<&str> {
    shader.params.iter().find(|p| p.name.as_deref() == Some("DiffuseSampler2"))?
        .value.get("name")?.as_str()
}

fn kit_target(shader: &Shader) -> bool {
    let Some(slot) = second_diffuse(shader) else { return false };
    match shader.name.as_deref() {
        Some("vehicle_paint4") => slot.eq_ignore_ascii_case("blank"),
        Some("vehicle_paint3") => slot.to_ascii_lowercase().contains("_sign_"),
        _ => false,
    }
}

// Some VMT_LIVERY_MOD files use a tiny quad solely to carry the paint
// texture. Keep real meshes on the usual attachment path.
pub fn kit_artwork(path: &Path) -> Result<Option<crate::ir::Texture>, String> {
    let d = crate::gta5::read_yft_drawable(path)?;
    let [shader] = d.shaders.as_slice() else { return Ok(None) };
    if shader.name.as_deref() != Some("vehicle_paint4") { return Ok(None); }
    let Some(name) = second_diffuse(shader) else { return Ok(None) };
    if d.lods.iter().flatten().flat_map(|l| &l.models).flat_map(|m| &m.geometries)
        .any(|g| g.vertices.count() > 4 || g.indices.size() > 6)
    {
        return Ok(None);
    }
    Ok(d.embedded_textures.into_iter().find(|t| {
        t.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(name))
            && t.mips.first().is_some_and(|m| !m.is_empty())
    }))
}

pub fn kit_layer<'a>(drawable: &'a crate::ir::Drawable, shader: &Shader) -> Option<&'a str> {
    let name = drawable.extras.get("kit_livery")?.as_str()?;
    kit_target(shader).then_some(name)
}

fn identity4() -> [[f64; 4]; 4] {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn matmul4(a: &[[f64; 4]; 4], b: &[[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let mut o = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            let p0 = a[i][0] * b[0][j];
            let p1 = a[i][1] * b[1][j];
            o[i][j] = a[i][2].mul_add(b[2][j], p0) + a[i][3].mul_add(b[3][j], p1);
        }
    }
    o
}

fn is_identity4(m: &[[f64; 4]; 4]) -> bool {
    let id = identity4();
    (0..4).all(|r| (0..4).all(|c| (m[r][c] - id[r][c]).abs() < 1e-6))
}

fn collect_hidden_bones(bones: &[Bone], turn_off_names: &BTreeSet<String>) -> BTreeSet<i64> {
    let mut hidden = BTreeSet::new();
    for (i, b) in bones.iter().enumerate() {
        if turn_off_names.contains(&b.name.to_ascii_lowercase()) {
            hidden.insert(i as i64);
        }
    }
    if hidden.is_empty() {
        return hidden;
    }
    // Expand to all descendant bones, matching GTA V bone visibility propagation.
    loop {
        let mut added = false;
        for (i, b) in bones.iter().enumerate() {
            let idx = i as i64;
            if !hidden.contains(&idx) && b.parent >= 0 && hidden.contains(&b.parent) {
                hidden.insert(idx);
                added = true;
            }
        }
        if !added {
            break;
        }
    }
    hidden
}

pub(super) fn dominant_bones(g: &Geometry) -> Option<Vec<i64>> {
    let v = &g.vertices;
    let (bi, bw) = (v.blend_indices.as_ref()?, v.blend_weights.as_ref()?);
    let n = v.count();
    let k = bw.shape[1];
    let ki = bi.shape[1];
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let mut best_j = 0;
        let mut best_w = -1i128;
        for j in 0..k {
            let w = bw.get_int(i * k + j);
            if w > best_w {
                best_w = w;
                best_j = j;
            }
        }
        let mut id = bi.get_int(i * ki + best_j) as i64;
        if let Some(pal) = g.bone_palette.as_ref().filter(|p| !p.is_empty()) {
            id = *pal.get(id as usize)?;
        }
        out.push(if best_w > 0 { id } else { -1 });
    }
    Some(out)
}

/// The stock cover, bowl, bulb and glass are rigidly weighted to one part
/// on *both* sides. Split only those vertices, including mixed body batches.
pub(super) fn split_pods(
    frag: &mut Fragment,
    plan: &super::popup::Pods,
    high: Option<&crate::skeleton::derive::HighBeams>,
) -> Result<(), String> {
    let d = &mut frag.drawable;
    let Some(skel) = &d.skeleton else { return Ok(()) };
    let Some(stock) = skel.bones.iter().position(|b| b.name.eq_ignore_ascii_case(&plan.bone)) else { return Ok(()) };
    let targets = ["vw_pod_l", "vw_pod_r"];
    if skel.bones[stock].parent != 0 || skel.bones.iter().any(|b| targets.contains(&b.name.as_str())) {
        return Ok(());
    }
    let mut sides = [0; 2];
    for g in d.lods.iter().flatten().flat_map(|l| &l.models).flat_map(|m| &m.geometries) {
        let Some(ids) = dominant_bones(g) else { continue };
        for (i, _) in ids.iter().enumerate().filter(|(_, id)| **id == stock as i64) {
            let [x, y, z] = [0, 1, 2].map(|k| g.vertices.positions.get_f64(3*i+k));
            let beam = plan.beams[usize::from(x > 0.)];
            let offset = std::array::from_fn(|k| [x,y,z][k] - beam[k] as f64);
            if x.abs() < 0.05 || crate::skeleton::la::norm3(offset) > 0.75 {
                return Ok(());
            }
            sides[usize::from(x > 0.)] += 1;
        }
    }
    if sides.contains(&0) { return Ok(()) }
    let mut pods = [0; 2];
    for (side, name) in targets.into_iter().enumerate() {
        let x = plan.hinges[side].origin[0];
        let joint = super::signals::add_joint(d, name, 0, &[plan.hinges[side].origin])?
            .ok_or("Missing headlight pod parent")?;
        pods[side] = joint;
        for g in d.lods.iter_mut().flatten().flat_map(|l| &mut l.models).flat_map(|m| &mut m.geometries) {
            if !g.bone_palette.as_ref().is_some_and(|p| p.contains(&(stock as i64))) { continue }
            let Some(ids) = dominant_bones(g) else { continue };
            let mask: Vec<_> = (0..g.indices.size()/3).map(|t| (0..3).all(|k| {
                let i = g.indices.get_int(3*t+k) as usize;
                ids.get(i) == Some(&(stock as i64)) && g.vertices.positions.get_f64(3*i) * x as f64 > 0.
            })).collect();
            let count = mask.iter().filter(|v| **v).count();
            if count > 0 && super::lamps::attach(g, &mask, joint) != count {
                return Err(format!("Could not bind {name} to all its faces"));
            }
        }
    }
    light_pods(d, pods, plan, high)
}

/// Reflectors may share a material with trim elsewhere on the car. Only the bowls
/// inside the pods borrow the fixed beam joints' lights as the covers rotate.
fn light_pods(
    d: &mut crate::ir::Drawable,
    pods: [usize; 2],
    plan: &super::popup::Pods,
    high: Option<&crate::skeleton::derive::HighBeams>,
) -> Result<(), String> {
    use crate::gta6::lamp_lenses::{_subset, tris};
    let chrome = match &plan.reflectors {
        super::popup::Reflectors::Chrome(id) => *id,
        super::popup::Reflectors::Custom(treatment) => return treatment.apply(d, pods, &plan.hinges),
    };
    for (side, suffix) in ["l", "r"].into_iter().enumerate() {
        let pod = pods[side];
        let low = plan.beams[side];
        let inner_beam = high.map(|pair| pair.points[side]).filter(|p| p[0].abs() + 0.04 < low[0].abs());
        let split = inner_beam.map_or(0., |p| (p[0].abs() + low[0].abs()) * 0.5);
        for inner in [false, true] {
            if inner && inner_beam.is_none() { continue }
            let beam = if inner { format!("headlight_hi_{suffix}") } else { format!("headlight_{suffix}") };
            if !d.skeleton.as_ref().unwrap().bones.iter().any(|b| b.name == beam) {
                let Some(pair) = high.filter(|_| inner) else { continue };
                super::signals::add_joint(d, &beam, 0, &[pair.points[side]])?;
            }
            let spare = format!("{beam}{}_pod", super::lamps::SPARE);
            let centre = plan.hinges[side].origin;
            let joint = super::signals::add_joint(d, &spare, pod, &[centre])?
                .ok_or("Missing reflector parent")?;
            for m in d.lods.iter_mut().flatten().flat_map(|l| &mut l.models) {
                let mut lights = Vec::new();
                for g in m.geometries.iter_mut().filter(|g| g.shader_index == chrome) {
                    let Some(ids) = dominant_bones(g) else { continue };
                    let mask: Vec<_> = tris(&g.indices).into_iter().map(|face| face.iter().all(|&i| {
                        ids[i] == pod as i64 && (g.vertices.positions.get_f64(3 * i).abs() < split as f64) == inner
                    })).collect();
                    let count = mask.iter().filter(|&&v| v).count();
                    if count == 0 { continue }
                    let mut lamp = _subset(g, &mask);
                    lamp.shader_index = super::glowing::lamp_shader(&mut d.shaders, g.shader_index);
                    let n = lamp.vertices.count();
                    let white = [255, 255, 255, side as u8 + 1].repeat(n);
                    lamp.vertices.colors = vec![Some(NdArray::from_u8(vec![n, 4], &white))];
                    if super::lamps::attach(&mut lamp, &vec![true; count], joint) != count {
                        return Err(format!("Could not bind {spare}"));
                    }
                    if count == mask.len() {
                        *g = lamp;
                    } else {
                        *g = _subset(g, &mask.iter().map(|v| !v).collect::<Vec<_>>());
                        lights.push(lamp);
                    }
                }
                m.geometries.extend(lights);
            }
        }
    }
    Ok(())
}

fn filter_hidden_triangles(mut g: Geometry, hidden: &BTreeSet<i64>) -> Option<Geometry> {
    let Some(own) = dominant_bones(&g) else {
        return Some(g);
    };
    let n_tris = g.indices.size() / 3;
    let mut keep_tris = Vec::with_capacity(n_tris);
    let mut removed_any = false;
    for t in 0..n_tris {
        let a = g.indices.get_int(3 * t) as usize;
        let b = g.indices.get_int(3 * t + 1) as usize;
        let c = g.indices.get_int(3 * t + 2) as usize;
        let is_hidden = own.get(a).is_some_and(|id| hidden.contains(id))
            && own.get(b).is_some_and(|id| hidden.contains(id))
            && own.get(c).is_some_and(|id| hidden.contains(id));
        if is_hidden {
            removed_any = true;
        } else {
            keep_tris.push([a as u32, b as u32, c as u32]);
        }
    }
    if !removed_any {
        return Some(g);
    }
    if keep_tris.is_empty() {
        return None;
    }
    let max_idx = keep_tris.iter().flatten().copied().max().unwrap_or(0);
    if max_idx <= u16::MAX as u32 {
        let mut flat = Vec::with_capacity(keep_tris.len() * 3);
        for &[a, b, c] in &keep_tris {
            flat.push(a as u16);
            flat.push(b as u16);
            flat.push(c as u16);
        }
        g.indices = NdArray::from_u16(vec![keep_tris.len(), 3], &flat);
    } else {
        let mut flat = Vec::with_capacity(keep_tris.len() * 3);
        for &[a, b, c] in &keep_tris {
            flat.push(a);
            flat.push(b);
            flat.push(c);
        }
        g.indices = NdArray::from_u32(vec![keep_tris.len(), 3], &flat);
    }
    Some(g)
}

pub fn hide_bones(frag: &mut Fragment, turn_off_names: &BTreeSet<String>) -> usize {
    if turn_off_names.is_empty() {
        return 0;
    }
    let Some(bones) = frag.drawable.skeleton.as_ref().map(|s| s.bones.as_slice()) else {
        return 0;
    };
    let hidden = collect_hidden_bones(bones, turn_off_names);
    if hidden.is_empty() {
        return 0;
    }
    let hidden_tags: HashSet<i64> = hidden
        .iter()
        .filter_map(|&idx| bones.get(idx as usize).map(|b| b.tag))
        .collect();

    for lod in frag.drawable.lods.iter_mut().flatten() {
        for model in &mut lod.models {
            if !model.skinned {
                if hidden.contains(&model.bone_index) {
                    model.geometries.clear();
                }
                continue;
            }
            let mut kept = Vec::with_capacity(model.geometries.len());
            for geo in std::mem::take(&mut model.geometries) {
                if geo.bone_palette.is_some()
                    && geo.vertices.blend_indices.is_some()
                    && geo.vertices.blend_weights.is_some()
                {
                    if let Some(filtered) = filter_hidden_triangles(geo, &hidden) {
                        kept.push(filtered);
                    }
                } else if !hidden.contains(&model.bone_index) {
                    kept.push(geo);
                }
            }
            model.geometries = kept;
        }
        lod.models.retain(|m| !m.geometries.is_empty());
    }

    for child in &mut frag.children {
        if hidden_tags.contains(&child.bone_tag) {
            child.drawable = None;
            child.damaged_drawable = None;
        }
    }

    hidden.len()
}

fn transform_points(arr: &NdArray, m: &[[f64; 4]; 4]) -> NdArray {
    let mut data = arr.to_f32();
    for row in data.chunks_exact_mut(3) {
        let [x, y, z] = [row[0] as f64, row[1] as f64, row[2] as f64];
        row[0] = (m[0][0] * x + m[0][1] * y + m[0][2] * z + m[0][3]) as f32;
        row[1] = (m[1][0] * x + m[1][1] * y + m[1][2] * z + m[1][3]) as f32;
        row[2] = (m[2][0] * x + m[2][1] * y + m[2][2] * z + m[2][3]) as f32;
    }
    NdArray::from_f32(arr.shape.clone(), &data)
}

fn transform_vectors(arr: &NdArray, m: &[[f64; 4]; 4]) -> NdArray {
    let stride = arr.shape.get(1).copied().unwrap_or(3);
    if stride < 3 {
        return arr.clone();
    }
    let mut data = arr.to_f32();
    for row in data.chunks_exact_mut(stride) {
        let [x, y, z] = [row[0] as f64, row[1] as f64, row[2] as f64];
        let nx = m[0][0] * x + m[0][1] * y + m[0][2] * z;
        let ny = m[1][0] * x + m[1][1] * y + m[1][2] * z;
        let nz = m[2][0] * x + m[2][1] * y + m[2][2] * z;
        let len = (nx * nx + ny * ny + nz * nz).sqrt();
        if len > 1e-12 {
            row[0] = (nx / len) as f32;
            row[1] = (ny / len) as f32;
            row[2] = (nz / len) as f32;
        }
    }
    NdArray::from_f32(arr.shape.clone(), &data)
}

fn resolve_mod_bone(
    mod_bone_idx: i64,
    mod_bones: &[Bone],
    base_bones: &[Bone],
    fallback_idx: i64,
) -> i64 {
    if let Some(mb) = mod_bones.get(mod_bone_idx as usize) {
        if !mb.name.eq_ignore_ascii_case("chassis") {
            if let Some(pos) = base_bones
                .iter()
                .position(|b| b.name.eq_ignore_ascii_case(&mb.name))
            {
                return pos as i64;
            }
        }
    }
    fallback_idx
}

fn prepare_mod_geometry(
    mut geo: Geometry,
    shader_remap: &[i64],
    mod_bones: &[Bone],
    base_bones: &[Bone],
    fallback_bone_idx: i64,
    skinned: bool,
    xform: &[[f64; 4]; 4],
) -> Geometry {
    if let Some(&mapped) = shader_remap.get(geo.shader_index as usize) {
        geo.shader_index = mapped;
    }
    let has_skin = skinned
        && geo.bone_palette.as_ref().is_some_and(|p| !p.is_empty())
        && geo.vertices.blend_indices.is_some()
        && geo.vertices.blend_weights.is_some();
    if has_skin {
        for b in geo.bone_palette.iter_mut().flatten() {
            *b = resolve_mod_bone(*b, mod_bones, base_bones, fallback_bone_idx);
        }
    }
    place_geometry(&mut geo, xform, (!has_skin).then_some(fallback_bone_idx));
    geo
}

/// Place a part in drawable space. Rigid parts need a vertex binding once
/// their model-local coordinates have been baked into the vertices.
pub(crate) fn place_geometry(geo: &mut Geometry, xform: &[[f64; 4]; 4], rigid: Option<i64>) {
    if !is_identity4(xform) {
        geo.vertices.positions = transform_points(&geo.vertices.positions, xform);
        if let Some(normals) = &geo.vertices.normals {
            geo.vertices.normals = Some(transform_vectors(normals, xform));
        }
        if let Some(tangents) = &geo.vertices.tangents {
            geo.vertices.tangents = Some(transform_vectors(tangents, xform));
        }
        for (_, v) in &mut geo.vertices.extra_tangents.0 {
            *v = transform_vectors(v, xform);
        }
        geo.aabb_min = None;
        geo.aabb_max = None;
    }
    if let Some(joint) = rigid {
        let n = geo.vertices.count();
        geo.bone_palette = Some(vec![joint]);
        geo.vertices.blend_indices = Some(NdArray::from_u8(vec![n, 4], &vec![0u8; n * 4]));
        geo.vertices.blend_weights = Some(NdArray::from_u8(vec![n, 4], &[255, 0, 0, 0].repeat(n)));
    }
}

pub(super) fn level_mod_path(base_yft: &str, mod_yft: &Path) -> PathBuf {
    if super::pipeline::level_suffix(base_yft) == "_hi" {
        if let Some(stem) = mod_yft.file_stem().and_then(|s| s.to_str()) {
            if !stem.to_ascii_lowercase().ends_with("_hi") {
                let hi = mod_yft.with_file_name(format!("{stem}_hi.yft"));
                if hi.is_file() {
                    return hi;
                }
            }
        }
    }
    mod_yft.to_path_buf()
}

pub fn apply_mods(
    frag: &mut Fragment,
    yft: &str,
    mods: &[ModAttachment],
    cache: Option<&ModCache>,
    report: &mut ConversionReport,
) -> Result<(), String> {
    if mods.is_empty() {
        return Ok(());
    }

    let turn_off_names: BTreeSet<String> = mods
        .iter()
        .flat_map(|m| m.turn_off_bones.iter())
        .map(|s| s.to_ascii_lowercase())
        .collect();
    let hidden_count = hide_bones(frag, &turn_off_names);
    if hidden_count > 0 {
        report.add(
            "info",
            "mods",
            format!("Hid {hidden_count} stock bone(s) replaced by selected mods"),
        );
    }

    let base_bones = frag
        .drawable
        .skeleton
        .as_ref()
        .map(|s| s.bones.as_slice())
        .unwrap_or(&[]);
    let base_worlds = if base_bones.is_empty() {
        vec![]
    } else {
        worlds_any(base_bones)?
    };

    let mut mod_shader_dedup: HashMap<ShaderDedupKey, i64> = HashMap::new();
    let mut records = match frag.drawable.extras.remove("mod_shader_records") {
        Some(Value::List(list)) => list,
        _ => Vec::new(),
    };

    for att in mods {
        if att.kit_livery {
            if let Some(mut texture) = kit_artwork(&att.yft_path)? {
                if frag.drawable.shaders.iter().any(kit_target) {
                    // Mod variants can share their original texture name with
                    // one another and with the base dictionary.
                    let name = KIT_TEXTURE;
                    texture.name = Some(name.into());
                    texture.name_hash = Some(crate::hashes::joaat(name) as i64);
                    texture.key64 = None;
                    frag.drawable.embedded_textures.push(texture);
                    frag.drawable.extras.set("kit_livery", name);
                    continue;
                }
            }
        }
        let mod_path = level_mod_path(yft, &att.yft_path);
        let (mod_frag, mod_records) = if let Some(cached) = cache
            .and_then(|c| c.lock().ok())
            .and_then(|map| map.get(&mod_path).cloned())
        {
            (cached.fragment, cached.shader_records)
        } else {
            let mod_g5 = crate::gta5::read_yft(&mod_path)
                .map_err(|e| format!("{}: {e:?}", mod_path.display()))?;
            let mod_sg = crate::materials::shadergroup::gta5_fragment_shader_group(
                &mod_g5.rsc.r#virtual,
                &mod_g5.rsc.physical,
            )
            .map_err(|e| format!("{}: {e:?}", mod_path.display()))?;
            let records = mod_sg.shaders;
            if let Some(c) = cache {
                if let Ok(mut map) = c.lock() {
                    map.insert(
                        mod_path.clone(),
                        CachedMod {
                            fragment: mod_g5.fragment.clone(),
                            shader_records: records.clone(),
                        },
                    );
                }
            }
            (mod_g5.fragment, records)
        };

        let target_idx = base_bones
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case(&att.bone))
            .unwrap_or_else(|| {
                report.add(
                    "warning",
                    "mods",
                    format!(
                        "Attachment bone '{}' not found for {}; falling back to root bone",
                        att.bone,
                        mod_path.file_name().unwrap_or_default().to_string_lossy()
                    ),
                );
                0
            });
        let target_world = base_worlds.get(target_idx).copied().unwrap_or_else(identity4);

        let mut shader_remap = Vec::with_capacity(mod_frag.drawable.shaders.len());
        for (i, sh) in mod_frag.drawable.shaders.into_iter().enumerate() {
            let rec = mod_records.get(i);
            if let Some(rec) = rec {
                let key = shader_dedup_key(&sh, rec);
                if let Some(&existing) = mod_shader_dedup.get(&key) {
                    shader_remap.push(existing);
                    continue;
                }
                let idx = frag.drawable.shaders.len() as i64;
                mod_shader_dedup.insert(key, idx);
                frag.drawable.shaders.push(sh);
                records.push(rec.to_value());
                shader_remap.push(idx);
            } else {
                let idx = frag.drawable.shaders.len() as i64;
                frag.drawable.shaders.push(sh);
                shader_remap.push(idx);
            }
        }

        for tex in mod_frag.drawable.embedded_textures {
            let exists = frag.drawable.embedded_textures.iter().any(|t| {
                (t.key64.is_some() && t.key64 == tex.key64)
                    || (t.name.is_some() && t.name == tex.name)
            });
            if !exists {
                frag.drawable.embedded_textures.push(tex);
            }
        }

        let mod_bones = mod_frag
            .drawable
            .skeleton
            .as_ref()
            .map(|s| s.bones.as_slice())
            .unwrap_or(&[]);
        let mod_worlds = if !mod_bones.is_empty() {
            worlds_any(mod_bones)?
        } else {
            vec![]
        };

        let fallback_lod = mod_frag
            .drawable
            .lods
            .iter()
            .flatten()
            .find(|l| !l.models.is_empty());
        let lod0_verts: usize = fallback_lod
            .map(|l| {
                l.models
                    .iter()
                    .flat_map(|m| &m.geometries)
                    .map(|g| g.vertices.count())
                    .sum()
            })
            .unwrap_or(0);

        for (li, base_lod_opt) in frag.drawable.lods.iter_mut().enumerate() {
            let Some(base_lod) = base_lod_opt else { continue };
            let src_lod = if li == 0 {
                mod_frag
                    .drawable
                    .lods
                    .first()
                    .and_then(|l| l.as_ref())
                    .filter(|l| !l.models.is_empty())
                    .or(fallback_lod)
            } else {
                mod_frag
                    .drawable
                    .lods
                    .get(li)
                    .and_then(|l| l.as_ref())
                    .filter(|l| {
                        !l.models.is_empty() && {
                            let v: usize = l
                                .models
                                .iter()
                                .flat_map(|m| &m.geometries)
                                .map(|g| g.vertices.count())
                                .sum();
                            v > 0 && (lod0_verts == 0 || v * 2 <= lod0_verts)
                        }
                    })
            };
            let Some(src_lod) = src_lod else { continue };

            let mut attached_geos = Vec::new();
            for mod_model in &src_lod.models {
                if mod_model.geometries.is_empty() {
                    continue;
                }
                let local_to_root = if !mod_model.skinned {
                    mod_worlds
                        .get(mod_model.bone_index as usize)
                        .copied()
                        .unwrap_or_else(identity4)
                } else {
                    identity4()
                };
                let xform = matmul4(&target_world, &local_to_root);
                let fallback_idx = if !mod_model.skinned {
                    resolve_mod_bone(mod_model.bone_index, mod_bones, base_bones, target_idx as i64)
                } else {
                    target_idx as i64
                };
                attached_geos.extend(mod_model.geometries.iter().cloned().map(|g| {
                    prepare_mod_geometry(
                        g,
                        &shader_remap,
                        mod_bones,
                        base_bones,
                        fallback_idx,
                        mod_model.skinned,
                        &xform,
                    )
                }));
            }
            if !attached_geos.is_empty() {
                if let Some(target_model) = base_lod.models.iter_mut().find(|m| m.skinned) {
                    target_model.geometries.extend(attached_geos);
                } else {
                    base_lod.models.push(Model {
                        geometries: attached_geos,
                        bone_index: 0,
                        skinned: true,
                        render_mask: 0xFF,
                        extras: Default::default(),
                    });
                }
            }
        }

        report.add(
            "info",
            "mods",
            format!(
                "Attached {} to bone '{}'",
                mod_path.file_name().unwrap_or_default().to_string_lossy(),
                base_bones
                    .get(target_idx)
                    .map(|b| b.name.as_str())
                    .unwrap_or(&att.bone)
            ),
        );
    }

    if !records.is_empty() {
        frag.drawable
            .extras
            .set("mod_shader_records", Value::List(records));
    }

    bind_mod_front_lamps(frag);

    Ok(())
}

fn bind_mod_front_lamps(frag: &mut Fragment) {
    const FRONT_LAMPS: [(i128, &str); 6] = [
        (1, "headlight_l"),
        (2, "headlight_r"),
        (5, "indicator_lf"),
        (6, "indicator_rf"),
        (14, "headlight_hi_l"),
        (15, "headlight_hi_r"),
    ];
    let d = &mut frag.drawable;
    let Some(bones) = d.skeleton.as_ref().map(|s| s.bones.clone()) else {
        return;
    };
    let targets: Vec<(i128, usize)> = FRONT_LAMPS
        .iter()
        .filter_map(|&(id, name)| {
            bones
                .iter()
                .position(|b| b.name.eq_ignore_ascii_case(name))
                .map(|idx| (id, idx))
        })
        .collect();
    if targets.is_empty() {
        return;
    }
    for g in d
        .lods
        .iter_mut()
        .flatten()
        .flat_map(|l| &mut l.models)
        .flat_map(|m| &mut m.geometries)
    {
        if d.shaders
            .get(g.shader_index as usize)
            .and_then(|s| s.name.as_deref())
            != Some("vehicle_lightsemissive")
        {
            continue;
        }
        let alphas: Vec<i128> = {
            let Some(colors) = g.vertices.colors.first().and_then(|c| c.as_ref()) else {
                continue;
            };
            if colors.shape.get(1) != Some(&4) {
                continue;
            }
            (0..g.vertices.count())
                .map(|i| colors.get_int(4 * i + 3))
                .collect()
        };
        for &(lamp_id, joint) in &targets {
            let mut marked = vec![false; g.indices.size() / 3];
            let mut any = false;
            for (t, flag) in marked.iter_mut().enumerate() {
                let a = g.indices.get_int(3 * t) as usize;
                let b = g.indices.get_int(3 * t + 1) as usize;
                let c = g.indices.get_int(3 * t + 2) as usize;
                if alphas[a] == lamp_id && alphas[b] == lamp_id && alphas[c] == lamp_id {
                    *flag = true;
                    any = true;
                }
            }
            if any {
                super::lamps::attach(g, &marked, joint);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Geometry, Lod, Skeleton};

    fn plan() -> crate::convert::popup::Pods {
        use crate::convert::popup::{Hinge,Pods};
        Pods {bone:"misc_a".into(), hinges:[-0.35,0.35].map(|x|Hinge {
            origin:[x,2.,0.1],axis:[1.,0.,0.],pivot:[x,1.9,0.2],radians:0.7,slide:0.,
        }),reflectors:crate::convert::popup::Reflectors::Chrome(1),beams:[[-0.45,2.,0.2],[0.45,2.,0.2]]}
    }

    fn corvette_fixture() -> Fragment {
        let bone = |name: &str, parent| Bone {
            name: name.into(), parent,
            rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
            translation: NdArray::from_f32(vec![3], &[0.; 3]),
            scale: NdArray::from_f32(vec![3], &[1.; 3]),
            ..Default::default()
        };
        let mut frag = Fragment::default();
        frag.drawable.skeleton = Some(Skeleton {
            bones: vec![bone("chassis", -1), bone("misc_a", 0)],
            ..Default::default()
        });
        let mut geo = Geometry::default();
        geo.bone_palette = Some(vec![0, 1]);
        geo.vertices.positions = NdArray::from_f32(vec![9, 3], &[
            -0.45, 2., 0.1, -0.4, 2., 0.1, -0.45, 2., 0.2,
             0.25, 2., 0.1,  0.3, 2., 0.1,  0.25, 2., 0.2,
             0.3, 2., 0.1,  0.4, 2., 0.1,  0.3, 2., 0.2,
        ]);
        let mut ids = [0; 36];
        ids[..24].fill(1);
        geo.vertices.blend_indices = Some(NdArray::from_u8(vec![9,4], &ids));
        geo.vertices.blend_weights = Some(NdArray::from_u8(vec![9,4], &[255,0,0,0].repeat(9)));
        geo.indices = NdArray::from_u16(vec![3,3], &[0,1,2,3,4,5,6,7,8]);
        frag.drawable.lods.push(Some(Lod {
            models: vec![Model { geometries: vec![geo], skinned: true, ..Default::default() }],
            ..Default::default()
        }));
        frag
    }

    #[test]
    fn corvette_splits_the_pods_without_moving_other_faces() {
        let mut frag = corvette_fixture();
        split_pods(&mut frag, &plan(), None).unwrap();
        let g = &frag.drawable.lods[0].as_ref().unwrap().models[0].geometries[0];
        assert_eq!(dominant_bones(g).unwrap(), [2,2,2,3,3,3,0,0,0]);
    }

    #[test]
    fn corvette_only_lights_the_reflectors_even_with_duplicate_chrome() {
        let mut frag = corvette_fixture();
        let mut sampler = crate::value::Dict::new();
        sampler.set("name", "chrome");
        let texture = crate::ir::ShaderParam {
            name: Some("DiffuseSampler".into()), value: Value::Dict(sampler), ..Default::default()
        };
        let chrome = Shader { name: Some("vehicle_mesh".into()), params: vec![texture], ..Default::default() };
        frag.drawable.shaders = vec![chrome.clone(), chrome];
        frag.drawable.lods[0].as_mut().unwrap().models[0].geometries[0].shader_index = 1;
        for name in ["headlight_l", "headlight_r"] {
            super::super::signals::add_joint(&mut frag.drawable, name, 0, &[[0., 2., 0.2]]).unwrap();
        }
        let high = crate::skeleton::derive::HighBeams {points:[[-0.25,2.,0.2],[0.25,2.,0.2]],..Default::default()};
        split_pods(&mut frag, &plan(), Some(&high)).unwrap();
        let geometries = &frag.drawable.lods[0].as_ref().unwrap().models[0].geometries;
        assert_eq!(geometries.len(), 3);
        assert_eq!(geometries[0].shader_index, 1);
        assert_eq!(dominant_bones(&geometries[0]).unwrap(), [0; 3]);
        let bones = &frag.drawable.skeleton.as_ref().unwrap().bones;
        for (g, beam, parent) in [
            (&geometries[1], "headlight_l_spare_pod", "vw_pod_l"),
            (&geometries[2], "headlight_hi_r_spare_pod", "vw_pod_r"),
        ] {
            assert!(super::super::lamps::is_lamp(&frag.drawable.shaders, g));
            let joint = &bones[dominant_bones(g).unwrap()[0] as usize];
            assert_eq!(joint.name, beam);
            assert_eq!(bones[joint.parent as usize].name, parent);
        }
    }

    #[test]
    fn hides_target_bone_and_its_descendants() {
        let mut frag = Fragment::default();
        frag.drawable.skeleton = Some(Skeleton {
            bones: vec![
                Bone { name: "chassis".into(), parent: -1, tag: 0, ..Default::default() },
                Bone { name: "misc_t".into(), parent: 0, tag: 10, ..Default::default() },
                Bone { name: "misc_t_child".into(), parent: 1, tag: 11, ..Default::default() },
                Bone { name: "boot".into(), parent: 0, tag: 20, ..Default::default() },
            ],
            ..Default::default()
        });
        let mut geo_kept = Geometry::default();
        geo_kept.vertices.positions = NdArray::from_f32(vec![3, 3], &[0.; 9]);
        geo_kept.indices = NdArray::from_u16(vec![1, 3], &[0, 1, 2]);
        frag.drawable.lods.push(Some(Lod {
            models: vec![
                Model {
                    geometries: vec![geo_kept.clone()],
                    bone_index: 1,
                    skinned: false,
                    ..Default::default()
                },
                Model {
                    geometries: vec![geo_kept.clone()],
                    bone_index: 2,
                    skinned: false,
                    ..Default::default()
                },
                Model {
                    geometries: vec![geo_kept],
                    bone_index: 3,
                    skinned: false,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }));
        let turn_off = BTreeSet::from(["misc_t".to_string()]);
        assert_eq!(hide_bones(&mut frag, &turn_off), 2);
        let remaining = &frag.drawable.lods[0].as_ref().unwrap().models;
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].bone_index, 3);
    }

    #[test]
    fn prepares_mod_geometry_at_target_bone_transform() {
        let mut geo = Geometry::default();
        geo.shader_index = 2;
        geo.vertices.positions = NdArray::from_f32(vec![1, 3], &[1.0, 2.0, 3.0]);
        geo.vertices.normals = Some(NdArray::from_f32(vec![1, 3], &[0.0, 1.0, 0.0]));
        let mut xform = identity4();
        xform[0][3] = 10.0;
        xform[1][3] = -5.0;
        xform[2][3] = 2.0;

        let out = prepare_mod_geometry(geo, &[0, 0, 6], &[], &[], 7, false, &xform);
        assert_eq!(out.shader_index, 6);
        assert_eq!(out.bone_palette, Some(vec![7]));
        assert_eq!(out.vertices.positions.to_f32(), vec![11.0, -3.0, 5.0]);
        assert_eq!(out.vertices.blend_weights.as_ref().unwrap().get_int(0), 255);
    }
}
