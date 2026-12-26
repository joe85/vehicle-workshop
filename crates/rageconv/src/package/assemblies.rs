//! Split reusable GTA V wheel meshes and transfer a native wheel rig.
use super::{rim_paint::RimPaint, *};
use rageconv::{
    geometry::vertexblock as vb,
    gta6::synth::Gta6Synthesizer,
    ir::*,
    materials::shadergroup as sg,
    value::{Dict, NdArray, Value as V},
};
/// Index of the tyre in `Split::parts` and in the rim/tyre template pairs.
const TYRE: usize = 1;
/// Per-part `rvr-wheels.txt` key: link the native template's drawable instead of the generated one.
pub(super) const REFERENCE_DRAWABLE: &str = "use_reference_drawable";
/// A wheel part whose outer radius is at least this share of the wheel's is tyre (it reaches the
/// tread). Low-profile rims can reach 94% of the tyre radius with their lip, so this must stay above that.
const TREAD_SHARE: f32 = 0.97;
/// A rim that reaches further out than this share of the wheel's radius leaves no tyre around it.
const RIM_LIMIT: f32 = 0.96;
/// Tyres stay outside this share of the wheel's radius. Whatever reaches further in is rim or hub.
pub(super) const HUB_SHARE: f32 = 0.4;
/// A tyre whose tread pieces all stay above this share of the wheel's radius has its sidewall in another piece.
const TREAD_ONLY_SHARE: f32 = 0.9;
/// Largest difference in metres between the radii of wheels that count as the same model.
const SAME_WHEEL: f32 = 0.01;
/// Largest |UV| the wheel vertex format stores (signed 16-bit, 1/8192 units).
const UV_LIMIT: f64 = i16::MAX as f64 / 8192.;
/// Shared GTA V sidewall texture. Sources do not ship it, and the native tyre is drawn anyway.
const SHARED_SIDEWALL: &str = "vehicle_generic_tyrewallblack";
/// Shared GTA V specular map that some rims use as their colour. It is nearly white, so white stands in for it.
pub(super) const SHARED_SPECULAR: &str = "vehicle_generic_smallspecmap";
/// Base-game textures that some sources reference without shipping, as solid colours.
const SOLID_TEXTURES: [(&str, [u8; 3]); 4] = [
    ("black", [0, 0, 0]),
    ("white", [255, 255, 255]),
    ("grey", [128, 128, 128]),
    ("gray", [128, 128, 128]),
];
/// Slots of the finish maps: metallic, roughness and brightness of the paint.
pub(super) const FINISH_SLOTS: &[i64] = &[3, 18];
/// The game's own neutral textures for this shader family (slots, key, name hash), as used on converted
/// body panels: plain surface detail, native panel finish and flat normal.
const NEUTRAL_TEXTURES: [(&[i64], u64, i64); 3] = [
    (&[0, 8], 0x791610a0630895eb, 0xf557773d),
    (FINISH_SLOTS, 0xc519947bda597c29, 0xf16081fc),
    (&[13, 23], 0xad54f974b44dd962, 0x89ae2dd8),
];
/// Share of the wheel's width up to which the rim still counts as visible behind the tyre's bead.
/// It leaves room for a lip that sits slightly deeper than the bead.
const LIP_DEPTH: f32 = 0.05;
struct Split {
    parts: [Vec<Geometry>; 2],
    radius: f32,
    outer: f32,
}
fn radial(g: &Geometry) -> Vec<f32> {
    g.vertices
        .positions
        .as_f64_vec()
        .chunks_exact(3)
        .map(|p| ((p[1] as f32).powi(2) + (p[2] as f32).powi(2)).sqrt())
        .collect()
}
fn split(l: &Lod) -> Result<Split> {
    let parts: Vec<_> = l
        .models
        .iter()
        .flat_map(|m| &m.geometries)
        .map(|g| (g, radial(g)))
        .collect();
    let spans: Vec<_> = parts
        .iter()
        .map(|(_, r)| {
            r.iter().fold((f32::INFINITY, 0f32), |(min, max), &x| {
                (min.min(x), max.max(x))
            })
        })
        .collect();
    let outer = spans.iter().map(|s| s.1).fold(0., f32::max);
    let tyre = tyre_parts(&spans, outer);
    let radius = spans
        .iter()
        .zip(&tyre)
        .filter(|&(_, &tyre)| !tyre)
        .map(|(s, _)| s.1)
        .fold(0., f32::max);
    if !(radius > HUB_SHARE * outer && radius < RIM_LIMIT * outer) {
        return Err("No separate rim".into());
    }
    let mut out = Split {
        parts: Default::default(),
        radius,
        outer,
    };
    let mut hubs = [Vec::new(), Vec::new()];
    for ((g, r), tyre) in parts.into_iter().zip(tyre) {
        if tyre && r.iter().any(|&x| x < HUB_SHARE * outer) {
            let cut = radius + 0.003 * outer;
            let mut mask = vec![];
            for tri in g.indices.as_f64_vec().chunks_exact(3) {
                let mut hits = 0;
                let mut sum = 0.0;
                for &v in tri {
                    let rad = *r.get(v as usize).ok_or("Bad wheel triangle")?;
                    hits += (rad < cut) as usize;
                    sum += rad;
                }
                // FIX: the Impala rim and lip share one material, so mixed triangles are split by centroid.
                let inside = if hits == 3 {
                    true
                } else if hits == 0 {
                    false
                } else {
                    (sum / 3.0) < cut
                };
                mask.push(inside)
            }
            if !mask.contains(&true) || !mask.contains(&false) {
                return Err("Fused wheel".into());
            }
            for items in &mut hubs {
                items.push(rageconv::gta6::lamp_lenses::_subset(g, &mask));
                mask.iter_mut().for_each(|x| *x = !*x);
            }
        } else {
            out.parts[tyre as usize].push(g.clone())
        }
    }
    for (items, extra) in out.parts.iter_mut().zip(hubs) {
        items.extend(extra)
    }
    // The tyre bead meets the visible lip. Some rims have a wider barrel hidden inside the tyre.
    let lip = lip_radius(&out.parts);
    if lip > HUB_SHARE * outer {
        out.radius = lip.min(radius);
    }
    Ok(out)
}
/// Which pieces of a wheel belong to its tyre, from the [smallest, largest] radius of each piece: those that reach
/// the tread, and a separate sidewall that ends at a tread-only piece.
pub(super) fn tyre_parts(spans: &[(f32, f32)], outer: f32) -> Vec<bool> {
    let mut tyre: Vec<_> = spans
        .iter()
        .map(|&(_, max)| max >= TREAD_SHARE * outer)
        .collect();
    let tread = spans
        .iter()
        .zip(&tyre)
        .filter(|&(_, &t)| t)
        .map(|(s, _)| s.0)
        .fold(f32::INFINITY, f32::min);
    if tread > TREAD_ONLY_SHARE * outer {
        for (t, &(min, max)) in tyre.iter_mut().zip(spans) {
            *t |= max >= tread && min > HUB_SHARE * outer;
        }
    }
    tyre
}
/// Largest radius of the rim that shows from outside (-X on the left wheel). Whatever lies deeper than the tyre's
/// bead is hidden by the sidewall.
fn lip_radius(parts: &[Vec<Geometry>; 2]) -> f32 {
    let points = |k: usize| -> Vec<(f32, f32)> {
        parts[k]
            .iter()
            .flat_map(|g| {
                let xyz = g.vertices.positions.as_f64_vec();
                let xs = xyz.into_iter().step_by(3).map(|x| x as f32);
                xs.zip(radial(g)).collect::<Vec<_>>()
            })
            .collect()
    };
    let (rim, tyre) = (points(0), points(TYRE));
    let (lo, hi) = rim
        .iter()
        .chain(&tyre)
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &(x, _)| {
            (lo.min(x), hi.max(x))
        });
    // The bead is the smallest radius in the outer half of the tyre.
    let bead = tyre
        .iter()
        .filter(|&&(x, _)| x < (lo + hi) / 2.)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(lo, |&(x, _)| x);
    let visible = bead + LIP_DEPTH * (hi - lo);
    rim.iter()
        .filter(|&&(x, _)| x <= visible)
        .fold(0., |m, &(_, r)| m.max(r))
}
/// Repeat an array's most common row `n` times.
pub(super) fn most_common_row(a: &NdArray, n: usize) -> NdArray {
    let stride = a.data.len() / a.len();
    let mut counts = BTreeMap::new();
    for row in a.data.chunks_exact(stride) {
        *counts.entry(row).or_insert(0usize) += 1;
    }
    let mut out = a.clone();
    if let Some((row, _)) = counts.into_iter().max_by_key(|&(_, c)| c) {
        out.data = row.repeat(n);
        out.shape[0] = n;
    }
    out
}
fn parts(f: &Fragment) -> Result<Vec<Split>> {
    let bones = &f.drawable.skeleton.as_ref().ok_or("No wheel rig")?.bones;
    if !["wheel_lf", "wheel_rf", "wheel_lr", "wheel_rr"]
        .iter()
        .all(|k| bones.iter().any(|b| b.name.eq_ignore_ascii_case(k)))
    {
        return Err("Missing wheel pairs".into());
    }
    let mut found = vec![];
    for c in &f.children {
        let Some(draw) = &c.drawable else { continue };
        let Some(b) = bones.iter().find(|b| b.tag == c.bone_tag) else {
            continue;
        };
        let key = b.name.to_lowercase();
        if !key.starts_with("wheel_l") {
            continue;
        }
        let lods: Vec<_> = draw
            .lods
            .iter()
            .flatten()
            .filter(|l| !l.models.is_empty())
            .collect();
        let Some(l) = lods.first() else { continue };
        if l.models.iter().flat_map(|m| &m.geometries).any(|g| {
            f.drawable
                .shaders
                .get(g.shader_index as usize)
                .and_then(|s| s.name.as_deref())
                .is_some_and(|s| s.starts_with("vehicle_tire"))
        }) {
            found.push((
                key,
                lods.into_iter().map(split).collect::<Result<Vec<_>>>()?,
            ));
        }
    }
    // One model serves all four wheels. Some sources repeat it on the rear axle or on the right.
    found.sort_by_key(|(key, _)| key != "wheel_lf");
    let mut found = found.into_iter().map(|(_, lods)| lods);
    let front = found.next().ok_or("No reusable wheel")?;
    let same = |a: f32, b: f32| (a - b).abs() <= SAME_WHEEL;
    if !found
        .all(|rear| same(rear[0].radius, front[0].radius) && same(rear[0].outer, front[0].outer))
    {
        return Err("Front and rear wheels differ".into());
    }
    Ok(front)
}
fn wheel_lods(f: &Fragment, bone: &str) -> Result<Vec<Split>> {
    let bones = &f.drawable.skeleton.as_ref().ok_or("No wheel rig")?.bones;
    for c in &f.children {
        let Some(draw) = &c.drawable else { continue };
        let Some(b) = bones.iter().find(|b| b.tag == c.bone_tag) else {
            continue;
        };
        if !b.name.eq_ignore_ascii_case(bone) {
            continue;
        }
        let lods: Vec<_> = draw
            .lods
            .iter()
            .flatten()
            .filter(|l| !l.models.is_empty())
            .collect();
        let Some(l) = lods.first() else { continue };
        if l.models.iter().flat_map(|m| &m.geometries).any(|g| {
            f.drawable
                .shaders
                .get(g.shader_index as usize)
                .and_then(|s| s.name.as_deref())
                .is_some_and(|s| s.starts_with("vehicle_tire"))
        }) {
            return lods.into_iter().map(split).collect();
        }
    }
    Err("No reusable wheel".into())
}
pub(super) struct Reference {
    pub sk: Skeleton,
    pub sh: Shader,
    pub mesh: VertexData,
    pub formats: V,
}
pub(super) fn reference(vi: &Path, stem: &str, k: usize) -> Result<Reference> {
    let bytes = fs::read(vi.join(format!("wheels/hash_{:016x}.zdr", h(&format!("{stem}_hi")))))?;
    let (cpu, gpu) = bytes.split_at([0x26e0, 0x26d0][k]);
    let ptr = |o| (q(cpu, o) - 0x50000000) as usize;
    let sk = ptr(24);
    let bones = ptr(sk + 40);
    if u16at(cpu, sk + 108) != 15 {
        return Err("Unexpected wheel rig".into());
    }
    let mut rig = Skeleton::default();
    rig.extras
        .set("signature1", V::Int(u(cpu, sk + 100) as i128));
    for i in 0..15 {
        let a = bones + 80 * i;
        let b = &cpu[ptr(a + 48)..];
        let name =
            String::from_utf8(b[..b.iter().position(|&x| x == 0).ok_or("Bone name")?].to_vec())?;
        let vec = |o: usize, n: usize| {
            NdArray::from_f32(
                vec![n],
                &(0..n)
                    .map(|i| f32::from_bits(u(cpu, a + o + i * 4)))
                    .collect::<Vec<_>>(),
            )
        };
        let start = ptr(sk + 48) + i * 64;
        let bind = NdArray::from_f32(
            vec![4, 4],
            &(0..16)
                .map(|idx| f32::from_bits(u(cpu, start + 4 * (idx % 4 * 4 + idx / 4))))
                .collect::<Vec<_>>(),
        );
        let mut extras = Dict::new();
        extras.set("inverse_lane15", V::Int(u(cpu, start + 60) as i128));
        let mut props = Dict::new();
        props.set("mirror", V::Int(u16at(cpu, a + 76) as i128));
        props.set("attach_hash", V::Int(u(cpu, a + 44) as i128));
        extras.set("gta6", V::Dict(props));
        rig.bones.push(Bone {
            name,
            extras,
            inverse_bind: Some(bind),
            rotation: vec(0, 4),
            translation: vec(16, 3),
            scale: vec(32, 3),
            flags: u(cpu, a + 64) as i64,
            parent: u16at(cpu, a + 70) as i16 as i64,
            tag: u16at(cpu, a + 74) as i64,
            ..Default::default()
        });
    }
    let group = sg::parse_shader_group(&sg::Space::new(cpu, gpu), q(cpu, 16), "gta6")?;
    let s = &group.shaders[0];
    let mut sh = Shader {
        name_hash: s.name_hash,
        // Every native wheel material sets the flag bit; without it the wheels are not drawn.
        draw_bucket: s.encoded_draw_bucket(),
        ..Default::default()
    };
    sh.extras
        .set("texture_count", V::Int(s.descriptor.n_textures as i128));
    sh.extras
        .set("cbuffer_count", V::Int(s.descriptor.n_buffers as i128));
    sh.extras.set(
        "descriptor_version",
        V::Int(u16at(&s.descriptor.raw, 6) as i128),
    );
    for p in &s.descriptor.params {
        let i = p.index();
        let mut param = ShaderParam {
            name_hash: p.hash as i64,
            kind: p.kind_name().to_string(),
            slot: Some(i as i64),
            ..Default::default()
        };
        param.extras.set("word", V::Int(p.w as i128));
        if p.kind() == 3 {
            let buf = &s.buffers[i][p.offset()..p.offset() + p.size()];
            param.value = V::List(
                words(buf)
                    .into_iter()
                    .map(|w| V::Float(f32::from_bits(w) as f64))
                    .collect(),
            )
        } else if p.kind() == 0 {
            if let Some(tex) = &s.textures[i] {
                param.value = texref(tex.key64, tex.name_hash.map(|v| v as i64))
            }
        } else {
            return Err("Unsupported wheel parameter".into());
        }
        sh.params.push(param)
    }
    let model = ptr(ptr(ptr(0x50)));
    let geo = ptr(ptr(model + 8));
    let vb = ptr(geo + 8);
    let start = (q(cpu, vb + 24) - 0x60000000) as usize;
    let dec = ptr(vb + 64);
    let block = vb::parse(
        &gpu[start..start + u(cpu, vb + 8) as usize * 4],
        Some(&cpu[dec..dec + 320]),
    )?;
    let mut fmt = Dict::new();
    for (slot, (f, _, _)) in &block.slots.0 {
        fmt.set(V::Int(*slot as i128), V::Int(*f as i128))
    }
    Ok(Reference {
        mesh: vb::to_vertexdata(&block)?,
        formats: V::Dict(fmt),
        sk: rig,
        sh,
    })
}
fn texref(key: Option<u64>, hash: Option<i64>) -> V {
    let mut r = Dict::new();
    if let Some(x) = key {
        r.set("key64", V::Int(x as i128))
    }
    if let Some(x) = hash {
        r.set("name_hash", V::Int(x as i128))
    }
    V::Dict(r)
}
/// Metres per mesh unit along the axle (x) and across the wheel (y and z).
///
/// The game draws a wheel part at twice the axle's tyre width along the axle, and at its radius over half the
/// part's height across it. So a native rim is 1 across whatever its radius, and x is in units of 2 x width: a rim
/// as wide as its tyre spans +-0.25. Both units used to be 2 x radius, which only agrees with that where the
/// tyre is about as wide as the rim's radius. A large rim on a narrow tyre came out too narrow and sank in.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Units {
    along: f32,
    across: f32,
}
impl Units {
    /// `width` is the full tyre width of the axle that the game scales the part by.
    fn new(radius: f32, width: Option<f64>) -> Self {
        let across = 2. * radius;
        Self {
            along: width.map_or(across, |w| 2. * w as f32),
            across,
        }
    }
}
/// Full width of the rim on the front and rear axle of the source, in metres.
fn rim_widths(f: &Fragment) -> Option<[f32; 2]> {
    let bones = &f.drawable.skeleton.as_ref()?.bones;
    let width = |bone: &str| {
        let c = f.children.iter().find(|c| {
            c.drawable.is_some()
                && bones
                    .iter()
                    .any(|b| b.tag == c.bone_tag && b.name.eq_ignore_ascii_case(bone))
        })?;
        let lods = &c.drawable.as_ref()?.lods;
        let first = lods.iter().flatten().find(|l| !l.models.is_empty())?;
        let (lo, hi) = split(first).ok()?.parts[0]
            .iter()
            .flat_map(|g| g.vertices.positions.as_f64_vec().into_iter().step_by(3))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                (lo.min(x), hi.max(x))
            });
        (hi > lo).then_some((hi - lo) as f32)
    };
    let front = width("wheel_lf")?;
    // Without a wheel of its own the rear axle repeats the front one.
    Some([front, width("wheel_lr").unwrap_or(front)])
}
/// The streams of a wheel part that don't come from a native one: `p` as positions, the source's UVs in every
/// set, normals and tangents.
pub(super) fn prepare(g: &Geometry, p: Vec<f32>) -> Result<VertexData> {
    let mut v = g.vertices.clone();
    let n = v.count();
    let uv = fit_uv_range(v.uvs.first().and_then(Option::as_ref).ok_or("Wheel UVs")?);
    v.uvs = vec![Some(uv.clone()); 4];
    v.positions = NdArray::from_f32(vec![n, 3], &p);
    let normals = v.normals.as_ref().ok_or("Wheel normals")?;
    let tan = v.tangents.get_or_insert_with(|| {
        rageconv::convert::tangents::derive_tangents(&v.positions, normals, &uv, &g.indices).0
    });
    let mut extra = tan.to_f32();
    for row in extra.chunks_exact_mut(4) {
        row[3] = if row[3] < 0. { 3. } else { 0. }
    }
    v.extra_tangents.0 = vec![("slot11".into(), NdArray::from_f32(vec![n, 4], &extra))];
    v.extra_streams.0.clear();
    Ok(v)
}
fn vertices(g: &Geometry, units: Units, refs: &Reference, rim: bool) -> Result<VertexData> {
    let p: Vec<_> = g
        .vertices
        .positions
        .as_f64_vec()
        .iter()
        .enumerate()
        .map(|(i, &x)| x as f32 / if i % 3 == 0 { units.along } else { units.across })
        .collect();
    let mut v = prepare(g, p.clone())?;
    let n = v.count();
    let mesh = &refs.mesh;
    let points = mesh.positions.to_f32();
    let nearest: Vec<_> = p
        .chunks_exact(3)
        .map(|x| {
            let mut best = f32::INFINITY;
            let mut index = 0;
            for (i, y) in points.chunks_exact(3).enumerate() {
                let norm = y[0] * y[0] + y[1] * y[1] + y[2] * y[2];
                let dist = norm - 2. * x[2].mul_add(y[2], x[1].mul_add(y[1], x[0] * y[0]));
                if dist < best {
                    index = i;
                    best = dist
                }
            }
            index
        })
        .collect();
    let gather = |item: &Option<NdArray>| {
        item.as_ref().map(|a| {
            let mut out = a.clone();
            out.data.clear();
            out.shape[0] = n;
            let stride = a.data.len() / a.len();
            for &i in &nearest {
                out.data
                    .extend_from_slice(&a.data[i * stride..(i + 1) * stride])
            }
            out
        })
    };
    v.blend_indices = gather(&mesh.blend_indices);
    v.blend_weights = gather(&mesh.blend_weights);
    // Rim colours are wear and dirt masks painted for the native rim's own shape. Taken from the nearest native
    // vertex they jump between neighbours and show as blotches, so use the native rim's usual value throughout.
    v.colors = if rim {
        mesh.colors
            .iter()
            .map(|c| c.as_ref().map(|a| most_common_row(a, n)))
            .collect()
    } else {
        mesh.colors.iter().map(gather).collect()
    };
    Ok(v)
}
pub(super) fn bind_texture(shader: &mut Shader, slots: &[i64], key: Option<u64>, hash: Option<i64>) {
    for target in &mut shader.params {
        if target.kind == "texture" && target.slot.is_some_and(|slot| slots.contains(&slot)) {
            target.value = texref(key, hash);
        }
    }
}
/// A native wheel material without the native wheel's own maps, which would print its spokes on the car's rim.
pub(super) fn neutral(reference: &Shader) -> Shader {
    let mut sh = reference.clone();
    for (slots, key, hash) in NEUTRAL_TEXTURES {
        bind_texture(&mut sh, slots, Some(key), Some(hash));
    }
    sh
}
fn shader(
    model: &str,
    src: &Shader,
    reference: &Shader,
    textures: &BTreeMap<String, Texture>,
    used: &mut BTreeMap<String, Texture>,
) -> Result<Shader> {
    let mut sh = neutral(reference);
    let paint = RimPaint::of(src);
    for p in &src.params {
        if p.kind != "texture" {
            continue;
        }
        let (Some(param), Some(name)) = (
            p.name.as_deref(),
            p.value
                .get("name")
                .and_then(V::as_str)
                .map(str::to_lowercase),
        ) else {
            continue;
        };
        let texture = textures.get(&name);
        if matches!(param, "DiffuseSampler" | "DiffuseTex") {
            let shared = name == SHARED_SPECULAR;
            // The shared map is plain white under wheel paint, so the neutral finish stays.
            if shared && paint == RimPaint::Wheel {
                continue;
            }
            let stand_in = shared.then(|| textures.get("white")).flatten();
            if let Some(colour) = texture.or(stand_in) {
                let map = paint.finish_map(model, colour)?;
                bind_texture(&mut sh, FINISH_SLOTS, map.key64, map.name_hash);
                used.insert(map.name.clone().unwrap_or_default(), map);
            }
        // Without the texture (a GTA V shared one that the car doesn't ship) the neutral one stays.
        } else if let (Some(slots), Some(t)) = (texture_slots(param), texture) {
            bind_texture(&mut sh, slots, t.key64, t.name_hash);
            used.entry(name).or_insert_with(|| t.clone());
        }
    }
    // FIX: Hellaphant wheel pieces use default.sps with no colour map. Keep the neutral finish.
    Ok(sh)
}
fn generate(
    vi: &Path,
    source: &Path,
    name: &str,
    paths: &[PathBuf],
    axles: Option<wheels::Axles>,
) -> Result<(BTreeMap<String, Vec<u8>>, Value)> {
    let base = name.strip_suffix("_gta5").unwrap();
    let path = source.join(format!("{base}.yft"));
    let hi = source.join(format!("{base}_hi.yft"));
    let f = rageconv::gta5::read_yft(if hi.is_file() { &hi } else { &path })?.fragment;
    let other = if hi.is_file() && path.is_file() {
        Some(rageconv::gta5::read_yft(path)?.fragment)
    } else {
        None
    };
    let low = other.as_ref().unwrap_or(&f);
    let mut textures: BTreeMap<_, _> =
        rageconv::textures::embedded::prepare_textures(paths, Some(name), None)?
            .into_iter()
            .filter_map(|t| Some((t.name.as_ref()?.to_lowercase(), t)))
            .collect();
    add_solids(name, &mut textures);
    // FIX: putting the source tyre inside the rim draws the rear face backwards. Keep the rim-only mesh and draw the source tyre as its own part.
    println!("workshop:Keeping split wheels (rim-only rear face)");
    let mut axles_split = vec![("", wheel_lods(&f, "wheel_lf")?, wheel_lods(low, "wheel_lf")?)];
    match (wheel_lods(&f, "wheel_lr"), wheel_lods(low, "wheel_lr")) {
        (Ok(high_rear), Ok(low_rear)) => axles_split.push(("_rear", high_rear, low_rear)),
        (Err(_), Err(_)) => {}
        (high_rear, low_rear) => {
            return Err(format!(
                "Rear wheel split failed ({}; {})",
                high_rear.err().map(|e| e.to_string()).unwrap_or_else(|| "ok".into()),
                low_rear.err().map(|e| e.to_string()).unwrap_or_else(|| "ok".into())
            )
            .into())
        }
    }
    // FIX: the recipes kept the donor's rim, wheel and width steps, so the game resized the car's own wheels.
    // They go, and the game's own 0.75 rim step takes their place.
    let mut report = json!({"resources":{},"hashes":{},"own_wheel_size":true,"rim_step":true});
    // One rim model serves both axles, so it is fitted to the front one. The report shows what that makes of
    // the rear rim, whose axle can be wider.
    let rim_width = if source.join(wheels::NATIVE_RIM_WIDTH).is_file() {
        let axles = axles.ok_or("The rim's own width needs measured axles")?;
        let source = rim_widths(&f).ok_or("No rim width")?;
        let front = axles[0][1];
        report["native_rim_width"] = json!({
            "axle_width": [front, axles[1][1]],
            "source_rim_width": source,
            "drawn_rim_width": axles.map(|[_, w]| f64::from(source[0]) * w / front),
        });
        Some(front)
    } else {
        None
    };
    let mut files = BTreeMap::new();
    for (axle, high, lower) in axles_split {
    let first = &high[0];
    let mut lo = f32::INFINITY;
    let mut hi = f32::NEG_INFINITY;
    for g in &first.parts[1] {
        for x in g.vertices.positions.as_f64_vec().into_iter().step_by(3) {
            lo = lo.min(x as f32);
            hi = hi.max(x as f32)
        }
    }
    // FIX: the truck rim template draws the rear axle backwards. Custom rims use the muscle template.
    let refs = ["rim_muscle_030", "tyre_track_002"];
    // FIX: the game draws wheel width at 2 x tyre width. Dividing by rim radius made the rims and tyres too narrow.
    let width = f64::from(hi - lo) * wheels::width_scale();
    // FIX: the game draws a rim at about 0.75 of the tyre whatever radius is registered, and native tyre bones sit at
    // that proportion. Register it, and let the meshes carry the car's real rim-to-tyre proportion.
    let rim_radius = f64::from(first.outer) * whole_wheel::RIM_SHARE;
    for (k, template) in refs.into_iter().enumerate() {
        let reference = reference(vi, template, k)?;
        let stem = format!("{}_{name}{axle}", ["rim", "tyre"][k]);
        report["resources"][&stem]["reference"] = json!(template);
        let stock_tyre = source.join(wheels::LOW_PROFILE_TYRE).is_file();
        if k == TYRE && stock_tyre {
            report["resources"][&stem][wheels::DRAWABLE] = json!(wheels::LOW_PROFILE_DRAWABLE);
        }
        if k == 0 {
            report["resources"][&stem]["measurements"] =
                json!([rim_radius, first.outer as f64, width]);
            report["resources"][&stem]["source_rim_radius"] = json!(first.radius as f64);
        }
        for (suffix, src, samples) in [
            ("_hi", &f, &high[..1]),
            ("_mid", low, &lower[..lower.len().min(2)]),
            ("", low, &lower[lower.len() - 1..]),
        ] {
            let mut d = Drawable {
                skeleton: Some(reference.sk.clone()),
                ..Default::default()
            };
            // The game divides a rim by its box, so it keeps the native one even where the tyre reaches past it.
            let half = whole_wheel::HALF_BOX;
            d.bbox_min = Some(NdArray::from_f64(vec![3], &half.map(|x| -x)));
            d.bbox_max = Some(NdArray::from_f64(vec![3], &half));
            if k == TYRE {
                d.shaders.push(neutral(&reference.sh));
            }
            let mut used = BTreeMap::new();
            let mut ids = HashMap::new();
            for (idx, sample) in samples.iter().enumerate() {
                let mut model = Model {
                    skinned: true,
                    render_mask: 255,
                    ..Default::default()
                };
                let mut info = Dict::new();
                info.set("skin_flag", V::Int(0x25));
                info.set("unk_16", V::Int(1));
                model.extras.set("gta6", V::Dict(info));
                // FIX: the game centres a tyre part on the joint and moves its bones, so the car's own tyre came off its
                // rim. The rim part draws it, and the tyre part stays in place without anything to see.
                if k == TYRE {
                    whole_wheel::hide_tyre(&mut model, first.outer as f64, &reference)?;
                }
                let rim = sample.parts[0].iter().filter(|_| k != TYRE).map(|g| (g, false));
                let tyre = sample.parts[TYRE]
                    .iter()
                    .filter(|_| k != TYRE && !stock_tyre)
                    .map(|g| (g, true));
                for (g, is_tyre) in rim.chain(tyre) {
                    let id = (g.shader_index, is_tyre);
                    let material = src
                        .drawable
                        .shaders
                        .get(id.0 as usize)
                        .ok_or("Wheel shader index")?;
                    if !ids.contains_key(&id) {
                        ids.insert(id, d.shaders.len() as i64);
                        d.shaders.push(if is_tyre {
                            whole_wheel::tyre_shader(name, &textures, &reference.sh, material, &mut used)?
                        } else {
                            shader(name, material, &reference.sh, &textures, &mut used)?
                        })
                    }
                    let units = Units::new(rim_radius as f32, rim_width.or(Some(width)));
                    let mut v = vertices(g, units, &reference, true)?;
                    let paint = if is_tyre { whole_wheel::PAINT } else { RimPaint::of(material) };
                    paint.apply(&mut v);
                    use rageconv::geometry::encode::{
                        encode_geometry, encode_in_pieces, EncodeOptions,
                    };
                    let fmt = vb::layout_from_value(&reference.formats)?;
                    let whole = Geometry {
                        vertices: v,
                        indices: g.indices.clone(),
                        shader_index: ids[&id],
                        ..Default::default()
                    };
                    let options = EncodeOptions {
                        layout: Some(&fmt),
                        palette_count: Some(15),
                        ..Default::default()
                    };
                    let mut encode =
                        |g: &Geometry| encode_geometry(&g.vertices, &g.indices, &options);
                    for (piece, encoded) in encode_in_pieces(whole, &mut encode, |e| e)? {
                        model.geometries.push(Geometry {
                            encoded: Some(Box::new(encoded)),
                            ..piece
                        });
                    }
                }
                let distance = if suffix == "_hi" {
                    15.
                } else if idx == 0 && samples.len() > 1 {
                    30.
                } else {
                    9998.
                };
                d.lods.push(Some(Lod {
                    models: vec![model],
                    distance,
                    ..Default::default()
                }))
            }
            let mut stats = ConversionReport::default();
            let mut synth = Gta6Synthesizer::new(&mut stats, false)
                .wheel(&d, &format!("{stem}{suffix}.#dr"))?;
            rageconv::textures::embed::embed_textures(
                &mut synth.graph,
                &used.into_values().collect::<Vec<_>>(),
                true,
                None,
                "object",
            )?;
            let out = synth.build("canonical")?;
            let group = sg::parse_shader_group(
                &sg::Space::new(&out.cpu, &out.gpu),
                q(&out.cpu, 16),
                "gta6",
            )?;
            if group.shaders.len() != d.shaders.len() {
                return Err("Wheel shader count changed".into());
            }
            let data = loose(0xb1, out.cpu, &out.gpu);
            let file = format!("{stem}{suffix}.zdr");
            report["hashes"][&file] = json!(digest(&data));
            files.insert(file, data);
        }
    }
    }
    Ok((files, report))
}
pub fn write(
    vi: &Path,
    src: &Path,
    name: &str,
    paths: &[PathBuf],
    folder: &Path,
    axles: Option<wheels::Axles>,
) -> Result<()> {
    let (files, manifest) = match generate(vi, src, name, paths, axles) {
        Ok(pair) => pair,
        Err(e) => {
            println!("workshop:Keeping native wheels ({e})");
            return Ok(());
        }
    };
    for (f, b) in files {
        fs::write(folder.join("addon").join(f), b)?
    }
    fs::write(
        folder.join("rvr-wheels.txt"),
        serde_json::to_vec(&manifest)?,
    )?;
    Ok(())
}

