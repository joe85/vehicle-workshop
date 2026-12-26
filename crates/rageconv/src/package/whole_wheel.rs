//! The car's own wheel, rim and tyre together, as one rim part.
//!
//! The game draws a rim and a tyre as separate parts and sizes each by itself. It reshapes the tyre's sidewall
//! for its own tyres only, so an oversized rim with a thin tyre cannot be matched with a native tyre. Here the
//! source's tyre is part of the rim mesh. Whatever size the game gives the part, rim and tyre keep the
//! proportions of the source. The tyre part stays in place for the game, but draws nothing that can be seen.
use super::{
    assemblies::*,
    rim_paint::{gloss, tones, RimPaint, Surface},
    *,
};

use rageconv::{
    geometry::vertexblock as vb,
    gta6::synth::Gta6Synthesizer,
    ir::*,
    materials::shadergroup as sg,
    value::{Dict, NdArray, Value as V},
};

/// The rim radius to register, as a share of the tyre's. In game a rim part came out at about three quarters of
/// the tyre when 0.985 was registered, and cars registered near this share are drawn right. `wheels::RIM_STEP` is the
/// game's own part for exactly this share, so the record and the recipe say the same. The mesh is made larger by
/// the inverse, which puts a tyre's tread near 0.67 of the mesh, where native tyres have it (0.664).
pub(super) const RIM_SHARE: f64 = 0.75;
/// Two axles whose meshes differ by less than this many metres share one wheel.
const SAME: f64 = 0.001;
/// The rim bone that no wheel damage moves. All of a wheel follows it, so nothing in it can shift apart.
const BONE: &str = "rim_non_dmg_lf";
/// Where the unseen tyre triangles are, as a share of the tyre's radius: inside the rubber, under the tread.
const HIDDEN: f32 = 0.95;
/// Half the box of a native wheel part: x is in units of twice the wheel's width, y and z of its diameter.
pub(super) const HALF_BOX: [f64; 3] = [0.25, 0.5, 0.5];

/// How the game will size one axle: registered tyre radius, width and rim radius.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fit {
    outer: f64,
    width: f64,
    rim: f64,
}
impl Fit {
    fn new([outer, width]: [f64; 2]) -> Self {
        Self {
            outer,
            width,
            rim: outer * RIM_SHARE,
        }
    }
    /// Mesh units per metre along the axle and across it. The part is drawn at 2 x width and rim / half box.
    fn units(self) -> [f64; 2] {
        [1. / (2. * self.width), HALF_BOX[2] / self.rim]
    }
}

/// Height over the axle of each axle's collision shapes, the number the game takes as the tyre's radius. Shapes are
/// not always round, and the registered radius is their larger half.
fn heights(f: &Fragment) -> [Option<f64>; 2] {
    let bones = f.drawable.skeleton.as_ref().map_or(&[][..], |s| &s.bones);
    let kids = f.bound.as_ref().map_or(&[][..], |b| &b.children);
    let of = |name: &str| {
        let tag = bones.iter().find(|b| b.name.eq_ignore_ascii_case(name))?.tag;
        let at = f.children.iter().position(|c| c.bone_tag == tag)?;
        let top = kids.get(at)?.extras.get("box_max")?.as_nd()?.as_f64_vec();
        top.get(2).copied().filter(|z| z.is_finite() && *z > 0.)
    };
    [["wheel_lf", "wheel_rf"], ["wheel_lr", "wheel_rr"]]
        .map(|[l, r]| Some((of(l)? + of(r)?) / 2.))
}

