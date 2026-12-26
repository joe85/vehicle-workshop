//! The colour of a lamp that is a copy of its lens, while it is off.
//!
//! Such a lens is clear, so GTA V shows what lies behind it, usually the housing of the lamp (see `lenses`). The copy hides
//! the housing and takes its colour instead. Without one it would be plain white.
use super::lamp_glass::{is_glass, is_solid, SAME_PLACE};
use super::lamps::{both_sides, is_lamp, places_on, seen_from_behind, MOST};
use super::lenses::{source, strip};
use super::signals::{is_front_joint, Point};
use super::squares::{middle, Squares};
use crate::gta6::lamp_lenses::{dominant, rows3_f32, tris, Pixels};
use crate::ir::{Bone, Drawable, Geometry, Lod, Shader, ShaderParam, Texture};
use crate::materials::finish::{linear, srgb};
use crate::materials::mapping::texture_driven;
use crate::textures::glass_picture::flat;
use crate::textures::material_colour::{copy_name, named_copy, PAINT};
use crate::textures::{shared_windows, solid};
use crate::value::{Dict, Value};
use std::collections::{BTreeMap, HashMap};

/// Name of the pictures made here, before their colour.
const PICTURE: &str = "lamp_lens";
/// Parameter of a GTA V material with its picture.
const DIFFUSE: &str = "DiffuseSampler";

/// A triangle with its texture coordinates and material.
struct Face {
    corners: [Point; 3],
    uvs: [[f32; 2]; 3],
    shader: usize,
}

impl Face {
    /// Texture coordinates at the place with these shares of the corners.
    fn uv(&self, shares: [f32; 3]) -> [f32; 2] {
        [0, 1].map(|k| shares.iter().zip(&self.uvs).map(|(s, uv)| s * uv[k]).sum())
    }

    /// The same triangle on a car that is turned round, so that its front is seen from behind.
    fn turned(&self) -> Self {
        Self { corners: self.corners.map(|[x, y, z]| [-x, -y, z]), ..*self }
    }
}

fn faces(g: &Geometry) -> impl Iterator<Item = Face> {
    let points = rows3_f32(&g.vertices.positions);
    let uvs = g.vertices.uvs.first().and_then(Option::as_ref).map(|uv| uv.to_f32()).unwrap_or_default();
    let uv = move |i: usize| [0, 1].map(|k| uvs.get(2 * i + k).copied().unwrap_or(0.));
    let shader = usize::try_from(g.shader_index).unwrap_or(usize::MAX);
    tris(&g.indices).into_iter().map(move |f| Face { corners: f.map(|i| points[i]), uvs: f.map(&uv), shader })
}

/// Name of the picture of a material that has no paint.
fn picture_name(shader: &Shader) -> Option<String> {
    let param = |name: &str| shader.params.iter().find(|p| p.name.as_deref() == Some(name)).map(|p| &p.value);
    let selector = param("matDiffuseColor").and_then(Value::as_nd).map(|v| v.as_f64_vec()).unwrap_or_default();
    let painted = selector.first().is_some_and(|v| *v >= PAINT) && !texture_driven(&selector);
    (!painted).then(|| param(DIFFUSE)?.get("name")?.as_str().map(str::to_lowercase)).flatten()
}

struct Pictures<'a> {
    shaders: &'a [Shader],
    textures: &'a [Texture],
    decoded: HashMap<usize, Option<Pixels>>,
}