/// Reference wheel texture slots filled by a GTA V texture parameter. The colour texture becomes the finish map
/// instead (see `rim_paint`). The specular map is not used: its channels mean something else in GTA VI.
/// Legacy exports name the parameters `*Sampler`, Enhanced exports `*Tex`.
pub(super) fn texture_slots(param: &str) -> Option<&'static [i64]> {
    Some(match param {
        "BumpSampler" | "BumpTex" => &[13, 23],
        "DirtSampler" | "DirtTex" => &[10],
        _ => return None,
    })
}

/// A 4x4 single-colour sRGB texture in the add-on's texture namespace.
/// Plain base-game textures a car may name without shipping them.
pub(crate) fn add_solids(name: &str, textures: &mut BTreeMap<String, Texture>) {
    for (texture, rgb) in SOLID_TEXTURES {
        textures
            .entry(texture.to_string())
            .or_insert_with(|| solid_texture(name, texture, rgb));
    }
}
pub(super) fn solid_texture(model: &str, texture: &str, [r, g, b]: [u8; 3]) -> Texture {
    const BC1_SRGB: i64 = 72;
    let quantize = |v: u8, max: u16| (u16::from(v) * max + 127) / 255;
    let colour = quantize(r, 31) << 11 | quantize(g, 63) << 5 | quantize(b, 31);
    let mut block = vec![0; 8];
    block[..2].copy_from_slice(&colour.to_le_bytes());
    Texture {
        name: Some(texture.into()),
        width: 4,
        height: 4,
        mip_count: 1,
        dxgi_format: BC1_SRGB,
        depth: 1,
        dimension: 2,
        mips: vec![block],
        key64: Some(h(&rageconv::convert::pipeline::texture_key_name(
            model, texture,
        ))),
        name_hash: Some(i64::from(j(texture))),
        extras: Dict::new(),
    }
}