type Lods<'a> = Vec<&'a Lod>;
/// The wheel meshes of the front and rear left wheel, highest detail first.
fn meshes(f: &Fragment) -> Result<[Option<Lods<'_>>; 2]> {
    let bones = &f.drawable.skeleton.as_ref().ok_or("No wheel rig")?.bones;
    if !["wheel_lf", "wheel_rf", "wheel_lr", "wheel_rr"]
        .iter()
        .all(|k| bones.iter().any(|b| b.name.eq_ignore_ascii_case(k)))
    {
        return Err("Missing wheel pairs".into());
    }
    let of = |bone: &str| {
        f.children.iter().find_map(|c| {
            let b = bones.iter().find(|b| b.tag == c.bone_tag)?;
            if !b.name.eq_ignore_ascii_case(bone) {
                return None;
            }
            let lods = &c.drawable.as_ref()?.lods;
            let lods: Lods = lods
                .iter()
                .flatten()
                .filter(|l| l.models.iter().any(|m| !m.geometries.is_empty()))
                .collect();
            (!lods.is_empty()).then_some(lods)
        })
    };
    Ok([of("wheel_lf"), of("wheel_lr")])
}
fn pieces(l: &Lod) -> impl Iterator<Item = &Geometry> {
    l.models
        .iter()
        .flat_map(|m| &m.geometries)
        .filter(|g| g.vertices.count() > 0 && !g.indices.is_empty())
}
/// Smallest and largest x, and smallest and largest distance from the axle.
fn extent(g: &Geometry) -> [f64; 4] {
    g.vertices.positions.as_f64_vec().chunks_exact(3).fold(
        [f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, 0.],
        |[a, b, c, d], p| {
            let r = p[1].hypot(p[2]);
            [a.min(p[0]), b.max(p[0]), c.min(r), d.max(r)]
        },
    )
}
/// Extent of a whole wheel.
fn whole(l: &Lod) -> [f64; 4] {
    pieces(l).map(extent).fold(
        [f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, 0.],
        |[a, b, c, d], [e, f, g, h]| [a.min(e), b.max(f), c.min(g), d.max(h)],
    )
}
fn same_mesh(a: &Lod, b: &Lod) -> bool {
    let (a, b): (Vec<_>, Vec<_>) = (pieces(a).collect(), pieces(b).collect());
    a.len() == b.len()
        && a.iter().zip(&b).all(|(a, b)| {
            let (x, y) = (
                a.vertices.positions.as_f64_vec(),
                b.vertices.positions.as_f64_vec(),
            );
            x.len() == y.len() && x.iter().zip(&y).all(|(x, y)| (x - y).abs() <= SAME)
        })
}
/// Lip minus hub, along the axle. The rear slot draws this sign the other way from the front slot.
fn face_dir(l: &Lod) -> f64 {
    let outer = whole(l)[3];
    let (mut lip, mut hub) = ((0., 0usize), (0., 0usize));
    for g in pieces(l) {
        for p in g.vertices.positions.as_f64_vec().chunks_exact(3) {
            let r = p[1].hypot(p[2]);
            if r > 0.90 * outer {
                lip.0 += p[0];
                lip.1 += 1;
            } else if r < 0.25 * outer {
                hub.0 += p[0];
                hub.1 += 1;
            }
        }
    }
    let mean = |(sum, n): (f64, usize)| if n == 0 { 0. } else { sum / n as f64 };
    mean(lip) - mean(hub)
}
fn mirror_x(v: &mut VertexData) {
    let flip = |a: &NdArray, stride: usize| {
        let mut data = a.to_f32();
        for row in data.chunks_exact_mut(stride) {
            row[0] = -row[0];
        }
        NdArray::from_f32(a.shape.clone(), &data)
    };
    v.positions = flip(&v.positions, 3);
    if let Some(n) = v.normals.clone() {
        v.normals = Some(flip(&n, 3));
    }
    if let Some(t) = v.tangents.clone() {
        let stride = t.size() / v.count();
        v.tangents = Some(flip(&t, stride));
    }
    let count = v.count();
    for (_, t) in &mut v.extra_tangents.0 {
        let stride = t.size() / count;
        *t = flip(t, stride);
    }
}
fn reverse_winding(indices: &NdArray) -> NdArray {
    if indices.dtype == rageconv::value::DType::U32 {
        let mut i = indices.to_u32();
        for tri in i.chunks_exact_mut(3) {
            tri.swap(1, 2);
        }
        NdArray::from_u32(indices.shape.clone(), &i)
    } else {
        let mut i = indices.to_u16();
        for tri in i.chunks_exact_mut(3) {
            tri.swap(1, 2);
        }
        NdArray::from_u16(indices.shape.clone(), &i)
    }
}
fn texture_name(s: &Shader, names: &[&str]) -> Option<String> {
    s.params
        .iter()
        .find(|p| p.kind == "texture" && p.name.as_deref().is_some_and(|n| names.contains(&n)))?
        .value
        .get("name")
        .and_then(V::as_str)
        .map(str::to_lowercase)
}