impl Pictures<'_> {
    /// Colour (linear) and opacity of a material. None for paint and for a picture that does not come with the car.
    fn at(&mut self, shader: usize, uv: [f32; 2]) -> Option<([f32; 3], f32)> {
        let (shaders, textures) = (self.shaders, self.textures);
        let pixels = self.decoded.entry(shader).or_insert_with(|| {
            let name = picture_name(shaders.get(shader)?)?;
            let own = textures.iter().find(|t| t.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(&name)));
            match own {
                Some(picture) => Pixels::decode(picture),
                None if name == shared_windows::NAME => Pixels::decode(&shared_windows::picture()),
                None => solid::solid_colour(&name).and_then(|[r, g, b]| Pixels::decode(&flat([r, g, b, u8::MAX]))),
            }
        });
        let [colour @ .., opacity] = pixels.as_ref()?.at(uv);
        Some((colour.map(linear), f32::from(opacity) / 255.))
    }

    /// The colour (linear) that shows at the middle of a lamp at the rear.
    fn seen_at(&mut self, lamp: &Face, others: &Squares<Face>) -> Option<[f32; 3]> {
        if let Some(own) = self.shaders.get(lamp.shader).and_then(strip) {
            return self.at(own, lamp.uv([1. / 3.; 3])).map(|x| x.0);
        }
        let place @ [x, y, z] = middle(&lamp.corners);
        let behind = |face: &&Face| {
            let shares = places_on(&face.corners, x, z)?;
            let depth: f32 = shares.iter().zip(&face.corners).map(|(s, p)| s * p[1]).sum();
            (depth > y + SAME_PLACE).then_some((depth, face.shader, face.uv(shares)))
        };
        let mut layers: Vec<_> = others.at(place).iter().filter_map(behind).collect();
        layers.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut colour, mut light) = ([0.; 3], 1.);
        for (_, shader, uv) in layers {
            let layer = self.at(shader, uv);
            let is_solid = self.shaders[shader].draw_bucket == 0;
            let (own, opacity) = match layer {
                Some((own, _)) if is_solid => (own, 1.),
                Some(glass) => glass,
                None if is_solid => return None,
                None => continue,
            };
            colour = [0, 1, 2].map(|k| colour[k] + light * opacity * own[k]);
            if is_solid {
                return Some(colour);
            }
            light *= 1. - opacity;
        }
        None
    }
}

/// The lamp of a geometry that is a copy of a lens: one name for both sides of the car, and whether it is looked at from
/// ahead of the car.
fn lamp(g: &Geometry, shaders: &[Shader], bones: &[Bone]) -> Option<(String, bool)> {
    source(shaders.get(usize::try_from(g.shader_index).ok()?)?)?;
    let slot = *dominant(&g.vertices).0.first()?;
    let bone = usize::try_from(*g.bone_palette.as_ref()?.get(slot)?).ok()?;
    let name = bones.get(bone)?.name.to_ascii_lowercase();
    Some((both_sides(&name), is_front_joint(&name)))
}

/// The average colour (sRGB) of each lamp, when most of it is known.
fn colours(
    level: &Lod,
    shaders: &[Shader],
    bones: &[Bone],
    textures: &[Texture],
) -> BTreeMap<(String, usize), [u8; 3]> {
    let geometries = || level.models.iter().flat_map(|m| &m.geometries);
    let mut lamps: BTreeMap<(String, usize), (bool, Vec<Face>)> = BTreeMap::new();
    for g in geometries() {
        if let Some((name, ahead)) = lamp(g, shaders, bones) {
            let entry = lamps.entry((name, g.shader_index as usize)).or_insert((ahead, vec![]));
            entry.1.extend(faces(g).map(|f| if ahead { f.turned() } else { f }));
        }
    }
    let is_layer = |g: &&Geometry| {
        (is_solid(shaders, g) || is_glass(shaders, g) || is_lamp(shaders, g)) && lamp(g, shaders, bones).is_none()
    };
    let others: Vec<Face> = geometries().filter(is_layer).flat_map(faces).collect();
    let side = |ahead: bool| {
        let turn = |f: &Face| if ahead { f.turned() } else { Face { ..*f } };
        // The side of a part that faces away is not drawn.
        others.iter().map(turn).filter(|f| seen_from_behind(&f.corners) > 0.).collect::<Vec<_>>()
    };
    let others = [false, true].map(side);
    let middles = |ahead: bool| {
        lamps.values().filter(move |l| l.0 == ahead).flat_map(|l| &l.1).map(|f| middle(&f.corners)).collect::<Vec<_>>()
    };
    let others = [false, true].map(|a| Squares::new(middles(a), &others[usize::from(a)], |f| &f.corners, 0.));
    let mut pictures = Pictures { shaders, textures, decoded: HashMap::new() };
    let mut colour = |(ahead, faces): (bool, Vec<Face>)| {
        let (mut all, mut known, mut sum) = (0., 0., [0.; 3]);
        for face in faces {
            let surface = seen_from_behind(&face.corners).max(0.);
            all += surface;
            if let Some(colour) = pictures.seen_at(&face, &others[usize::from(ahead)]).filter(|_| surface > 0.) {
                known += surface;
                sum = [0, 1, 2].map(|k| sum[k] + surface * colour[k]);
            }
        }
        (known > MOST * all).then(|| sum.map(|v| srgb(v / known)))
    };
    lamps.into_iter().filter_map(|(key, lamp)| Some((key, colour(lamp)?))).collect()
}

