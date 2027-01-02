//! Split reusable GTA V wheel meshes and transfer a native wheel rig.
use super::{rim_paint::{RimColour, RimPaint, Surface}, *};
use rageconv::{
    convert::wheels::shape_size,
    geometry::vertexblock as vb,
    gta6::synth::Gta6Synthesizer,
    ir::*,
    materials::{mapping, shadergroup as sg},
    textures::solid::{solid_texture, SOLID_TEXTURES},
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
/// Largest |UV| the wheel vertex format stores (signed 16-bit, 1/8192 units).
const UV_LIMIT: f64 = i16::MAX as f64 / 8192.;
/// Shared GTA V specular map that some rims use as their colour. It is nearly white, so white stands in for it.
pub(super) const SHARED_SPECULAR: &str = "vehicle_generic_smallspecmap";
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
/// Radii of the centre and the lug ring of the game's brake discs and of its calipers, and how far each reaches to
/// the outside of the joint it hangs on, in metres.
const STOCK_BRAKES: [(std::ops::Range<f32>, f32); 3] =
    [(0.0..0.05, 0.044), (0.05..0.07, 0.044), (0.1..0.17, 0.05)];
/// Room for the thickness of the spokes in front of brakes that have to move.
const SPOKE_ROOM: f32 = 0.025;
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
/// Which way along its own axle a left wheel faces outside: -1 on most cars, 1 when its joint is turned around.
fn outside(f: &Fragment, wheel: &str) -> Result<f32> {
    let bones = &f.drawable.skeleton.as_ref().ok_or("No wheel rig")?.bones;
    let i = bones
        .iter()
        .position(|b| b.name.eq_ignore_ascii_case(wheel))
        .ok_or("Missing wheel pairs")?;
    let worlds = rageconv::skeleton::derive::worlds_any(bones)?;
    Ok(if worlds[i][0][0] < 0. { 1. } else { -1. })
}
/// How far inside of the wheel's joint the game's brakes have to sit to stay behind a rim, from the distance to the
/// outside of the joint and the radius of every vertex. Zero when the rim covers them where they are.
fn brake_inset(rim: impl Iterator<Item = (f32, f32)>) -> f64 {
    let mut face = [f32::NEG_INFINITY; STOCK_BRAKES.len()];
    for (x, r) in rim {
        for (face, (radii, _)) in face.iter_mut().zip(&STOCK_BRAKES) {
            if radii.contains(&r) {
                *face = face.max(x)
            }
        }
    }
    // A part of the rim without vertices says nothing.
    let need = face
        .iter()
        .zip(&STOCK_BRAKES)
        .filter(|(face, _)| face.is_finite())
        .fold(0f32, |need, (face, (_, reach))| need.max(reach - face));
    f64::from(if need > 0. { need + SPOKE_ROOM } else { 0. })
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
    fn width(&self) -> f64 {
        let [lo, hi] = self.tyre.map(|x| x as f32);
        f64::from(hi - lo)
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
/// Reads the wheel models of a vehicle. Most cars have a single one, at the front; motorbikes have only left-side bones.
fn models(f: &Fragment, bike: bool) -> Result<Models> {
    let bones = &f.drawable.skeleton.as_ref().ok_or("No wheel rig")?.bones;
    let required: &[&str] = if bike {
        &LEFT_WHEELS
    } else {
        &["wheel_lf", "wheel_rf", "wheel_lr", "wheel_rr"]
    };
    if !required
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
#[test]
fn rim_and_hidden_tyre_plan_independently() -> Result<()> {
    let mut file = Fragment::default();
    file.drawable.shaders.push(Default::default());
    let sample = |index| Split {
        parts: [vec![Geometry { shader_index: index, ..Default::default() }], vec![]],
        radius: 1., outer: 2.,
    };
    let high = [sample(0)];
    let mut far = vec![sample(0)];
    let plan = |far: &[Split], k| Design { near: (&file, &high), far: (&file, far) }.lods(k);
    assert_eq!(plan(&far, 0)?.slots(), [""; 3]);
    far[0] = sample(1);
    assert_eq!(plan(&far, 0)?.slots(), ["_hi", "", ""]);
    far.push(sample(2));
    assert_eq!(plan(&far, 0)?, LodMap::DISTINCT);
    assert_eq!(plan(&far, TYRE)?.slots(), [""; 3]);
    let mut different = file.clone();
    different.drawable.shaders[0].name = Some("other".into());
    let design = Design { near: (&file, &high), far: (&different, &high) };
    assert_eq!(design.lods(0)?.slots(), ["_hi", "", ""]);
    Ok(())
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

    fn lods(&self, part: usize) -> Result<LodMap> {
        use rageconv::lod::Lod::{Base, Hi, Mid};
        use rageconv::pyobj::ToValue;
        // The visible tyre is drawn with the rim. The separate tyre uses
        // the same hidden model and outer radius for this whole design.
        if part == TYRE {
            return Ok(LodMap::try_from([Base; 3])?);
        }
        let ((near, high), (far, lower)) = (self.near, self.far);
        let same = |a: &Fragment, x: &Split, b: &Fragment, y: &Split| {
            std::ptr::eq(x, y) && std::ptr::eq(a, b) ||
            x.parts.iter().zip(&y.parts).all(|(left, right)| {
                left.len() == right.len() && left.iter().zip(right).all(|(g, h)| {
                    if !g.same_source(h) { return false }
                    let i = g.shader_index as usize;
                    std::ptr::eq(a, b) || match (a.drawable.shaders.get(i), b.drawable.shaders.get(i)) {
                        (Some(s), Some(t)) => s.to_value() == t.to_value(),
                        _ => false,
                    }
                })
            })
        };
        let last = lower.last().ok_or("No far wheel model")?;
        let hi = if same(near, &high[0], far, last) { Base } else { Hi };
        let middle = if lower.len() > 1 && !same(far, &lower[0], far, &lower[1]) {
            Mid
        } else if same(far, &lower[0], far, last) {
            Base
        } else if same(near, &high[0], far, &lower[0]) {
            hi
        } else {
            Mid
        };
        Ok(LodMap::try_from([hi, middle, Base])?)
    }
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
/// The game draws a rim part at twice the axle's width along the axle, and at the registered rim radius over half the
/// part's height across it. A wheel as wide as its axle spans +-0.25.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Units {
    along: f32,
    across: f32,
}
impl Units {
    /// `outer` is the radius of the tyre and `width` its full width.
    fn new(outer: f64, width: f64) -> Self {
        Self {
            along: 2. * width as f32,
            across: 2. * (outer * whole_wheel::RIM_SHARE) as f32,
        }
    }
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
fn vertices(g: &Geometry, units: Units, refs: &Reference) -> Result<VertexData> {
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
    v.colors = mesh
        .colors
        .iter()
        .map(|c| c.as_ref().map(|a| most_common_row(a, n)))
        .collect();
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
    // GTA V draws chrome as a dark colour under a full reflection. Its brightness alone would make the rim black.
    let chrome = paint == RimPaint::Chrome
        && mapping::mesh_trim_finish(src, |n| textures.get(n)).is_some_and(mapping::TrimFinish::is_mirror);
    if chrome {
        let white = textures.get("white").ok_or("No white")?;
        let map = Surface::Chrome.finish_map(model, white, paint, None)?;
        bind_texture(&mut sh, FINISH_SLOTS, map.key64, map.name_hash);
        used.insert(map.name.clone().unwrap_or_default(), map);
    }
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
            if chrome {
                continue;
            }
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

fn apply_wheel_override(
    model: &str,
    src: &Shader,
    is_tyre: bool,
    paint: RimPaint,
    ov: &rageconv::convert::material_overrides::MaterialOverrideEntry,
    sh: &mut Shader,
    textures: &BTreeMap<String, Texture>,
    used: &mut BTreeMap<String, Texture>,
) -> Result<()> {
    let diff_name = rageconv::convert::material_overrides::shader_tex_name(src, "DiffuseSampler")
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let existing = (!diff_name.is_empty()).then(|| textures.get(&diff_name)).flatten();

    let mut custom_colour_tex: Option<Texture> = None;
    if let Some(rgb) = ov.color {
        let replace = ov.color_mode.as_deref() == Some("replace");
        let tex = if !replace {
            if let Some(orig) = existing {
                super::rim_paint::custom_tinted_texture(model, orig, rgb)?
            } else {
                rageconv::textures::solid::solid_texture(model, &format!("rvc_wcol_{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]), rgb)
            }
        } else {
            rageconv::textures::solid::solid_texture(model, &format!("rvc_wcol_{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]), rgb)
        };
        if let Some(slots) = texture_slots("DiffuseSampler") {
            bind_texture(sh, slots, tex.key64, tex.name_hash);
        }
        used.insert(tex.name.clone().unwrap_or_default(), tex.clone());
        custom_colour_tex = Some(tex);
    }

    let chrome = ov.chrome == Some(true) || ov.preset.as_deref() == Some("chrome");
    let preset_resp = ov.preset.as_deref().and_then(rageconv::convert::material_overrides::preset_response);
    if chrome || ov.metalness.is_some() || ov.roughness.is_some() || preset_resp.is_some() {
        let [pm, pr] = if chrome { [255, 0] } else { preset_resp.unwrap_or([220, 48]) };
        let metal = if chrome { 255 } else { ov.metalness.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).unwrap_or(pm) };
        let rough = if chrome { 0 } else { ov.roughness.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).unwrap_or(pr) };

        let stand_in;
        let colour = if let Some(ref c) = custom_colour_tex {
            c
        } else if let Some(orig) = existing {
            orig
        } else if is_tyre {
            stand_in = rageconv::textures::solid::solid_texture(model, "rubber", [28; 3]);
            &stand_in
        } else if let Some(white) = textures.get("white") {
            white
        } else {
            stand_in = rageconv::textures::solid::solid_texture(model, "plain", [180; 3]);
            &stand_in
        };
        let surface = if chrome {
            Surface::Chrome
        } else {
            let mean = super::rim_paint::tones(colour)?.0;
            Surface::of(&diff_name, mean, is_tyre)
        };
        let map = surface.finish_map_with(model, colour, paint, metal, rough)?;
        bind_texture(sh, FINISH_SLOTS, map.key64, map.name_hash);
        used.insert(map.name.clone().unwrap_or_default(), map);
    }

    if let Some(mat) = sh.material.as_deref_mut() {
        if let Some(spec) = ov.specular_intensity {
            if mat.schema.param_by_label("specMapIntMask").is_some() {
                let s = spec.clamp(0.0, 2.0) as f64;
                mat.set_value("specMapIntMask", &[s, s, s], "user wheel specular")?;
            }
        }
        if let Some(fres) = ov.fresnel {
            if mat.schema.param_by_label("fresnel").is_some() {
                mat.set_value("fresnel", &[fres.clamp(0.0, 5.0) as f64], "user wheel fresnel")?;
            }
        }
        if let Some(bump) = ov.bumpiness {
            if mat.schema.param_by_label("bumpiness").is_some() {
                mat.set_value("bumpiness", &[bump.clamp(0.0, 3.0) as f64], "user wheel bumpiness")?;
            }
        }
    }
    Ok(())
}
/// The car's own wheels, converted before its body, because the body holds the width of the tyres.
pub struct Assembly {
    files: BTreeMap<String, Vec<u8>>,
    manifest: Value,
    /// Width in metres of the car's own front and rear tyres.
    pub tyre_widths: [f64; 2],
    /// How far inside of their wheels the front and rear brakes have to sit, in metres.
    pub brake_inset: [f64; 2],
}
impl Assembly {
    /// `None` keeps the native wheels.
    pub fn convert(
        vi: &Path,
        source: &Path,
        name: &str,
        paths: &[PathBuf],
        bodies: &rageconv::convert::bodies::BodySources,
        bike: bool,
        material_overrides: Option<&rageconv::convert::material_overrides::MaterialOverridesFile>,
    ) -> Option<Self> {
        generate(vi, source, name, paths, bodies, bike, material_overrides)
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
/// Whether a material is polished metal, from the average brightness of its colour and its specular map.
fn polished(colour: f32, specular: f32) -> bool {
    colour < 0.25 && specular > 0.35
}
/// GTA V wheels draw chrome as a dark colour under a bright specular map. Only the colour is converted, so chrome came
/// out black. Such materials get a white colour and the chrome paint.
pub(super) fn polish(shaders: &mut [Shader], textures: &[Texture]) -> Result<usize> {
    let mut count = 0;
    let mean = |s: &Shader, slots: [&str; 2]| -> Result<Option<f32>> {
        let name = s
            .params
            .iter()
            .find(|p| p.name.as_deref().is_some_and(|n| slots.contains(&n)))
            .and_then(|p| p.value.get("name").and_then(V::as_str));
        let found = name.and_then(|n| {
            textures
                .iter()
                .find(|t| t.name.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(n)))
        });
        Ok(found.map(super::rim_paint::tones).transpose()?.map(|(mean, _)| mean))
    };
    for s in shaders {
        let colour = mean(s, ["DiffuseSampler", "DiffuseTex"])?;
        let specular = mean(s, ["SpecSampler", "SpecularTex"])?;
        if !matches!((colour, specular), (Some(c), Some(s)) if polished(c, s)) {
            continue;
        }
        count += 1;
        // Gold plating keeps its hue as a colour of its own.
        let own = super::rim_paint::plating(s, textures)?.map_or([2., 5., 5., 0.], |[r, g, b]| [r, g, b, 0.]);
        for p in &mut s.params {
            match p.name.as_deref() {
                Some("DiffuseSampler" | "DiffuseTex") => {
                    let mut white = Dict::new();
                    white.set("name", V::Str("white".into()));
                    p.value = V::Dict(white);
                }
                Some("matDiffuseColor" | "DiffuseColor") => {
                    p.value = V::Nd(NdArray::from_f32(vec![4], &own));
                }
                _ => {}
            }
        }
    }
    Ok(count)
}
#[test]
fn chrome_is_dark_with_a_bright_specular_map() {
    assert!(polished(0.008, 0.54)); // chrome
    assert!(!polished(0., 0.14)); // black paint
    assert!(!polished(0.006, 0.006)); // brake disc
    assert!(!polished(1., 0.66)); // white paint
}
/// A mod shop wheel that replaces the design of the car's own wheels.
struct AddonWheel {
    file: Fragment,
    lods: Vec<Split>,
    textures: Vec<Texture>,
}
impl AddonWheel {
    fn read(source: &Path, name: &str) -> Result<Option<Self>> {
        let path = source.join(wheels::ADDON);
        if !path.try_exists()? {
            return Ok(None);
        }
        install::plain(&path)?;
        // Its own key prefix keeps a texture from replacing one of the body with the same name.
        Self::load(&path, &format!("{name}_addon_wheel")).map(Some)
    }
    fn load(path: &Path, owner: &str) -> Result<Self> {
        let mut drawable = rageconv::gta5::read_ydr(path)?;
        let textures: Vec<_> = std::mem::take(&mut drawable.embedded_textures)
            .into_iter()
            .filter_map(|t| rageconv::textures::embedded::prepare_texture(t, Some(owner), None))
            .collect();
        println!("workshop:Add-on wheel has {} chrome materials", polish(&mut drawable.shaders, &textures)?);
        let mut lods = vec![];
        for lod in drawable.lods.iter().flatten().filter(|l| !l.models.is_empty()) {
            match split(lod) {
                Ok(wheel) => lods.push(wheel),
                Err(e) if lods.is_empty() => return Err(e),
                // Some packs only put a plain disc in the far levels. The last good level serves those distances too.
                Err(_) => break,
            }
        }
        if lods.is_empty() {
            return Err("The add-on wheel has no model".into());
        }
        let file = Fragment {
            drawable,
            ..Default::default()
        };
        Ok(Self { file, lods, textures })
    }
    /// Packs model their wheels at any scale, because GTA V sizes them. Resizes the wheel to the car's own.
    fn fit(&mut self, target: WheelSize) -> Result<()> {
        let own = WheelSize::of(self.lods.first().ok_or("No add-on wheel")?);
        let (along, across) = (target.width() / own.width(), target.outer / own.outer);
        if !(along.is_finite() && across.is_finite() && along > 0. && across > 0.) {
            return Err("Unusable add-on wheel size".into());
        }
        for lod in &mut self.lods {
            for g in lod.parts.iter_mut().flatten() {
                let p = &mut g.vertices.positions;
                let scaled: Vec<f32> = p
                    .as_f64_vec()
                    .iter()
                    .enumerate()
                    .map(|(i, x)| (x * if i % 3 == 0 { along } else { across }) as f32)
                    .collect();
                *p = NdArray::from_f32(p.shape.clone(), &scaled);
            }
            lod.radius *= across as f32;
            lod.outer *= across as f32;
        }
        Ok(())
    }
}
fn generate(
    vi: &Path,
    source: &Path,
    name: &str,
    paths: &[PathBuf],
    bodies: &rageconv::convert::bodies::BodySources,
    bike: bool,
    material_overrides: Option<&rageconv::convert::material_overrides::MaterialOverridesFile>,
) -> Result<Assembly> {
    let base = name.strip_suffix("_gta5").unwrap();
    let path = source.join(format!("{base}.yft"));
    let hi = source.join(format!("{base}_hi.yft"));
    let f = bodies.fragment(if hi.is_file() { &hi } else { &path })?;
    let mut addon = AddonWheel::read(source, name)?;
    // The car's own wheels still give the size, but an add-on wheel does not need them to convert.
    let own = |f: &Fragment| if addon.is_some() { Ok(models(f, bike).unwrap_or_default()) } else { models(f, bike) };
    let high = own(f)?;
    let low = if hi.is_file() && path.is_file() { bodies.fragment(path)? } else { f };
    let lower = (!std::ptr::eq(f, low)).then(|| own(low)).transpose()?;
    let mut designs = [0, 1].map(|axle| Design::new([(f, &high), (low, lower.as_ref().unwrap_or(&high))], axle));
    let shapes = LEFT_WHEELS.map(|wheel| shape_size(low, wheel).or_else(|| shape_size(f, wheel)));
    let mut models = designs.each_ref().map(|d| d.as_ref().map(Design::size));
    if let Some(wheel) = &mut addon {
        if models.iter().all(Option::is_none) {
            models[0] = shapes[0].map(|[outer, width]| WheelSize {
                radius: outer * whole_wheel::RIM_SHARE,
                outer,
                tyre: [-width / 2., width / 2.],
            });
        }
        // Mod shop wheels face -X, like the joints of most cars.
        if LEFT_WHEELS.iter().any(|w| outside(f, w).is_ok_and(|x| x > 0.)) {
            return Err("The add-on wheel would face inwards on this car".into());
        }
        let fit = axle_sizes(models, shapes).ok_or("No size for the add-on wheel")?[0];
        wheel.fit(fit)?;
    }
    if let Some(wheel) = &addon {
        let lods = (&wheel.file, wheel.lods.as_slice());
        designs = [Some(Design { near: lods, far: lods }), None];
        println!("workshop:Using the add-on wheel ({} levels of detail)", wheel.lods.len());
    }
    let sizes = axle_sizes(models, shapes).ok_or("No reusable wheel")?;
    let mut textures: BTreeMap<_, _> =
        rageconv::textures::embedded::prepare_textures(paths, Some(name), None)?
            .into_iter()
            .filter_map(|t| Some((t.name.as_ref()?.to_lowercase(), t)))
            .collect();
    if let Some(wheel) = &addon {
        for t in &wheel.textures {
            if let Some(key) = &t.name {
                textures.insert(key.to_lowercase(), t.clone());
            }
        }
    }
    add_solids(name, &mut textures);
    // FIX: the recipes kept the donor's rim, wheel and width steps, so the game resized the car's own wheels.
    // They go, and the game's own 0.75 rim step takes their place.
    let mut report = json!({"resources":{},"hashes":{},"own_wheel_size":true,"rim_step":true});
    let mut files = BTreeMap::new();
    let main = designs.iter().flatten().next().ok_or("No reusable wheel")?;
    let tyre_widths = sizes.map(|s| s.width());
    // FIX: the game's brakes stood in front of rims whose spokes sit deep on the hub. Their joints move behind the rim.
    let mut inset = [0.; 2];
    for (axle, inset) in inset.iter_mut().enumerate() {
        let design = designs[axle].as_ref().unwrap_or(main);
        let stretch = (sizes[axle].width() / design.size().width()) as f32;
        let along = outside(f, LEFT_WHEELS[axle])? * stretch;
        let rim = design.near.1[0].parts[0]
            .iter()
            .flat_map(|g| profile(&g.vertices))
            .map(|(x, r)| (x * along, r));
        *inset = brake_inset(rim);
    }
    if inset != [0.; 2] {
        println!("workshop:Moving the brakes behind the car's own rims ({:.3} m front, {:.3} m rear)", inset[0], inset[1]);
    }

    let stems = wheels::stems(name);
    let mut pieces = vec![(0, main), (TYRE, main)];
    // The front design would also cover the rear wheels.
    if let [Some(_), Some(rear)] = &designs {
        pieces.extend([(0, rear), (TYRE, rear)]);
    }
    for ((k, design), stem) in pieces.into_iter().zip(&stems) {
        draw_part(vi, name, stem, k, design, &textures, &mut report, &mut files, material_overrides)?;
        if *stem == stems[0] {
            let mut measurements: wheels::Measurements = Default::default();
            for ((size, tyre), out) in sizes.iter().zip(tyre_widths).zip(&mut measurements) {
                let width = tyre * wheels::width_scale();
                if !(width > 0. && width < 2. * size.outer) {
                    return Err("Unusable wheel width".into());
                }
                *out = [size.outer * whole_wheel::RIM_SHARE, size.outer, width, width]
            }
            report["resources"][stem]["measurements"] = json!(measurements);
        }
    }
    Ok(Assembly {
        files,
        manifest: report,
        tyre_widths,
        brake_inset: inset,
    })
}

// The truck rim's template drew the rear wheels of a car backwards, so every rim uses the muscle car's.
const TEMPLATES: [&str; 2] = ["rim_muscle_030", "tyre_track_002"];

/// Draws one wheel part for its three distances and adds its files to the report.
fn draw_part(
    vi: &Path,
    name: &str,
    stem: &str,
    k: usize,
    design: &Design,
    textures: &BTreeMap<String, Texture>,
    report: &mut Value,
    files: &mut BTreeMap<String, Vec<u8>>,
    material_overrides: Option<&rageconv::convert::material_overrides::MaterialOverridesFile>,
) -> Result<()> {
    let template = TEMPLATES[k];
    let size = design.size();
    if !(size.outer > 0. && size.width().is_finite() && size.width() > 0.) {
        return Err("The wheel has no tyre to measure".into());
    }
    let reference = reference(vi, template, k)?;
    report["resources"][stem]["reference"] = json!(template);
    let lods = design.lods(k)?;
    if lods != LodMap::DISTINCT {
        report["resources"][stem]["lods"] = json!(lods);
    }
    let ((near, high), (far, lower)) = (design.near, design.far);
    for suffix in lods.physical() {
        let (src, samples) = match suffix {
            "_hi" => (near, &high[..1]),
            "_mid" => (far, &lower[..lower.len().min(2)]),
            _ => (far, &lower[lower.len() - 1..]),
        };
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
                whole_wheel::hide_tyre(&mut model, size.outer, &reference)?;
            }
            let rim = sample.parts[0].iter().filter(|_| k != TYRE).map(|g| (g, false));
            let tyre = sample.parts[TYRE]
                .iter()
                .filter(|_| k != TYRE)
                .map(|g| (g, true));
            for (g, is_tyre) in rim.chain(tyre) {
                let id = (g.shader_index, is_tyre);
                let material = src
                    .drawable
                    .shaders
                    .get(id.0 as usize)
                    .ok_or("Wheel shader index")?;
                let mat_ov = material_overrides.and_then(|ov| {
                    let v_name = material.name.as_deref().unwrap_or("");
                    let diff = rageconv::convert::material_overrides::shader_tex_name(material, "DiffuseSampler");
                    let spec = rageconv::convert::material_overrides::shader_tex_name(material, "SpecSampler");
                    ov.find_for_shader(id.0 as usize, v_name, diff.as_deref(), spec.as_deref())
                        .filter(|m| m.has_edits())
                });
                let paint = if mat_ov.is_some_and(|o| o.color.is_some() || o.chrome == Some(true) || o.preset.as_deref() == Some("chrome")) {
                    RimPaint::Chrome
                } else if is_tyre {
                    whole_wheel::PAINT
                } else {
                    RimPaint::of(material)
                };
                if !ids.contains_key(&id) {
                    ids.insert(id, d.shaders.len() as i64);
                    let mut sh = if is_tyre {
                        whole_wheel::tyre_shader(name, &textures, &reference.sh, material, &mut used)?
                    } else {
                        shader(name, material, &reference.sh, &textures, &mut used)?
                    };
                    if let Some(ov) = mat_ov {
                        apply_wheel_override(name, material, is_tyre, paint, ov, &mut sh, &textures, &mut used)?;
                    }
                    d.shaders.push(sh);
                }
                let mut v = vertices(g, Units::new(size.outer, size.width()), &reference)?;
                paint.apply(&mut v);
                whole_wheel::encode(&mut model, v, g, ids[&id], &reference.formats)?;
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
    Ok(())
}
/// Converts a mod shop wheel that any car can wear. The game scales a rim to the wheels of the car, so one drawing fits
/// them all.
pub(super) fn shared_rim(
    vi: &Path,
    path: &Path,
    stem: &str,
    colour: RimColour,
    material_overrides: Option<&rageconv::convert::material_overrides::MaterialOverridesFile>,
) -> Result<(BTreeMap<String, Vec<u8>>, Value)> {
    let mut wheel = AddonWheel::load(path, stem)?;
    let count = super::rim_paint::recolour(&mut wheel.file.drawable.shaders, &wheel.textures, colour)?;
    println!("workshop:{stem} has {count} parts in {colour:?}");
    let lods = (&wheel.file, wheel.lods.as_slice());
    let design = Design { near: lods, far: lods };
    let mut textures: BTreeMap<_, _> =
        wheel.textures.iter().filter_map(|t| Some((t.name.as_ref()?.to_lowercase(), t.clone()))).collect();
    add_solids(stem, &mut textures);
    let mut report = json!({"resources":{},"hashes":{}});
    let mut files = BTreeMap::new();
    draw_part(vi, stem, stem, 0, &design, &textures, &mut report, &mut files, material_overrides)?;
    Ok((files, report))
}

/// Whether a mod shop wheel shows its face on this car. The joints of a few cars are turned around.
pub(super) fn wears_shared_rims(source: &Path, base: &str) -> Result<bool> {
    let f = rageconv::gta5::read_yft(source.join(format!("{base}.yft")))?.fragment;
    for wheel in LEFT_WHEELS {
        if outside(&f, wheel)? > 0. {
            return Ok(false);
        }
    }
    Ok(true)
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

/// Plain base-game textures a car may name without shipping them.
fn add_solids(name: &str, textures: &mut BTreeMap<String, Texture>) {
    for (texture, rgb) in SOLID_TEXTURES {
        textures
            .entry(texture.to_string())
            .or_insert_with(|| solid_texture(name, texture, rgb));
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
    assert!((stretched.width() - 1.2 * front.width()).abs() < 1e-6);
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
fn brakes_only_move_behind_deep_rims() {
    let inset = |hub: f32, spokes: f32| brake_inset([(hub, 0.04), (0.09, 0.06), (spokes, 0.14), (-0.1, 0.14)].into_iter());
    assert_eq!(inset(0.09, 0.13), 0.);
    // The part that sits deepest decides.
    assert!((inset(0.004, 0.13) - 0.065).abs() < 1e-6);
    assert!((inset(0.004, -0.05) - 0.125).abs() < 1e-6);
    // A rim that is open in the middle.
    assert_eq!(brake_inset([(0.13, 0.14)].into_iter()), 0.);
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
fn a_chrome_rim_is_not_converted_as_black_paint() -> Result<()> {
    let texture = |name: &str, texture: &str| ShaderParam {
        name: Some(name.into()),
        kind: "texture".into(),
        value: {
            let mut value = Dict::new();
            value.set("name", V::Str(texture.into()));
            V::Dict(value)
        },
        ..Default::default()
    };
    // The '67 Impala's rims, which only name pictures of the game.
    let material = |selector: [f32; 4], specular: &str| Shader {
        name: Some("vehicle_tire".into()),
        params: vec![
            texture("DiffuseSampler", "dinghyblack"),
            texture("BumpSampler", "blank_normal"),
            texture("SpecSampler", specular),
            ShaderParam {
                name: Some("matDiffuseColor".into()),
                value: V::Nd(NdArray::from_f32(vec![4], &selector)),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let reference = Shader { params: vec![ShaderParam { slot: Some(3), ..texture("", "") }], ..Default::default() };
    let mut textures = BTreeMap::new();
    add_solids("car", &mut textures);
    for (selector, specular, mirror) in [
        ([2., 5., 5., 0.], SHARED_SPECULAR, true),
        ([2., 4., 4., 0.], SHARED_SPECULAR, false),
        ([2., 5., 5., 0.], "vehicle_generic_tyrewall_spec", false),
    ] {
        let mut used = BTreeMap::new();
        let rim = shader("car", &material(selector, specular), &reference, &textures, &mut used)?;
        let bound = rim.params[0].value.get("key64").and_then(V::as_int);
        let map = used.values().find(|t| t.key64.map(i128::from) == bound);
        assert_eq!(map.is_some(), mirror, "{selector:?} {specular}");
        if let Some(map) = map {
            let pixels = rageconv::textures::decode::decode_rgba(&map.mips[0], 4, 4, map.dxgi_format).unwrap().data;
            assert!(pixels.chunks_exact(4).all(|p| p[0] == 255 && p[1] < 32 && p[2] >= 250), "{:?}", &pixels[..4]);
        }
    }
    Ok(())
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
fn a_wheel_is_drawn_at_the_size_of_its_source() {
    // [tyre radius, tyre width]: a normal car, a donk, a wide rear wheel and a narrow classic.
    for [outer, width] in [[0.337f64, 0.29], [0.494, 0.314], [0.486, 0.38], [0.46, 0.16]] {
        let units = Units::new(outer, width);
        let rim = outer * whole_wheel::RIM_SHARE;
        let [half_width, _, half_height] = whole_wheel::HALF_BOX;
        // What the game does: x by the width over the box's, y and z by the rim radius over half the box's height.
        let drawn = |x: f64, r: f64| {
            let (x, r) = (x as f32 / units.along, r as f32 / units.across);
            [f64::from(x) * width / (2. * half_width), f64::from(r) * rim / half_height]
        };
        let [x, r] = drawn(0.1, outer);
        assert!((x - 0.1).abs() < 1e-6 && (r - outer).abs() < 1e-6);
        // Native tyres have their tread at 0.664.
        assert!((outer as f32 / units.across - 0.664).abs() < 0.005);
    }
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