/// Every part takes the same bright metal, darkened by its texture. The paint that follows the car's wheel colour would
/// take the native donor's, which is often black: gold wire spokes came out black in the game.
pub(super) const PAINT: RimPaint = RimPaint::Chrome;

struct Materials<'a> {
    model: &'a str,
    textures: &'a BTreeMap<String, Texture>,
    reference: &'a Shader,
}
impl Materials<'_> {
    /// The finish map of a source material, and what it was made from.
    fn finish(&self, src: &Shader, tyre: bool) -> Result<(Texture, Surface, Value)> {
        let name = texture_name(src, &["DiffuseSampler", "DiffuseTex"]).unwrap_or_default();
        let shipped = self.textures.contains_key(&name) || name == SHARED_SPECULAR;
        let stand_in;
        let colour = match self.textures.get(&name) {
            Some(t) => t,
            None if name == SHARED_SPECULAR => self.textures.get("white").ok_or("No white")?,
            // Base-game rubber the car does not ship.
            None if Surface::of(&name, 1., tyre) == Surface::Rubber => {
                stand_in = solid_texture(self.model, "rubber", [28; 3]);
                &stand_in
            }
            // Packs may name base-game textures, or none. The part keeps its shape with a plain finish.
            None => {
                stand_in = solid_texture(self.model, "plain", plain(&name));
                &stand_in
            }
        };
        let mean = tones(colour)?.0;
        let surface = Surface::of(&name, mean, tyre);
        let spec = texture_name(src, &["SpecSampler", "SpecularTex"])
            .and_then(|n| self.textures.get(&n))
            .map(gloss)
            .transpose()?;
        let map = surface.finish_map(self.model, colour, PAINT, spec)?;
        let note = json!({"colour": name, "brightness": mean, "gloss": spec,
            "paint": format!("{PAINT:?}"), "surface": format!("{surface:?}"), "shipped": shipped});
        Ok((map, surface, note))
    }
    fn shader(
        &self,
        src: &Shader,
        tyre: bool,
        used: &mut BTreeMap<String, Texture>,
    ) -> Result<(Shader, Value)> {
        let mut sh = neutral(self.reference);
        let (map, _, note) = self.finish(src, tyre)?;
        bind_texture(&mut sh, FINISH_SLOTS, map.key64, map.name_hash);
        used.insert(map.name.clone().unwrap_or_default(), map);
        for p in src.params.iter().filter(|p| p.kind == "texture") {
            let Some(slots) = p.name.as_deref().and_then(texture_slots) else {
                continue;
            };
            let name = p.value.get("name").and_then(V::as_str).map(str::to_lowercase);
            if let Some((name, t)) = name.and_then(|n| Some((self.textures.get(&n)?, n))).map(|(t, n)| (n, t)) {
                bind_texture(&mut sh, slots, t.key64, t.name_hash);
                used.entry(name).or_insert_with(|| t.clone());
            }
        }
        Ok((sh, note))
    }
}

/// A rubber material on the native rim's shader, for a source tyre that is drawn by the rim part.
pub(super) fn tyre_shader(
    model: &str,
    textures: &BTreeMap<String, Texture>,
    reference: &Shader,
    src: &Shader,
    used: &mut BTreeMap<String, Texture>,
) -> Result<Shader> {
    let materials = Materials { model, textures, reference };
    Ok(materials.shader(src, true, used)?.0)
}
/// Fills a tyre part with triangles that cannot be seen, for a wheel whose tyre is in the rim part.
pub(super) fn hide_tyre(m: &mut Model, outer: f64, refs: &Reference) -> Result<()> {
    let g = unseen(outer);
    encode(m, piece(&g, [1., 1.], refs, 0)?, &g, 0, &refs.formats)
}

