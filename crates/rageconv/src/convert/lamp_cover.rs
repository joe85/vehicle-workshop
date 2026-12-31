//! How much of the light of a lamp comes out through the glass in front of it.
//!
//! The game works out how bright a lamp is as if nothing covered it, because its own lamps have clear covers. Authors of
//! GTA V cars often draw dark glass over their lamps, sometimes in two layers that let only a tenth of the light through.
//! Such a lamp is too weak by day unless it gets as much more light as its glass takes away (see `lamps::glow_areas`).
use super::lamp_glass::{is_solid, SAME_PLACE};
use super::lamps::{places_on, seen_from_behind, GLOW_BONES, GLOW_FACES};
use super::signals::Point;
use super::squares::{middle, Squares};
use crate::gta6::lamp_lenses::{dominant, rows3_f32, source_texture, tris, Pixels};
use crate::ir::{Geometry, Lod, Shader, Texture};
use crate::textures::glass_picture::hidden_by;
use crate::value::Value;
use std::collections::HashMap;

/// Materials of lamp covers and windows.
const GLASS: [&str; 2] = ["standard_vehicle_alpha", "standard_vehicle_glass"];
/// Glass that lets less light through hides the lamp like a solid part. No lamp gets more extra light than this allows.
pub(super) const LEAST_LIGHT: f32 = 0.1;

/// A lamp triangle and its bone.
type LampFace = (usize, [Point; 3]);

/// Something in front of a lamp.
struct Cover {
    corners: [Point; 3],
    shader: usize,
    /// Texture coordinates and opacity of the corners. None for a solid part.
    glass: Option<[[f32; 3]; 3]>,
}

/// The opacity of the pictures on glass, by shader. A picture that does not come with the car is one of the game's own
/// clear ones.
struct Pictures<'a> {
    shaders: &'a [Shader],
    textures: &'a [Texture],
    decoded: HashMap<usize, Option<Pixels>>,
}

impl Pictures<'_> {
    fn opacity(&mut self, shader: usize, uv: [f32; 2]) -> f32 {
        let (shaders, textures) = (self.shaders, self.textures);
        let picture = self.decoded.entry(shader).or_insert_with(|| {
            let bound = shaders.get(shader)?.material.as_deref()?.texture("DiffuseTex").ok()?;
            let name = source_texture(bound)?;
            let own = |t: &&Texture| t.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(&name));
            Pixels::decode(textures.iter().find(own)?)
        });
        picture.as_ref().map_or(0., |p| f32::from(p.at(uv)[3]) / 255.)
    }

    /// Share of the light that comes through a cover at the place with these shares of its corners.
    fn light(&mut self, cover: &Cover, places: [f32; 3]) -> f32 {
        let Some(corners) = &cover.glass else { return 0. };
        let [u, v, opacity] = [0, 1, 2].map(|k| places.iter().zip(corners).map(|(s, c)| s * c[k]).sum::<f32>());
        1. - hidden_by(opacity * self.opacity(cover.shader, [u, v]))
    }
}

/// Surface of the visible parts of the lamps on each bone, and how much of it is left when the glass in front is taken
/// off. `ahead` tells which bones have a lamp that is looked at from the front of the car.
pub(super) fn lamp_light(
    level: &Lod,
    shaders: &[Shader],
    textures: &[Texture],
    ahead: impl Fn(usize) -> bool,
) -> HashMap<usize, [f32; 2]> {
    let geometries = || level.models.iter().flat_map(|m| &m.geometries);
    let (front, rear): (Vec<_>, Vec<_>) = geometries().flat_map(lamp_faces).partition(|(bone, _)| ahead(*bone));
    let mut pictures = Pictures { shaders, textures, decoded: HashMap::new() };
    let covers: Vec<Cover> = geometries().flat_map(|g| covers(g, shaders)).collect();
    let mut light = seen(&rear, &covers, &mut pictures);
    // The front of a car that is turned round is seen from behind.
    let turn = |corners: [Point; 3]| corners.map(|[x, y, z]| [-x, -y, z]);
    let front: Vec<_> = front.into_iter().map(|(bone, corners)| (bone, turn(corners))).collect();
    let covers: Vec<_> = covers.into_iter().map(|c| Cover { corners: turn(c.corners), ..c }).collect();
    light.extend(seen(&front, &covers, &mut pictures));
    light
}

fn lamp_faces(g: &Geometry) -> Vec<LampFace> {
    let bones = g.extras.get(GLOW_BONES).and_then(Value::as_seq).unwrap_or_default();
    if g.extras.get(GLOW_FACES).is_none() || bones.is_empty() {
        return vec![];
    }
    let (slots, _) = dominant(&g.vertices);
    let points = rows3_f32(&g.vertices.positions);
    let bone = |f: &[usize; 3]| usize::try_from(bones.get(slots[f[0]])?.as_int()?).ok();
    tris(&g.indices).iter().filter_map(|f| Some((bone(f)?, f.map(|i| points[i])))).collect()
}

