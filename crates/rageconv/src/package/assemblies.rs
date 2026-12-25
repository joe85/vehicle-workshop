//! Split reusable GTA V wheel meshes and transfer a native wheel rig.
use super::{rim_paint::RimPaint, *};
use rageconv::{
    convert::wheels::shape_size,
    geometry::vertexblock as vb,
    gta6::synth::Gta6Synthesizer,
    ir::*,
    materials::shadergroup as sg,
    value::{Dict, NdArray, Value as V},
};
/// The front and the rear wheel that a car's wheel models hang on.
const LEFT_WHEELS: [&str; 2] = ["wheel_lf", "wheel_lr"];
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
const HUB_SHARE: f32 = 0.4;
/// A tyre whose tread pieces all stay above this share of the wheel's radius has its sidewall in another piece.
const TREAD_ONLY_SHARE: f32 = 0.9;
/// A tyre that sits deeper than its joint keeps at least this share of its width.
const LEAST_WIDTH: f64 = 0.75;
/// Largest |UV| the wheel vertex format stores (signed 16-bit, 1/8192 units).
const UV_LIMIT: f64 = i16::MAX as f64 / 8192.;
/// Shared GTA V sidewall texture. Sources do not ship it, and the native tyre is drawn anyway.
const SHARED_SIDEWALL: &str = "vehicle_generic_tyrewallblack";
/// Shared GTA V specular map that some rims use as their colour. It is nearly white, so white stands in for it.
const SHARED_SPECULAR: &str = "vehicle_generic_smallspecmap";
/// Base-game textures that some sources reference without shipping, as solid colours.
const SOLID_TEXTURES: [(&str, [u8; 3]); 4] = [
    ("black", [0, 0, 0]),
    ("white", [255, 255, 255]),
    ("grey", [128, 128, 128]),
    ("gray", [128, 128, 128]),
];
/// Slots of the finish maps: metallic, roughness and brightness of the paint.
const FINISH_SLOTS: &[i64] = &[3, 18];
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
/// The lip is the part of the rim outside this share of its radius. Spokes and hubs further in may stand out more.
const LIP_RING: f32 = 0.9;
/// The game's own rims are modelled at this radius and scaled to the size of the car's rim.
const NATIVE_RIM_RADIUS: f32 = 0.5;
struct Split {
    parts: [Vec<Geometry>; 2],
    radius: f32,
    outer: f32,
}
/// Depth along the axle and radius of every vertex.
fn profile(v: &VertexData) -> Vec<(f32, f32)> {
    v.positions
        .as_f64_vec()
        .chunks_exact(3)
        .map(|p| {
            let [x, y, z] = [p[0], p[1], p[2]].map(|v| v as f32);
            (x, (y * y + z * z).sqrt())
        })
        .collect()
}
fn radial(g: &Geometry) -> Vec<f32> {
    profile(&g.vertices).into_iter().map(|(_, r)| r).collect()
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
                for &v in tri {
                    hits += (*r.get(v as usize).ok_or("Bad wheel triangle")? < cut) as usize
                }
                if hits != 0 && hits != 3 {
                    return Err("Fused wheel".into());
                }
                mask.push(hits == 3)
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
fn tyre_parts(spans: &[(f32, f32)], outer: f32) -> Vec<bool> {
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
    let points =
        |k: usize| -> Vec<_> { parts[k].iter().flat_map(|g| profile(&g.vertices)).collect() };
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
/// How far the lip of a left rim reaches out from the joint.
fn lip_reach<'a>(rim: impl IntoIterator<Item = &'a VertexData>, radius: f32) -> f32 {
    rim.into_iter()
        .flat_map(profile)
        .filter(|&(_, r)| r >= LIP_RING * radius)
        .fold(f32::NEG_INFINITY, |reach, (x, _)| reach.max(-x))
}
/// Rim width setting that puts the lip at the outer face of a wheel that is `wheel` wide, as on stock cars. The game
/// expects the lip at `native` and moves it to half the setting. The car's own lip, at `own`, moves just as far. Both
/// are shares of the rim's radius.
fn rim_width(wheel: f64, radius: f64, own: f32, native: f32) -> f64 {
    wheel - 2. * radius * f64::from(own - native)
}
/// Repeat an array's most common row `n` times.
fn most_common_row(a: &NdArray, n: usize) -> NdArray {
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
/// Size of the wheels on one axle, in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
struct WheelSize {
    radius: f64,
    outer: f64,
    /// Ends of a left tyre along the axle, measured from its joint.
    tyre: [f64; 2],
}
impl WheelSize {
    fn of(wheel: &Split) -> Self {
        let mut tyre = [f64::INFINITY, f64::NEG_INFINITY];
        for (x, _) in wheel.parts[TYRE].iter().flat_map(|g| profile(&g.vertices)) {
            tyre = [tyre[0].min(x.into()), tyre[1].max(x.into())]
        }
        Self {
            radius: wheel.radius.into(),
            outer: wheel.outer.into(),
            tyre,
        }
    }
    fn stretched(self, [radius, width]: [f64; 2]) -> Self {
        Self {
            radius: self.radius * radius,
            outer: self.outer * radius,
            tyre: self.tyre.map(|x| x * width),
        }
    }
}
/// Front and rear wheel size from the models and the collision shapes (radius and width) of the left wheels. Most
/// cars have one model for all wheels, and only the shapes tell that the rear ones are larger or wider. Stretching the
/// model by the ratio of the shapes brings the rear tyres as close to their arches as the front ones. An axle with a
/// model of its own has the size of that model.
fn axle_sizes(
    models: [Option<WheelSize>; 2],
    shapes: [Option<[f64; 2]>; 2],
) -> Option<[WheelSize; 2]> {
    let size = |axle: usize| {
        let other = 1 - axle;
        models[axle].or_else(|| {
            let ratio = match (shapes[axle], shapes[other]) {
                (Some(own), Some(base)) => [own[0] / base[0], own[1] / base[1]],
                _ => [1.; 2],
            };
            Some(models[other]?.stretched(ratio))
        })
    };
    Some([size(0)?, size(1)?])
}
/// The levels of detail of the front and of the rear wheel model.
type Models = [Option<Vec<Split>>; 2];
/// Reads the wheel models of a car. Most cars have a single one, at the front.
fn models(f: &Fragment) -> Result<Models> {
    let bones = &f.drawable.skeleton.as_ref().ok_or("No wheel rig")?.bones;
    if !["wheel_lf", "wheel_rf", "wheel_lr", "wheel_rr"]
        .iter()
        .all(|k| bones.iter().any(|b| b.name.eq_ignore_ascii_case(k)))
    {
        return Err("Missing wheel pairs".into());
    }
    let mut found = vec![];
    let mut refused = None;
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
            match lods.into_iter().map(split).collect::<Result<Vec<_>>>() {
                Ok(lods) => found.push((key, lods)),
                Err(e) => refused = Some(e),
            }
        }
    }
    let mut take = |wheel: &str| {
        let i = found.iter().position(|(key, _)| key == wheel)?;
        Some(found.swap_remove(i).1)
    };
    let mut models = LEFT_WHEELS.map(&mut take);
    if models.iter().all(Option::is_none) {
        // A middle wheel can have the only model.
        models[0] = found.pop().map(|(_, lods)| lods);
    }
    if models.iter().all(Option::is_none) {
        return Err(refused.unwrap_or_else(|| "No reusable wheel".into()));
    }
    if let Some(e) = refused {
        println!("workshop:Using one wheel design for all wheels ({e})");
    }
    Ok(models)
}
/// One wheel design of a car: its levels of detail in the near and in the far file, each with the file they are from.
struct Design<'a> {
    near: (&'a Fragment, &'a [Split]),
    far: (&'a Fragment, &'a [Split]),
}
impl<'a> Design<'a> {
    /// A design that only one of the files has serves every distance.
    fn new([near, far]: [(&'a Fragment, &'a Models); 2], axle: usize) -> Option<Self> {
        let lods =
            |(file, models): (&'a Fragment, &'a Models)| Some((file, models[axle].as_deref()?));
        let (near, far) = (lods(near), lods(far));
        Some(Self {
            near: near.or(far)?,
            far: far.or(near)?,
        })
    }
    fn size(&self) -> WheelSize {
        WheelSize::of(&self.near.1[0])
    }
    /// How far the lip reaches out from the joint, as a share of the rim's radius.
    fn lip(&self) -> f32 {
        let wheel = &self.near.1[0];
        lip_reach(wheel.parts[0].iter().map(|g| &g.vertices), wheel.radius) / wheel.radius
    }
}
struct Reference {
    sk: Skeleton,
    sh: Shader,
    mesh: VertexData,
    formats: V,
}
fn reference(vi: &Path, stem: &str, k: usize) -> Result<Reference> {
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
fn vertices(g: &Geometry, r: f32, refs: &Reference, rim: bool) -> Result<VertexData> {
    let mut v = g.vertices.clone();
    let n = v.count();
    let uv = fit_uv_range(v.uvs.first().and_then(Option::as_ref).ok_or("Wheel UVs")?);
    v.uvs = vec![Some(uv.clone()); 4];
    let p: Vec<_> = v
        .positions
        .as_f64_vec()
        .iter()
        .map(|&x| x as f32 / (2. * r))
        .collect();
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
fn bind_texture(shader: &mut Shader, slots: &[i64], key: Option<u64>, hash: Option<i64>) {
    for target in &mut shader.params {
        if target.kind == "texture" && target.slot.is_some_and(|slot| slots.contains(&slot)) {
            target.value = texref(key, hash);
        }
    }
}
fn shader(
    model: &str,
    src: &Shader,
    reference: &Shader,
    textures: &BTreeMap<String, Texture>,
    used: &mut BTreeMap<String, Texture>,
) -> Result<Shader> {
    let mut sh = reference.clone();
    // The native rim's own maps would print its spokes on the car's rim.
    for (slots, key, hash) in NEUTRAL_TEXTURES {
        bind_texture(&mut sh, slots, Some(key), Some(hash));
    }
    let paint = RimPaint::of(src);
    let mut diffuse = false;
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
                diffuse = true;
                continue;
            }
            let stand_in = shared.then(|| textures.get("white")).flatten();
            diffuse = name == SHARED_SIDEWALL;
            if let Some(colour) = texture.or(stand_in) {
                let map = paint.finish_map(model, colour)?;
                bind_texture(&mut sh, FINISH_SLOTS, map.key64, map.name_hash);
                used.insert(map.name.clone().unwrap_or_default(), map);
                diffuse = true;
            }
        // Without the texture (a GTA V shared one that the car doesn't ship) the neutral one stays.
        } else if let (Some(slots), Some(t)) = (texture_slots(param), texture) {
            bind_texture(&mut sh, slots, t.key64, t.name_hash);
            used.entry(name).or_insert_with(|| t.clone());
        }
    }
    if !diffuse {
        return Err("Missing custom wheel diffuse".into());
    }
    Ok(sh)
}
/// Width of the tyre that the game should draw for a left tyre between `lo` and `hi` along the axle. The game centres
/// its tyre on the joint, so the outer face, which shows next to the wheel arch, decides. The result is never wider
/// than the car's own tyre.
fn centred_width([lo, hi]: [f64; 2]) -> f64 {
    let own = hi - lo;
    (-2. * lo).clamp(LEAST_WIDTH * own, own)
}
/// The car's own wheels, converted before its body, because the body holds the width of the tyres.
pub struct Assembly {
    files: BTreeMap<String, Vec<u8>>,
    manifest: Value,
    /// Width in metres that the front and rear tyres should have in the game.
    pub tyre_widths: [f64; 2],
}
impl Assembly {
    /// `scale` is the wheel width that the game needs per drawn width. `None` keeps the native wheels.
    pub fn convert(
        vi: &Path,
        source: &Path,
        name: &str,
        paths: &[PathBuf],
        scale: f64,
    ) -> Option<Self> {
        generate(vi, source, name, paths, scale)
            .inspect_err(|e| println!("workshop:Keeping native wheels ({e})"))
            .ok()
    }
    pub fn write(&self, folder: &Path) -> Result<()> {
        for (f, b) in &self.files {
            fs::write(folder.join("addon").join(f), b)?
        }
        fs::write(
            folder.join("rvr-wheels.txt"),
            serde_json::to_vec(&self.manifest)?,
        )?;
        Ok(())
    }
}
fn generate(
    vi: &Path,
    source: &Path,
    name: &str,
    paths: &[PathBuf],
    scale: f64,
) -> Result<Assembly> {
    let base = name.strip_suffix("_gta5").unwrap();
    let path = source.join(format!("{base}.yft"));
    let hi = source.join(format!("{base}_hi.yft"));
    let f = rageconv::gta5::read_yft(if hi.is_file() { &hi } else { &path })?.fragment;
    let high = models(&f)?;
    let other = if hi.is_file() && path.is_file() {
        Some(rageconv::gta5::read_yft(path)?.fragment)
    } else {
        None
    };
    let low = other.as_ref().unwrap_or(&f);
    let lower = models(low)?;
    let designs = [0, 1].map(|axle| Design::new([(&f, &high), (low, &lower)], axle));
    let shapes = LEFT_WHEELS.map(|wheel| shape_size(low, wheel).or_else(|| shape_size(&f, wheel)));
    let models = designs.each_ref().map(|d| d.as_ref().map(Design::size));
    let sizes = axle_sizes(models, shapes).ok_or("No reusable wheel")?;
    let mut textures: BTreeMap<_, _> =
        rageconv::textures::embedded::prepare_textures(paths, Some(name), None)?
            .into_iter()
            .filter_map(|t| Some((t.name.as_ref()?.to_lowercase(), t)))
            .collect();
    for (texture, rgb) in SOLID_TEXTURES {
        textures
            .entry(texture.to_string())
            .or_insert_with(|| solid_texture(name, texture, rgb));
    }
    let mut report = json!({"resources":{},"hashes":{}});
    let mut files = BTreeMap::new();
    let main = designs.iter().flatten().next().ok_or("No reusable wheel")?;
    let first = &main.near.1[0];
    let tyre_widths = sizes.map(|s| centred_width(s.tyre));
    let refs = if first.outer / (2. * first.radius) > 0.765 {
        ["rim_truck_003", "tyre_truck_001"]
    } else {
        ["rim_muscle_030", "tyre_track_002"]
    };
    let stems = wheels::stems(name);
    let mut pieces = vec![(0, main), (TYRE, main)];
    // The front design would also cover the rear wheels.
    if let [Some(_), Some(rear)] = &designs {
        pieces.push((0, rear));
    }
    for ((k, design), stem) in pieces.into_iter().zip(&stems) {
        let template = refs[k];
        let reference = reference(vi, template, k)?;
        report["resources"][stem]["reference"] = json!(template);
        // Always draw the native tyre. Its shader sizes and layers the tyre from a four-bone
        // bead/tread rig and per-vertex masks (colours, UV1/UV2) that only fit the native tyre's profile.
        // Converted tyres copy them from the nearest native vertex and come out oversized, mis-textured
        // or hidden inside the rim. The fit still comes from the measured source wheel.
        if k == TYRE {
            report["resources"][stem][REFERENCE_DRAWABLE] = json!(true);
        }
        if *stem == stems[0] {
            // The game scales all of a rim, its depth too, with the radius of the wheel.
            let native = lip_reach([&reference.mesh], NATIVE_RIM_RADIUS) / NATIVE_RIM_RADIUS;
            let mut measurements: wheels::Measurements = Default::default();
            for (axle, out) in measurements.iter_mut().enumerate() {
                let size = &sizes[axle];
                let own = designs[axle].as_ref().unwrap_or(main).lip();
                let wheel = tyre_widths[axle] * scale;
                let width = rim_width(wheel, size.radius, own, native);
                if !(width > 0. && width < 2. * size.outer) {
                    return Err("Rim too far from its joint".into());
                }
                *out = [size.radius, size.outer, width, wheel]
            }
            report["resources"][stem]["measurements"] = json!(measurements)
        }
        let ((near, high), (far, lower)) = (design.near, design.far);
        for (suffix, src, samples) in [
            ("_hi", near, &high[..1]),
            ("_mid", far, &lower[..lower.len().min(2)]),
            ("", far, &lower[lower.len() - 1..]),
        ] {
            let mut d = Drawable {
                skeleton: Some(reference.sk.clone()),
                ..Default::default()
            };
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
                for g in &sample.parts[k] {
                    let id = g.shader_index;
                    let material = src
                        .drawable
                        .shaders
                        .get(id as usize)
                        .ok_or("Wheel shader index")?;
                    if !ids.contains_key(&id) {
                        ids.insert(id, d.shaders.len() as i64);
                        d.shaders
                            .push(shader(name, material, &reference.sh, &textures, &mut used)?)
                    }
                    let mut v = vertices(g, sample.radius, &reference, k != TYRE)?;
                    if k != TYRE {
                        RimPaint::of(material).apply(&mut v);
                    }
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
    Ok(Assembly {
        files,
        manifest: report,
        tyre_widths,
    })
}

/// Reference wheel texture slots filled by a GTA V texture parameter. The colour texture becomes the finish map
/// instead (see `rim_paint`). The specular map is not used: its channels mean something else in GTA VI.
/// Legacy exports name the parameters `*Sampler`, Enhanced exports `*Tex`.
fn texture_slots(param: &str) -> Option<&'static [i64]> {
    Some(match param {
        "BumpSampler" | "BumpTex" => &[13, 23],
        "DirtSampler" | "DirtTex" => &[10],
        _ => return None,
    })
}

/// A 4x4 single-colour sRGB texture in the add-on's texture namespace.
fn solid_texture(model: &str, texture: &str, [r, g, b]: [u8; 3]) -> Texture {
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
fn a_tyre_reaches_as_far_out_as_the_cars_own() {
    for (lo, hi, expected) in [
        (-0.144, 0.144, 0.288),
        // Deeper than its joint: the outer face stays in place.
        (-0.115, 0.155, 0.23),
        // Further out than its joint: no wider than the car's own tyre.
        (-0.156, 0.143, 0.299),
        (-0.01, 0.27, 0.21),
    ] {
        let width = centred_width([lo, hi]);
        assert!((width - expected).abs() < 1e-9, "{width} is not {expected}");
    }
}
#[test]
fn a_rim_lip_ends_at_the_wheels_outer_face() {
    // A lip at radius 0.27 and 0.14 out, a hub that stands out more, and a barrel behind.
    let mut rim = VertexData::default();
    let points = [-0.14, 0.27, 0., -0.16, 0.05, 0., 0.13, 0., 0.27];
    rim.positions = NdArray::from_f32(vec![3, 3], &points);
    let own = lip_reach([&rim], 0.27);
    assert_eq!(own, 0.14);
    let own = own / 0.27;
    for (wheel, radius, native) in [(0.26, 0.27, 0.5), (0.21, 0.27, 0.55), (0.3, 0.26, 0.5)] {
        let setting = rim_width(wheel, radius, own, native);
        let moved = radius * f64::from(own - native) + setting / 2.;
        assert!((moved - wheel / 2.).abs() < 1e-6, "{moved}");
    }
}
#[test]
fn each_axle_gets_its_own_wheel_size() {
    let front = WheelSize {
        radius: 0.27,
        outer: 0.33,
        tyre: [-0.144, 0.14],
    };
    let rear = WheelSize {
        radius: 0.26,
        outer: 0.34,
        tyre: [-0.15, 0.15],
    };
    let shapes = [Some([0.4, 0.3]), Some([0.44, 0.36])];
    let stretched = front.stretched([1.1, 1.2]);
    assert!((stretched.radius - 0.297).abs() < 1e-9 && (stretched.outer - 0.363).abs() < 1e-9);
    assert!((centred_width(stretched.tyre) - 1.2 * centred_width(front.tyre)).abs() < 1e-9);
    let near = |a: WheelSize, b: WheelSize| {
        let row = |s: WheelSize| [s.radius, s.outer, s.tyre[0], s.tyre[1]];
        row(a).iter().zip(row(b)).all(|(a, b)| (a - b).abs() < 1e-9)
    };
    // One model: the shapes give the size of the other axle, whichever axle has the model.
    let [f, r] = axle_sizes([Some(front), None], shapes).unwrap();
    assert!(near(f, front) && near(r, stretched));
    let [f, r] = axle_sizes([None, Some(stretched)], shapes).unwrap();
    assert!(near(f, front) && near(r, stretched));
    // Two models, or a shape that is missing: the models decide.
    assert_eq!(
        axle_sizes([Some(front), Some(rear)], shapes),
        Some([front, rear])
    );
    assert_eq!(
        axle_sizes([Some(front), None], [shapes[0], None]),
        Some([front; 2])
    );
    assert_eq!(axle_sizes([None; 2], shapes), None);
}

#[test]
fn a_design_in_one_file_serves_every_distance() {
    let model = |outer: f32| {
        let parts = Default::default();
        Some(vec![Split {
            parts,
            radius: 0.8 * outer,
            outer,
        }])
    };
    let file = Fragment::default();
    let sizes = |near: Models, far: Models| {
        [0, 1].map(|axle| {
            let design = Design::new([(&file, &near), (&file, &far)], axle)?;
            Some([design.near.1[0].outer, design.far.1[0].outer])
        })
    };
    assert_eq!(
        sizes([model(0.3), None], [model(0.31), None]),
        [Some([0.3, 0.31]), None]
    );
    assert_eq!(
        sizes([model(0.3), model(0.4)], [model(0.31), None]),
        [Some([0.3, 0.31]), Some([0.4, 0.4])]
    );
    assert_eq!(
        sizes([model(0.3), None], [model(0.31), model(0.41)]),
        [Some([0.3, 0.31]), Some([0.41, 0.41])]
    );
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
        assert!(shader(
            "car",
            &source("not_shipped"),
            &reference,
            &textures,
            &mut used
        )
        .is_err());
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
#[ignore = "requires WORKSHOP_REFERENCE_DIR, reads only stock wheels"]
fn tyres_are_as_wide_as_the_stock_model_draws_them() -> Result<()> {
    let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
    let width = |template: &str, k: usize| -> Result<f64> {
        let mesh = reference(&vi, template, k)?.mesh;
        let (lo, hi) = profile(&mesh)
            .iter()
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &(x, _)| {
                (lo.min(x), hi.max(x))
            });
        Ok(f64::from(hi - lo))
    };
    let [rim, tyre] = [width("rim_muscle_030", 0)?, width("tyre_track_002", TYRE)?];
    let drawn = wheels::nominal_scale() * tyre / rim;
    assert!((drawn - wheels::width_scale()).abs() < 1e-3, "{drawn}");
    Ok(())
}