/// The vertex of the native rim whose skin and masks every vertex takes: one that only follows `BONE`.
fn anchor(refs: &Reference) -> Result<usize> {
    let bone = refs
        .sk
        .bones
        .iter()
        .position(|b| b.name == BONE)
        .ok_or("No rigid rim bone")? as f64;
    let (Some(i), Some(w)) = (&refs.mesh.blend_indices, &refs.mesh.blend_weights) else {
        return Err("No rim skin".into());
    };
    let (i, w) = (i.as_f64_vec(), w.as_f64_vec());
    let full = w.iter().copied().fold(0., f64::max);
    i.chunks_exact(4)
        .zip(w.chunks_exact(4))
        .position(|(i, w)| i[0] == bone && w[0] == full && w[1..] == [0.; 3])
        .ok_or_else(|| "No rigid rim vertex".into())
}
fn piece(g: &Geometry, [along, across]: [f64; 2], refs: &Reference, anchor: usize) -> Result<VertexData> {
    let p: Vec<f32> = g
        .vertices
        .positions
        .as_f64_vec()
        .iter()
        .enumerate()
        .map(|(i, x)| (x * if i % 3 == 0 { along } else { across }) as f32)
        .collect();
    let mut v = prepare(g, p)?;
    let n = v.count();
    let row = |a: &Option<NdArray>| {
        a.as_ref().map(|a| {
            let stride = a.data.len() / a.len();
            let mut out = a.clone();
            out.data = a.data[anchor * stride..][..stride].repeat(n);
            out.shape[0] = n;
            out
        })
    };
    v.blend_indices = row(&refs.mesh.blend_indices);
    v.blend_weights = row(&refs.mesh.blend_weights);
    v.colors = refs
        .mesh
        .colors
        .iter()
        .map(|c| c.as_ref().map(|a| most_common_row(a, n)))
        .collect();
    Ok(v)
}

/// Eight one-millimetre triangles inside the tyre. The game keeps a tyre part it can load and size.
fn unseen(outer: f64) -> Geometry {
    let (mut p, mut t) = (vec![], vec![]);
    let s = (0.001 / outer) as f32 / 2.;
    for k in 0..8 {
        let a = std::f32::consts::FRAC_PI_4 * k as f32;
        let (y, z) = (a.cos() * HIDDEN / 2., a.sin() * HIDDEN / 2.);
        for [dx, dy, dz] in [[0., 0., 0.], [s, 0., 0.], [0., -z * 2. * s, y * 2. * s]] {
            p.extend([dx, y + dy, z + dz]);
        }
        t.extend([3 * k, 3 * k + 1, 3 * k + 2].map(|i| i as u16));
    }
    let n = p.len() / 3;
    let normals: Vec<f32> = p
        .chunks_exact(3)
        .flat_map(|p| {
            let r = p[1].hypot(p[2]);
            [0., p[1] / r, p[2] / r]
        })
        .collect();
    let uv: Vec<f32> = (0..n).flat_map(|i| [(i % 3 == 1) as u8 as f32, (i % 3 == 2) as u8 as f32]).collect();
    Geometry {
        vertices: VertexData {
            positions: NdArray::from_f32(vec![n, 3], &p),
            normals: Some(NdArray::from_f32(vec![n, 3], &normals)),
            uvs: vec![Some(NdArray::from_f32(vec![n, 2], &uv))],
            ..Default::default()
        },
        indices: NdArray::from_u16(vec![t.len()], &t),
        ..Default::default()
    }
}