/// The triangles of glass and of solid parts, lamps included.
fn covers(g: &Geometry, shaders: &[Shader]) -> Vec<Cover> {
    let Some((shader, material)) = usize::try_from(g.shader_index).ok().and_then(|i| Some((i, shaders.get(i)?))) else {
        return vec![];
    };
    let glass = material.name.as_deref().is_some_and(|n| GLASS.contains(&n));
    if !glass && !is_solid(shaders, g) {
        return vec![];
    }
    let v = &g.vertices;
    let points = rows3_f32(&v.positions);
    let uvs = v.uvs.first().and_then(Option::as_ref).map(|uv| uv.to_f32()).unwrap_or_default();
    let colours = v.colors.first().and_then(Option::as_ref);
    let uv = |i: usize, k: usize| uvs.get(2 * i + k).copied().unwrap_or(0.);
    let opacity = |i: usize| colours.map_or(1., |c| c.get_int(4 * i + 3) as f32 / 255.);
    let corner = |i: usize| [uv(i, 0), uv(i, 1), opacity(i)];
    tris(&g.indices)
        .iter()
        .map(|f| Cover { corners: f.map(|i| points[i]), shader, glass: glass.then(|| f.map(corner)) })
        .collect()
}

/// See `lamp_light`, for lamps at the rear.
fn seen(lamps: &[LampFace], covers: &[Cover], pictures: &mut Pictures) -> HashMap<usize, [f32; 2]> {
    let visible =
        || lamps.iter().map(|(bone, corners)| (*bone, middle(corners), seen_from_behind(corners))).filter(|l| l.2 > 0.);
    // The side of a part that faces away is not drawn.
    let drawn = covers.iter().filter(|c| seen_from_behind(&c.corners) > 0.);
    let squares = Squares::new(visible().map(|l| l.1), drawn, |c| &c.corners, 0.);
    let mut light: HashMap<usize, [f32; 2]> = HashMap::new();
    for (bone, [x, y, z], surface) in visible() {
        let through = squares.at([x, y, z]).iter().try_fold(1., |light, cover| {
            let Some(places) = places_on(&cover.corners, x, z) else { return Some(light) };
            let depth: f32 = places.iter().zip(&cover.corners).map(|(s, p)| s * p[1]).sum();
            // The lamp itself, or something behind it.
            if depth > y - SAME_PLACE {
                return Some(light);
            }
            let share = pictures.light(cover, places);
            (share >= LEAST_LIGHT).then_some(light * share)
        });
        if let Some(through) = through {
            let sum = light.entry(bone).or_default();
            sum[0] += surface;
            sum[1] += surface * through;
        }
    }
    light
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::lamps::glow_areas;
    use crate::ir::{Bone, Drawable, Model, Skeleton, VertexData};
    use crate::materials::registry::ShaderRegistry;
    use crate::value::{Dict, NdArray};

    const RGBA8_UNORM: i64 = 28;
    const LAMP: usize = 0;
    const PANEL: usize = 1;
    const GLASS_156: usize = 2;
    const GLASS_42: usize = 3;
    const STOCK_GLASS: usize = 4;

    fn picture(opacity: u8) -> Texture {
        Texture {
            name: Some(format!("Glass{opacity}")),
            width: 1,
            height: 1,
            dxgi_format: RGBA8_UNORM,
            mips: vec![vec![0, 0, 0, opacity]].into(),
            ..Default::default()
        }
    }

    fn glass(picture: Option<&str>) -> Shader {
        let mut mat = ShaderRegistry::load().unwrap().instantiate(GLASS[0], Some(1)).unwrap();
        let slot = mat.schema.param("DiffuseTex").unwrap().slot.unwrap() as usize;
        mat.textures[slot] = picture.map(|name| {
            let mut texture = Dict::new();
            texture.set("source_texture", name);
            texture
        });
        Shader { name: Some(GLASS[0].into()), material: Some(Box::new(mat)), draw_bucket: 1, ..Default::default() }
    }

    /// An upright square that faces backwards, of 10 cm from x and at y. `facing` -1 turns it the other way.
    fn square(shader: usize, x: f32, y: f32, facing: f32, opacity: u8) -> Geometry {
        let [a, b] = if facing > 0. { [x, x + 0.1] } else { [x + 0.1, x] };
        let mut g = Geometry {
            vertices: VertexData {
                positions: NdArray::from_f32(vec![4, 3], &[a, y, 0.5, b, y, 0.5, b, y, 0.6, a, y, 0.6]),
                uvs: vec![Some(NdArray::from_f32(vec![4, 2], &[0.5; 8]))],
                colors: vec![Some(NdArray::from_u8(vec![4, 4], &[255, 255, 255, opacity].repeat(4)))],
                blend_indices: Some(NdArray::from_u8(vec![4, 4], &[1, 0, 0, 0].repeat(4))),
                blend_weights: Some(NdArray::from_u8(vec![4, 4], &[255, 0, 0, 0].repeat(4))),
                ..Default::default()
            },
            indices: NdArray::from_u32(vec![2, 3], &[0, 1, 2, 0, 2, 3]),
            shader_index: shader as i64,
            ..Default::default()
        };
        if shader == LAMP {
            g.extras.set(GLOW_FACES, Value::List(vec![]));
            g.extras.set(GLOW_BONES, Value::List(vec![Value::Int(3), Value::Int(7)]));
        }
        g
    }

    /// Share of the light of a lamp with these things around it.
    fn share(around: Vec<Geometry>, ahead: bool) -> Option<f32> {
        let shaders =
            [Shader::default(), Shader::default(), glass(Some("glass156")), glass(Some("glass42")), glass(None)];
        let y = if ahead { 2. } else { -2. };
        let lamp = square(LAMP, 0., y, if ahead { -1. } else { 1. }, 255);
        let level = Lod {
            models: vec![Model { geometries: [vec![lamp], around].concat(), ..Default::default() }],
            ..Default::default()
        };
        let light = lamp_light(&level, &shaders, &[picture(156), picture(42)], |_| ahead);
        assert!(light.keys().all(|&bone| bone == 7));
        light.get(&7).map(|[seen, left]| left / seen)
    }

    #[test]
    fn dark_glass_takes_light_away_and_solid_parts_hide_the_lamp() {
        let half = 1. - hidden_by(156. / 255.);
        let behind = |shader, y: f32, opacity| square(shader, 0., -2. - y, 1., opacity);
        for (around, expected) in [
            (vec![], Some(1.)),
            (vec![behind(GLASS_156, 0.01, 255)], Some(half)),
            (vec![behind(GLASS_156, 0.0003, 255), behind(GLASS_156, 0.05, 255)], Some(half * half)),
            // Clear glass, glass with a picture of the game, and glass of which the vertices are clear.
            (vec![behind(GLASS_42, 0.01, 255), behind(STOCK_GLASS, 0.02, 255), behind(GLASS_156, 0.03, 100)], Some(1.)),
            // Behind the lamp, beside it, and seen from its back.
            (vec![behind(GLASS_156, -0.01, 255), behind(PANEL, -0.01, 255)], Some(1.)),
            (vec![square(PANEL, 0.2, -2.1, 1., 255), square(PANEL, 0., -2.1, -1., 255)], Some(1.)),
            (vec![behind(PANEL, 0.1, 255)], None),
        ] {
            let found = share(around, false);
            let same = found.zip(expected).map_or(found == expected, |(a, b): (f32, f32)| (a - b).abs() < 1e-4);
            assert!(same, "{found:?} {expected:?}");
        }
        // One of the two triangles of the lamp stays visible beside a part that covers its upper left corner.
        let mut corner = square(PANEL, 0., -2.1, 1., 255);
        corner.indices = NdArray::from_u32(vec![1, 3], &[0, 2, 3]);
        assert_eq!(
            share(vec![corner, behind(GLASS_156, 0.01, 255)], false).map(|s| (s - half).abs() < 1e-4),
            Some(true)
        );
    }

    #[test]
    fn lamps_behind_dark_glass_list_less_surface() {
        let half = 1. - hidden_by(156. / 255.);
        for (name, share) in [("brakelight_l", half), ("reversinglight_l", half), ("taillight_l", 1.)] {
            let mut lamp = square(LAMP, 0., -2., 1., 255);
            let row = Value::List(vec![Value::Int(7), Value::Int(7), Value::Float(0.007), Value::Float(0.007)]);
            lamp.extras.set(GLOW_FACES, Value::List(vec![row]));
            let mut bones = vec![Bone::default(); 8];
            bones[7].name = name.into();
            let geometries = vec![lamp, square(GLASS_156, 0., -2.01, 1., 255)];
            let level = Lod { models: vec![Model { geometries, ..Default::default() }], ..Default::default() };
            let car = Drawable {
                skeleton: Some(Skeleton { bones, ..Default::default() }),
                shaders: vec![Shader::default(), Shader::default(), glass(Some("glass156"))],
                lods: vec![Some(level)],
                ..Default::default()
            };
            let listed = glow_areas(&car, 1, &[picture(156)]);
            assert!(listed.len() == 1 && (listed[0].1 - 0.007 * share).abs() < 1e-6, "{name} {listed:?}");
        }
    }

    #[test]
    fn front_lamps_are_seen_from_the_front() {
        let half = 1. - hidden_by(156. / 255.);
        let before = |y| square(GLASS_156, 0., y, -1., 255);
        for (y, expected) in [(2.01, half), (1.99, 1.)] {
            assert!((share(vec![before(y)], true).unwrap() - expected).abs() < 1e-4);
        }
    }
}
