//! The car's own tyre, drawn by its rim part.
//!
//! The game draws a rim and a tyre as separate parts and sizes each by itself. It centres the tyre on the joint and
//! reshapes its sidewall, which only fits the game's own tyres. So the source's tyre is part of the rim mesh: whatever
//! size the game gives the part, rim and tyre keep the proportions of the source. The tyre part stays in place for the
//! game, but draws nothing that can be seen.
use super::{
    assemblies::*,
    rim_paint::{gloss, tones, RimPaint, Surface},
    *,
};
use rageconv::{
    geometry::vertexblock as vb,
    ir::*,
    textures::solid::solid_texture,
    value::{NdArray, Value as V},
};

/// The rim radius to register, as a share of the tyre's. In game a rim part came out at about three quarters of
/// the tyre when 0.985 was registered, and cars registered near this share are drawn right. `wheels::RIM_STEP` is the
/// game's own part for exactly this share, so the record and the recipe say the same. The mesh is made larger by
/// the inverse, which puts a tyre's tread near 0.67 of the mesh, where native tyres have it (0.664).
pub(super) const RIM_SHARE: f64 = 0.75;
/// Where the unseen tyre triangles are, as a share of the tyre's radius: inside the rubber, under the tread.
const HIDDEN: f32 = 0.95;
/// Half the box of a native rim: x is in units of twice the wheel's width, y and z of its diameter.
pub(super) const HALF_BOX: [f64; 3] = [0.25, 0.5, 0.5];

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
    /// The finish map of a source material.
    fn finish(&self, src: &Shader, tyre: bool) -> Result<Texture> {
        let name = texture_name(src, &["DiffuseSampler", "DiffuseTex"]).unwrap_or_default();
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
        surface.finish_map(self.model, colour, PAINT, spec)
    }
    fn shader(
        &self,
        src: &Shader,
        tyre: bool,
        used: &mut BTreeMap<String, Texture>,
    ) -> Result<Shader> {
        let mut sh = neutral(self.reference);
        let map = self.finish(src, tyre)?;
        bind_texture(&mut sh, FINISH_SLOTS, map.key64, map.name_hash);
        used.insert(map.name.clone().unwrap_or_default(), map);
        for p in src.params.iter().filter(|p| p.kind == "texture") {
            let Some(slots) = p.name.as_deref().and_then(texture_slots) else {
                continue;
            };
            let name = p.value.get("name").and_then(V::as_str).map(str::to_lowercase);
            if let Some((t, name)) = name.and_then(|n| Some((self.textures.get(&n)?, n))) {
                bind_texture(&mut sh, slots, t.key64, t.name_hash);
                used.entry(name).or_insert_with(|| t.clone());
            }
        }
        Ok(sh)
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
    materials.shader(src, true, used)
}
/// Fills a tyre part with triangles that cannot be seen, for a wheel whose tyre is in the rim part.
pub(super) fn hide_tyre(m: &mut Model, outer: f64, refs: &Reference) -> Result<()> {
    let g = unseen(outer);
    let mut v = prepare(&g, g.vertices.positions.to_f32())?;
    let n = v.count();
    // The triangles all follow the native tyre's first vertex, so nothing pulls them apart.
    let first = |a: &Option<NdArray>| {
        a.as_ref().map(|a| {
            let stride = a.data.len() / a.len();
            let mut out = a.clone();
            out.data = a.data[..stride].repeat(n);
            out.shape[0] = n;
            out
        })
    };
    v.blend_indices = first(&refs.mesh.blend_indices);
    v.blend_weights = first(&refs.mesh.blend_weights);
    v.colors = refs.mesh.colors.iter().map(|c| c.as_ref().map(|a| most_common_row(a, n))).collect();
    encode(m, v, &g, 0, &refs.formats)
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

/// Adds a part of a wheel to a model, in the game's vertex layout.
pub(super) fn encode(m: &mut Model, v: VertexData, g: &Geometry, shader: i64, formats: &V) -> Result<()> {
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

#[test]
fn the_unseen_tyre_stays_inside_the_rubber() {
    let g = unseen(0.49);
    for p in g.vertices.positions.as_f64_vec().chunks_exact(3) {
        let r = p[1].hypot(p[2]);
        assert!(p[0] >= 0. && p[0] < 0.002);
        assert!(r > 0.94 / 2. && r < 0.96 / 2.);
    }
    assert_eq!(g.indices.len(), 24);
}