fn model() -> Model {
    let mut m = Model {
        skinned: true,
        render_mask: 255,
        ..Default::default()
    };
    let mut info = Dict::new();
    info.set("skin_flag", V::Int(0x25));
    info.set("unk_16", V::Int(1));
    m.extras.set("gta6", V::Dict(info));
    m
}
fn encode(m: &mut Model, v: VertexData, g: &Geometry, shader: i64, formats: &V) -> Result<()> {
    use rageconv::geometry::encode::{encode_geometry, encode_in_pieces, EncodeOptions};
    let fmt = vb::layout_from_value(formats)?;
    let options = EncodeOptions {
        layout: Some(&fmt),
        palette_count: Some(15),
        ..Default::default()
    };
    let whole = Geometry {
        vertices: v,
        indices: g.indices.clone(),
        shader_index: shader,
        ..Default::default()
    };
    let mut run = |g: &Geometry| encode_geometry(&g.vertices, &g.indices, &options);
    for (piece, encoded) in encode_in_pieces(whole, &mut run, |e| e)? {
        m.geometries.push(Geometry {
            encoded: Some(Box::new(encoded)),
            ..piece
        });
    }
    Ok(())
}
/// A wheel drawable with the box of a native part, which is what the game divides by.
fn finish(mut d: Drawable, name: &str, used: BTreeMap<String, Texture>) -> Result<Vec<u8>> {
    d.bbox_min = Some(NdArray::from_f64(vec![3], &HALF_BOX.map(|x| -x)));
    d.bbox_max = Some(NdArray::from_f64(vec![3], &HALF_BOX));
    let mut stats = ConversionReport::default();
    let mut synth = Gta6Synthesizer::new(&mut stats, false).wheel(&d, &format!("{name}.#dr"))?;
    let textures: Vec<_> = used.into_values().collect();
    if !textures.is_empty() {
        rageconv::textures::embed::embed_textures(&mut synth.graph, &textures, true, None, "object")?;
    }
    let out = synth.build("canonical")?;
    let space = sg::Space::new(&out.cpu, &out.gpu);
    let group = sg::parse_shader_group(&space, q(&out.cpu, 16), "gta6")?;
    if group.shaders.len() != d.shaders.len() {
        return Err("Wheel shader count changed".into());
    }
    Ok(loose(0xb1, out.cpu, &out.gpu))
}