/// Bring UVs into the range the wheel vertex format stores. A whole-tile shift per axis is lossless with
/// repeating textures; a span too wide for that is wrapped per vertex (only seen on solid-colour hub pieces).
fn fit_uv_range(uv: &NdArray) -> NdArray {
    let mut t = uv.as_f64_vec();
    let fits = |t: &[f64]| t.iter().all(|x| x.abs() <= UV_LIMIT);
    if fits(&t) {
        return uv.clone();
    }
    for axis in 0..2 {
        let (lo, hi) = t
            .iter()
            .skip(axis)
            .step_by(2)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &x| {
                (lo.min(x), hi.max(x))
            });
        if lo >= -UV_LIMIT && hi <= UV_LIMIT {
            continue;
        }
        let shift = ((lo + hi) / 2.).round();
        for x in t.iter_mut().skip(axis).step_by(2) {
            *x -= shift;
        }
    }
    if !fits(&t) {
        t.iter_mut().for_each(|x| *x -= x.floor());
    }
    let n = t.len() / 2;
    NdArray::from_f32(vec![n, 2], &t.iter().map(|&x| x as f32).collect::<Vec<_>>())
}

#[test]
fn uvs_are_shifted_or_wrapped_into_range() {
    let uv = |v: &[f32]| NdArray::from_f32(vec![v.len() / 2, 2], v);
    let inside = uv(&[0.5, -1.0, 3.5, 2.0]);
    assert_eq!(fit_uv_range(&inside).as_f64_vec(), inside.as_f64_vec());
    let shifted = fit_uv_range(&uv(&[10.25, 0.5, 12.75, 0.5])).as_f64_vec();
    assert_eq!(shifted, [-1.75, 0.5, 0.75, 0.5]);
    let wrapped = fit_uv_range(&uv(&[-95.75, 0.25, 95.75, 0.5])).as_f64_vec();
    assert!(wrapped.iter().all(|x| x.abs() <= UV_LIMIT));
    assert_eq!(wrapped, [0.25, 0.25, 0.75, 0.5]);
}