/// Gives the lamps that are a copy of their lens the colour of what lies behind it, as a picture. `model` is the name of
/// the car. Returns the names of the lamps and their colours.
pub(super) fn colour_lamps(d: &mut Drawable, textures: &mut Vec<Texture>, model: &str) -> Vec<(String, [u8; 3])> {
    let Some(bones) = d.skeleton.as_ref().map(|s| s.bones.clone()) else { return vec![] };
    let Drawable { lods, shaders, .. } = d;
    // The highest level decides, the others only follow it.
    let has_lamps = |l: &&Lod| l.models.iter().flat_map(|m| &m.geometries).any(|g| lamp(g, shaders, &bones).is_some());
    let Some(level) = lods.iter().flatten().find(has_lamps) else { return vec![] };
    let colours = colours(level, shaders, &bones, textures);
    let mut coloured: HashMap<(usize, String), i64> = HashMap::new();
    for g in lods.iter_mut().flatten().flat_map(|l| &mut l.models).flat_map(|m| &mut m.geometries) {
        let Some((name, _)) = lamp(g, shaders, &bones) else { continue };
        let plain = g.shader_index as usize;
        let Some([red, green, blue]) = colours.get(&(name, plain)).copied() else { continue };
        let picture = copy_name(PICTURE, &format!("{red:02x}{green:02x}{blue:02x}"));
        g.shader_index = *coloured.entry((plain, picture.clone())).or_insert_with(|| {
            if !textures.iter().any(|t| t.name.as_ref() == Some(&picture)) {
                textures.push(named_copy(flat([red, green, blue, u8::MAX]), model, &picture));
            }
            let mut sampler = Dict::new();
            sampler.set("name", picture);
            let param = ShaderParam { name: Some(DIFFUSE.into()), value: Value::Dict(sampler), ..Default::default() };
            shaders.push(Shader { params: vec![param], ..shaders[plain].clone() });
            shaders.len() as i64 - 1
        });
    }
    colours.into_iter().map(|((name, _), colour)| (name, colour)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::signals::tests::{car, lamps_of};
    use crate::convert::signals::{place_signals, Beams};
    use crate::value::NdArray;

    const JOINT: i64 = 4;
    /// The three materials that `car` does not have.
    const LENS: i64 = 1;
    const HOUSING: i64 = 2;
    const PAINTED: i64 = 3;

    /// Material with a picture of one colour and opacity, and its `matDiffuseColor`.
    fn material(name: &str, bucket: i64, picture: &str, selector: [f32; 3]) -> Shader {
        let mut sampler = Dict::new();
        sampler.set("name", picture);
        let param = |name: &str, value| ShaderParam { name: Some(name.into()), value, ..Default::default() };
        let selector = Value::Nd(NdArray::from_f32(vec![3], &selector));
        let params = vec![param(DIFFUSE, Value::Dict(sampler)), param("matDiffuseColor", selector)];
        Shader { name: Some(name.into()), draw_bucket: bucket, params, ..Default::default() }
    }

    /// The colour of the lamp for a lens on this joint with these things around it: (material, distance behind it, width).
    fn colour(joint: &str, lens: [u8; 4], around: &[(i64, f32, f32)]) -> Option<[u8; 3]> {
        let ahead = joint.starts_with("indicator_l") && joint.ends_with('f');
        let place = |behind: f32| [-0.6, if ahead { 2.3 - behind } else { behind - 2.3 }, 0.5];
        // A brake lamp, so that the other lamps can be missing.
        let parts = [(0, 9, [-0.7, -2.3, 0.6], 0.1, 0.02), (JOINT, 255, place(0.), 0.05, 0.05)];
        let around_parts = around.iter().map(|&(_, behind, width)| (0, 255, place(behind), width, 0.05));
        let mut frag = car(&parts.into_iter().chain(around_parts).collect::<Vec<_>>());
        let d = &mut frag.drawable;
        d.skeleton.as_mut().unwrap().bones[JOINT as usize].name = joint.into();
        d.shaders.push(material("vehicle_vehglass", 1, "Lens", [1.; 3]));
        d.shaders.push(material("vehicle_mesh", 0, "housing", [2., 5., 5.]));
        d.shaders.push(material("vehicle_paint1", 0, "housing", [2., 1., 1.]));
        let geometries = &mut d.lods[0].as_mut().unwrap().models[0].geometries;
        let materials = [LENS].into_iter().chain(around.iter().map(|a| a.0));
        geometries[1..].iter_mut().zip(materials).for_each(|(g, material)| {
            g.shader_index = material;
            if ahead {
                g.indices = NdArray::from_u32(vec![2, 3], &[0, 2, 1, 0, 3, 2]);
            }
        });
        place_signals(&mut frag, Beams::LowAndHigh).unwrap();
        let named = |name: &str, pixel| Texture { name: Some(name.into()), ..flat(pixel) };
        let mut textures = vec![named("lens", lens), named("Housing", [180, 176, 170, 0])];
        let colours = colour_lamps(&mut frag.drawable, &mut textures, "car");
        let lamp = frag.drawable.lods[0].as_ref().unwrap().models[0].geometries.last().unwrap();
        assert_eq!(lamps_of(&frag).last().unwrap().0, joint);
        let shader = &frag.drawable.shaders[lamp.shader_index as usize];
        assert_eq!(source(shader), Some(0));
        let [(name, colour)] = &colours[..] else {
            assert!(colours.is_empty() && shader.params.is_empty() && textures.len() == 2);
            return None;
        };
        assert_eq!(*name, both_sides(joint));
        let picture = textures.last().unwrap();
        assert_eq!(picture_name(shader), picture.name);
        assert_eq!(picture.mips[0][..4], [colour[0], colour[1], colour[2], 255]);
        Some(*colour)
    }

    #[test]
    fn a_lamp_has_the_colour_of_what_is_behind_its_lens() {
        const CLEAR: [u8; 4] = [255, 255, 255, 42];
        const GREY: Option<[u8; 3]> = Some([180, 176, 170]);
        for joint in ["reversinglight_l", "indicator_lf"] {
            assert_eq!(colour(joint, CLEAR, &[(HOUSING, 0.02, 0.05)]), GREY, "{joint}");
            // The first solid part counts, and nothing in front of the lamp.
            assert_eq!(colour(joint, CLEAR, &[(PAINTED, 0.04, 0.05), (HOUSING, 0.02, 0.05)]), GREY);
            // Paint can have any colour, and there is nothing behind most of the last one.
            assert_eq!(colour(joint, CLEAR, &[(PAINTED, 0.01, 0.05), (HOUSING, 0.02, 0.05)]), None);
            assert_eq!(colour(joint, CLEAR, &[(HOUSING, 0.02, 0.01)]), None);
            assert_eq!(colour(joint, CLEAR, &[]), None);
        }
    }

    #[test]
    fn a_strip_keeps_its_own_colour() {
        let mut frag = car(&[(0, 9, [-0.7, -2.3, 0.6], 0.1, 0.02), (JOINT, 255, [-0.6, -2.3, 0.5], 0.05, 0.05)]);
        let d = &mut frag.drawable;
        d.skeleton.as_mut().unwrap().bones[JOINT as usize].name = "brakelight_m".into();
        d.shaders.push(material("vehicle_mesh", 0, "black", [2., 5., 5.]));
        d.lods[0].as_mut().unwrap().models[0].geometries[1].shader_index = 1;
        place_signals(&mut frag, Beams::LowAndHigh).unwrap();
        let colours = colour_lamps(&mut frag.drawable, &mut vec![], "car");
        assert_eq!(colours, [("brakelight_m".into(), [0; 3])]);
    }
}