pub(super) fn generate(
    vi: &Path,
    name: &str,
    (high, low): (&Fragment, &Fragment),
    textures: &BTreeMap<String, Texture>,
    axles: Option<wheels::Axles>,
) -> Result<(BTreeMap<String, Vec<u8>>, Value)> {
    let [front, back] = meshes(high)?;
    let front = front.ok_or("No reusable wheel")?;
    let back = back.unwrap_or_else(|| front.clone());
    let [low_front, low_back] = meshes(low)?;
    let low_front = low_front.ok_or("No reusable wheel")?;
    let low_back = low_back.unwrap_or_else(|| low_front.clone());
    let size = [whole(front[0]), whole(back[0])];
    // FIX: leon4's front collision discs differ left to right, so the pack has no usable axle pair. Size that wheel from the visible mesh.
    let from_collision = axles.is_some();
    let axles = axles.unwrap_or_else(|| {
        [0, 1].map(|i| {
            let [x0, x1, _, outer] = size[i];
            [outer, x1 - x0]
        })
    });
    let heights = heights(high);
    let fits = [0, 1].map(|i| {
        let [radius, width] = axles[i];
        let outer = if from_collision {
            heights[i].unwrap_or(radius)
        } else {
            radius
        };
        Fit::new([outer, width])
    });
    for (s, f) in size.iter().zip(fits) {
        // The mesh has to be a wheel of about the size the car rolls on.
        if !(0.8..1.25).contains(&(s[3] / f.outer)) {
            return Err("The wheel's mesh and collision differ in size".into());
        }
    }
    // FIX: identical visible wheels were split when the rear collision disc was a different width, and a rear mesh that faces the same way as the front was drawn inside out.
    let shared = same_mesh(front[0], back[0]);
    let mirror_rear = !shared && face_dir(front[0]) * face_dir(back[0]) > 0.;
    let truck = size[0][3] - rim_radius(high, front[0]) > 0.235 * size[0][3];
    let templates = if truck {
        ["rim_truck_003", "tyre_truck_001"]
    } else {
        ["rim_muscle_030", "tyre_track_002"]
    };
    let refs = [reference(vi, templates[0], 0)?, reference(vi, templates[1], 1)?];
    let fixed = anchor(&refs[0])?;
    let materials = Materials {
        model: name,
        textures,
        reference: &refs[0].sh,
    };
    let mut files = BTreeMap::new();
    let mut report = json!({"resources":{},"hashes":{},"own_wheel_size":true,
        "whole_wheel":{"shared": shared, "bone": BONE, "mirror_rear": mirror_rear}});
    let sets = [("", front, low_front), ("_rear", back, low_back)];
    for (i, (axle, high_lods, low_lods)) in
        sets.into_iter().enumerate().take(if shared { 1 } else { 2 })
    {
        let fit = fits[i];
        let rim = format!("rim_{name}{axle}");
        let tyre = format!("tyre_{name}{axle}");
        let [x0, x1, _, outer] = size[i];
        report["resources"][&rim] = json!({"reference": templates[0],
            "measurements": [fit.rim, fit.outer, fit.width]});
        report["resources"][&tyre] = json!({"reference": templates[1]});
        let mut notes = BTreeMap::new();
        let mut order = vec![];
        let low_count = low_lods.len();
        for (suffix, src, samples) in [
            ("_hi", high, &high_lods[..1]),
            ("_mid", low, &low_lods[..low_count.min(2)]),
            ("", low, &low_lods[low_count - 1..]),
        ] {
            let mut d = Drawable {
                skeleton: Some(refs[0].sk.clone()),
                ..Default::default()
            };
            let mut unseen_tyre = Drawable {
                skeleton: Some(refs[1].sk.clone()),
                shaders: vec![neutral(&refs[1].sh)],
                ..Default::default()
            };
            let mut used = BTreeMap::new();
            let mut ids = HashMap::new();
            for (idx, sample) in samples.iter().enumerate() {
                let mut m = model();
                let tyres = tyre_pieces(sample);
                for (g, is_tyre) in pieces(sample).zip(tyres) {
                    let id = g.shader_index;
                    let source = src
                        .drawable
                        .shaders
                        .get(id as usize)
                        .ok_or("Wheel shader index")?;
                    if let std::collections::hash_map::Entry::Vacant(e) = ids.entry((id, is_tyre)) {
                        let (sh, note) = materials.shader(source, is_tyre, &mut used)?;
                        e.insert(d.shaders.len() as i64);
                        d.shaders.push(sh);
                        if suffix == "_hi" {
                            order.push(json!([id, is_tyre]));
                            notes.insert(format!("{id}{}", if is_tyre { " tyre" } else { "" }), note);
                        }
                    }
                    let mut v = piece(g, fit.units(), &refs[0], fixed)?;
                    PAINT.apply(&mut v);
                    let mut drawn = g.clone();
                    if mirror_rear && i == 1 {
                        mirror_x(&mut v);
                        drawn.indices = reverse_winding(&g.indices);
                    }
                    encode(&mut m, v, &drawn, ids[&(id, is_tyre)], &refs[0].formats)?;
                }
                let mut hidden = model();
                let g = unseen(fit.outer);
                let units = [1., 1.];
                encode(&mut hidden, piece(&g, units, &refs[1], 0)?, &g, 0, &refs[1].formats)?;
                let distance = match (suffix, idx) {
                    ("_hi", _) => 15.,
                    (_, 0) if samples.len() > 1 => 30.,
                    _ => 9998.,
                };
                for (d, m) in [(&mut d, m), (&mut unseen_tyre, hidden)] {
                    d.lods.push(Some(Lod {
                        models: vec![m],
                        distance,
                        ..Default::default()
                    }));
                }
            }
            for (stem, d, used) in [(&rim, d, used), (&tyre, unseen_tyre, BTreeMap::new())] {
                let id = format!("{stem}{suffix}");
                let data = finish(d, &id, used)?;
                let file = format!("{id}.zdr");
                report["hashes"][&file] = json!(digest(&data));
                files.insert(file, data);
            }
        }
        report["whole_wheel"][if i == 0 { "front" } else { "rear" }] = json!({
            "source": {"outer": outer, "width": x1 - x0, "x": [x0, x1],
                "rim": rim_radius(high, high_lods[0])},
            "registered": {"tyre": fit.outer, "width": fit.width, "rim": fit.rim},
            "materials": notes, "shaders": order,
        });
    }
    Ok((files, report))
}
/// Colour of a part whose texture is not in the pack.
fn plain(name: &str) -> [u8; 3] {
    if name.contains("black") {
        [12; 3]
    } else {
        [128; 3]
    }
}
#[test]
fn missing_textures_become_a_plain_finish() {
    assert_eq!(plain("dinghyblack"), [12; 3]);
    assert_eq!(plain("dub_logo2"), [128; 3]);
}