#[test]
fn enhanced_texture_names_fill_the_same_slots() {
    for (legacy, enhanced) in [("BumpSampler", "BumpTex"), ("DirtSampler", "DirtTex")] {
        assert_eq!(texture_slots(legacy), texture_slots(enhanced));
        assert!(texture_slots(legacy).is_some());
    }
    for unused in [
        "DiffuseSampler",
        "SpecSampler",
        "SpecularTex",
        "DiffuseRampTexture",
    ] {
        assert_eq!(texture_slots(unused), None);
    }
}

#[test]
fn most_common_row_fills_every_vertex() {
    let a = NdArray::from_f32(vec![4, 2], &[1., 2., 3., 4., 3., 4., 5., 6.]);
    let out = most_common_row(&a, 3);
    assert_eq!(out.shape, vec![3, 2]);
    assert_eq!(out.as_f64_vec(), [3., 4., 3., 4., 3., 4.]);
}

#[test]
fn a_separate_sidewall_belongs_to_the_tyre() {
    // Rim face, rim lip, sidewall and tread as shares of the wheel's radius.
    assert_eq!(
        tyre_parts(&[(0., 0.77), (0.65, 0.77), (0.76, 0.96), (0.95, 1.)], 1.),
        [false, false, true, true]
    );
    // A low-profile rim whose lip lies inside a tyre that reaches down to its bead.
    assert_eq!(
        tyre_parts(&[(0., 0.94), (0.85, 0.94), (0.8, 1.)], 1.),
        [false, false, true]
    );
    // A rim that touches a tread-only piece keeps its hub.
    assert_eq!(tyre_parts(&[(0., 0.95), (0.94, 1.)], 1.), [false, true]);
}