/// A finish as the converter writes it, for the preview.
pub(crate) struct Finish {
    pub width: usize,
    pub height: usize,
    /// Red metallic, green roughness, blue brightness.
    map: Vec<u8>,
    pub metallic: bool,
    pub roughness: f32,
    pub rubber: bool,
}
impl Finish {
    /// The brightness as an ordinary colour picture.
    pub fn rgba(&self) -> Vec<u8> {
        let gamma = |x: f32| ((x.powf(1. / 2.2)) * 255.).round() as u8;
        self.map
            .chunks_exact(4)
            .flat_map(|p| {
                let b = gamma(p[2] as f32 / 255.);
                [b, b, b, 255]
            })
            .collect()
    }
}
pub(crate) fn preview_finish(
    model: &str,
    f: &Fragment,
    textures: &BTreeMap<String, Texture>,
    shader: i64,
    tyre: bool,
) -> Result<Finish> {
    let src = f.drawable.shaders.get(shader as usize).ok_or("Wheel shader index")?;
    let materials = Materials {
        model,
        textures,
        reference: src,
    };
    let (t, surface, _) = materials.finish(src, tyre)?;
    let mip = t.mips.first().ok_or("Empty finish")?;
    let map = rageconv::textures::decode::decode_rgba(mip, t.width as usize, t.height as usize, t.dxgi_format)
        .map_err(|e| e.to_string())?
        .data;
    Ok(Finish {
        width: t.width as usize,
        height: t.height as usize,
        metallic: map[0] > 127,
        roughness: map[1] as f32 / 255.,
        rubber: surface == Surface::Rubber,
        map,
    })
}

/// Which pieces of a wheel are tyre, in the order of `pieces`.
fn tyre_pieces(l: &Lod) -> Vec<bool> {
    let spans: Vec<_> = pieces(l)
        .map(|g| {
            let [_, _, lo, hi] = extent(g);
            (lo as f32, hi as f32)
        })
        .collect();
    let outer = spans.iter().map(|s| s.1).fold(0., f32::max);
    let tyre = tyre_parts(&spans, outer);
    // A piece that also reaches the hub is a whole wheel in one mesh. Its texture decides what it looks like.
    tyre.into_iter()
        .zip(&spans)
        .map(|(t, s)| t && s.0 >= HUB_SHARE * outer)
        .collect()
}
/// Radius of the largest rim piece, for the report and the choice of template.
fn rim_radius(_: &Fragment, l: &Lod) -> f64 {
    pieces(l)
        .zip(tyre_pieces(l))
        .filter(|(_, tyre)| !tyre)
        .map(|(g, _)| extent(g)[3])
        .fold(0., f64::max)
}

#[test]
fn a_whole_wheel_is_drawn_at_the_size_of_its_source() {
    // [collision radius, collision width], mesh radius: a donk, a normal car and a wide rear wheel.
    for (axle, mesh) in [
        ([0.4913, 0.3137], 0.4941),
        ([0.337, 0.29], 0.338),
        ([0.5312, 0.3718], 0.486),
    ] {
        let fit = Fit::new(axle);
        assert!((fit.rim / fit.outer - 0.75).abs() < 1e-9, "not the share of the native step");
        let [along, across] = fit.units();
        // What the game does: x by twice the width, y and z by the rim radius over half the part's box.
        assert!((mesh * across * fit.rim / HALF_BOX[2] - mesh).abs() < 1e-9);
        assert!((0.1 * along * 2. * fit.width - 0.1).abs() < 1e-9);
        // A size taken from the tyre instead, with the rim at 0.5 and the tread at 0.664, agrees within 0.5 percent.
        assert!((mesh * across * fit.outer / 0.664 / mesh - 1.).abs() < 0.005);
    }
}

#[test]
fn the_unseen_tyre_stays_inside_the_rubber() {
    let g = unseen(0.49);
    let [x0, x1, r0, r1] = extent(&g);
    assert!(x0 >= 0. && x1 < 0.002);
    assert!(r0 > 0.94 / 2. && r1 < 0.96 / 2.);
    assert_eq!(g.indices.len(), 24);
}