#[test]
fn rim_is_measured_at_its_visible_lip() {
    let part = |points: &[f32]| {
        let mut g = Geometry::default();
        g.vertices.positions = NdArray::from_f32(vec![points.len() / 3, 3], points);
        g
    };
    let lip = |rim: &[f32], tyre: &[f32]| lip_radius(&[vec![part(rim)], vec![part(tyre)]]);
    let tyre = [-0.16, 0.36, 0., -0.14, 0.29, 0., 0.14, 0.28, 0.];
    // Lip 0.30 at the outer face, with a hidden barrel of 0.34 at the back or right behind the bead.
    for barrel in [0.13, -0.11] {
        let rim = [-0.16, 0.30, 0., -0.13, 0.2, 0., barrel, 0.34, 0.];
        assert!((lip(&rim, &tyre) - 0.30).abs() < 1e-6);
    }
    // A lip that sits deep inside a tall tyre, right at its bead.
    let deep = [-0.16, 0.36, 0., -0.06, 0.29, 0., 0.14, 0.29, 0.];
    assert!((lip(&[-0.05, 0.30, 0., 0.13, 0.34, 0.], &deep) - 0.30).abs() < 1e-6);
}

#[test]
fn a_rim_shows_its_colour_in_the_finish_map_and_keeps_its_bumps() -> Result<()> {
    const OWN_COLOUR: [f32; 4] = [2., 5., 5., 0.];
    const PAINTED: [f32; 4] = [2., 4., 4., 0.];
    let param = |name: &str, slot: Option<i64>, texture: &str| ShaderParam {
        name: Some(name.into()),
        kind: "texture".into(),
        slot,
        value: {
            let mut value = Dict::new();
            value.set("name", V::Str(texture.into()));
            V::Dict(value)
        },
        ..Default::default()
    };
    let textures: BTreeMap<_, _> = ["rim", "rim_n", "rim_s", "white"]
        .map(|n| (n.to_string(), solid_texture("car", n, [128; 3])))
        .into();
    let [detail, neutral, flat] = NEUTRAL_TEXTURES.map(|(_, key, _)| key);
    let reference = Shader {
        params: [0, 3, 13].map(|slot| param("", Some(slot), "")).into(),
        ..Default::default()
    };
    // (paint flag, diffuse, bump, expected finish and bump keys)
    let cases = [
        (
            OWN_COLOUR,
            "Rim",
            "Rim_n",
            h("car/rim_chrome"),
            h("car/rim_n"),
        ),
        (OWN_COLOUR, "Rim", "not_shipped", h("car/rim_chrome"), flat),
        (
            OWN_COLOUR,
            SHARED_SPECULAR,
            "Rim_n",
            h("car/white_chrome"),
            h("car/rim_n"),
        ),
        (PAINTED, "Rim", "Rim_n", h("car/rim_wheel"), h("car/rim_n")),
        (PAINTED, SHARED_SPECULAR, "Rim_n", neutral, h("car/rim_n")),
    ];
    for (paint, diffuse, bump, finish, normal) in cases {
        let source = |diffuse| Shader {
            params: vec![
                param("SpecSampler", None, "Rim_s"),
                param("BumpSampler", None, bump),
                param("DiffuseSampler", None, diffuse),
                ShaderParam {
                    name: Some("matDiffuseColor".into()),
                    value: V::Nd(NdArray::from_f32(vec![4], &paint)),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut used = BTreeMap::new();
        let rim = shader("car", &source(diffuse), &reference, &textures, &mut used)?;
        let keys: Vec<_> = rim
            .params
            .iter()
            .map(|p| p.value.get("key64").and_then(V::as_int))
            .collect();
        assert_eq!(
            keys,
            [detail, finish, normal].map(|key| Some(i128::from(key)))
        );
        // Neither the car's colour nor its specular map is packed.
        assert!(!used.contains_key("rim") && !used.contains_key("rim_s"));
        // A colour map the car does not ship leaves the neutral finish.
        assert!(shader(
            "car",
            &source("not_shipped"),
            &reference,
            &textures,
            &mut used
        )
        .is_ok());
    }
    Ok(())
}

#[test]
fn solid_textures_are_one_bc1_block() {
    let black = solid_texture("car_gta5", "black", [0, 0, 0]);
    assert_eq!(black.mips, [vec![0; 8]]);
    let white = solid_texture("car_gta5", "white", [255, 255, 255]);
    assert_eq!(&white.mips[0][..2], &0xFFFFu16.to_le_bytes());
    assert_eq!(white.key64, Some(h("car_gta5/white")));
}

#[test]
fn a_rim_is_drawn_at_its_own_width_on_any_tyre() {
    // [rim radius, rim width, tyre width]: a normal car, a donk, a wide rear wheel and a narrow classic.
    for [radius, rim, tyre] in [
        [0.26f32, 0.28, 0.29],
        [0.435, 0.323, 0.314],
        [0.30, 0.36, 0.38],
        [0.38, 0.15, 0.16],
    ] {
        let drawn = |u: Units| rim / u.along * 2. * tyre;
        let across = |u: Units| radius / u.across * radius / 0.5;
        let (old, new) = (
            Units::new(radius, None),
            Units::new(radius, Some(f64::from(tyre))),
        );
        assert!((drawn(new) - rim).abs() < 1e-5);
        assert!((drawn(old) - rim * tyre / radius).abs() < 1e-5, "the old units");
        assert!((across(new) - radius).abs() < 1e-5 && across(new) == across(old), "same diameter");
        assert!((tyre / new.along - 0.5).abs() < 1e-6, "as wide as the tyre is +-0.25");
    }
}
