//! Outer lamps made of glowing materials that are not for lamps.
//!
//! GTA V has materials for instruments and signs that always glow, or glow while the lights are on. Some authors build
//! daytime strips and tail lamps with them. GTA VI lights a car's lamps on the joints of its lights, so such pieces stay
//! next to dark. Here they become lamps that always glow (number 0), and the later steps find their joints like for any
//! other lamp with that number: as daytime lights at the front, and as tail lamps on a car without numbered ones.
use super::lamps::LAMP_SHADER;
use super::near::Near;
use super::signals::{faces, lamps, zones, Lamp, Zones, ALWAYS_ON};
use super::tail_lamps::NEAR_LAMP;
use crate::gta6::island_indices;
use crate::gta6::lamp_lenses::{_subset, dominant, is_lamp_joint, tris};
use crate::hashes::joaat;
use crate::ir::{Fragment, Geometry, Lod, Shader};
use crate::textures::material_colour::own_colour;
use crate::value::NdArray;
use std::collections::BTreeMap;

const GLOWING: [&str; 4] =
    ["vehicle_dash_emissive", "vehicle_dash_emissive_opaque", "vehicle_emissive_opaque", "vehicle_emissive_alpha"];
/// GTA V numbers of the lamps that switch.
const SWITCHED: std::ops::RangeInclusive<i128> = 1..=13;
/// The single lights of a strip are at most this far apart (metres).
const SAME_STRIP: f32 = 0.05;

const SOURCE: &str = "workshop_glowing_source";
pub(crate) const DOOR_LIGHT: &str = "workshop_door_light";

/// A door strip can share its material with trim on the dashboard. Leave
/// numbered lamps and materials shared with exterior lights alone.
pub(crate) fn tint_door_lights(d: &mut crate::ir::Drawable, colour: [u8; 3]) {
    let Some(skeleton) = &d.skeleton else { return };
    for (index, shader) in d.shaders.iter_mut().enumerate() {
        if shader.name.as_deref() != Some(LAMP_SHADER) {
            continue;
        }
        let Some(p) = shader.params.iter_mut().find(|p| p.name.as_deref() == Some("matDiffuseColor")) else { continue };
        let Some(v) = p.value.as_nd() else { continue };
        if !v.as_f64_vec().starts_with(&[2., 6., 6.]) {
            continue;
        }
        let mut door = false;
        let mut parts = d.lods.iter().flatten().flat_map(|l| &l.models).flat_map(|m| &m.geometries)
            .filter(|g| g.shader_index == index as i64);
        let trim = parts.all(|g| {
            let v = &g.vertices;
            let Some(c) = v.colors.first().and_then(Option::as_ref) else { return false };
            let Some(palette) = &g.bone_palette else { return false };
            if v.blend_indices.is_none() || v.blend_weights.is_none() || c.size() != 4 * v.count() {
                return false;
            }
            let (ids, weights) = dominant(v);
            ids.iter().enumerate().all(|(i, &id)| {
                let Some(b) = palette.get(id).and_then(|&n| skeleton.bones.get(n as usize)) else { return false };
                let name = b.name.to_ascii_lowercase();
                door |= name.starts_with("door_dside_") || name.starts_with("door_pside_");
                weights[i] == 255 && c.get_int(4 * i + 3) == ALWAYS_ON && !is_lamp_joint(&name)
            })
        });
        if trim && door {
            let [r, g, b] = colour.map(|x| f32::from(x) / 255.);
            p.value = crate::value::Value::Nd(NdArray::from_f32(vec![4], &[r, g, b, 0.]));
            shader.extras.set(DOOR_LIGHT, true);
        }
    }
}

/// GTA V has no emissiveMultiplier for instruments, so they glow with their plain colour.
const PLAIN_STRENGTH: f64 = 1.;

/// How bright a material of GTA V glows, apart from its picture: the strongest channel of its colour, multiplied.
pub(crate) fn strength(shader: &Shader) -> f64 {
    let multiplier = shader.params.iter().find(|p| p.name.as_deref() == Some("emissiveMultiplier"));
    let multiplier = multiplier.and_then(|p| p.value.as_nd()?.as_f64_vec().first().copied());
    let colour = own_colour(shader).map_or(1., |c| c.into_iter().fold(0., f64::max));
    colour * multiplier.filter(|m| *m >= 0.).unwrap_or(PLAIN_STRENGTH)
}

/// Index of the glowing material that a lamp material is a copy of.
pub fn source(shader: &Shader) -> Option<usize> {
    shader.extras.get(SOURCE)?.as_int().and_then(|i| usize::try_from(i).ok())
}

/// Turns glowing pieces next to the front and rear lamps into lamps. Returns the number of triangles.
pub fn lamps_from_glowing_materials(frag: &mut Fragment) -> Result<usize, String> {
    let d = &mut frag.drawable;
    let Some(skeleton) = &d.skeleton else { return Ok(0) };
    let Some(zones) = zones(&skeleton.bones)? else { return Ok(0) };
    let mut found = 0;
    for level in d.lods.iter_mut().flatten() {
        found += convert_level(level, &mut d.shaders, &zones);
    }
    Ok(found)
}

fn convert_level(level: &mut Lod, shaders: &mut Vec<Shader>, zones: &Zones) -> usize {
    let mut taken: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for piece in lamp_pieces(level, shaders, zones) {
        for l in piece {
            taken.entry((l.model, l.geometry)).or_default().push(l.face);
        }
    }
    let mut found = 0;
    for ((m, k), faces) in taken {
        let model = &mut level.models[m];
        let g = &mut model.geometries[k];
        let mut mask = vec![false; tris(&g.indices).len()];
        faces.iter().for_each(|&face| mask[face] = true);
        found += faces.len();
        let mut lamp = _subset(g, &mask);
        lamp.shader_index = lamp_shader(shaders, g.shader_index);
        let white = [255, 255, 255, ALWAYS_ON as u8].repeat(lamp.vertices.count());
        lamp.vertices.colors = vec![Some(NdArray::from_u8(vec![lamp.vertices.count(), 4], &white))];
        if faces.len() == mask.len() {
            *g = lamp;
        } else {
            *g = _subset(g, &mask.iter().map(|x| !x).collect::<Vec<_>>());
            model.geometries.push(lamp);
        }
    }
    found
}

/// The glowing pieces next to a lamp that switches, and the rest of the strips that start there.
fn lamp_pieces(level: &Lod, shaders: &[Shader], zones: &Zones) -> Vec<Vec<Lamp>> {
    let glows = |g: &Geometry| {
        let shader = usize::try_from(g.shader_index).ok().and_then(|i| shaders.get(i));
        shader.and_then(|s| s.name.as_deref()).is_some_and(|name| GLOWING.contains(&name))
    };
    let lamps = lamps(level, shaders);
    let mut rest = pieces(faces(level, glows, false));
    if rest.is_empty() {
        return rest;
    }
    let switched = lamps.iter().filter(|l| SWITCHED.contains(&l.number)).map(|l| l.at);
    let near = |a: &[Lamp], b: &Near| a.iter().flat_map(|l| l.corners).any(|p| b.any(p, |q| zones.same_end(p, q)));
    let switched = Near::new(switched, NEAR_LAMP);
    let mut found: Vec<Vec<Lamp>> = rest.extract_if(.., |piece| near(piece, &switched)).collect();
    let mut next = 0;
    while next < found.len() && !rest.is_empty() {
        let end = Near::new(found[next].iter().flat_map(|l| l.corners), SAME_STRIP);
        found.extend(rest.extract_if(.., |piece| near(piece, &end)));
        next += 1;
    }
    found
}

/// The connected pieces of every draw.
fn pieces(faces: Vec<Lamp>) -> Vec<Vec<Lamp>> {
    let mut draws: BTreeMap<(usize, usize), Vec<Lamp>> = BTreeMap::new();
    for l in faces {
        draws.entry((l.model, l.geometry)).or_default().push(l);
    }
    let mut out = vec![];
    for draw in draws.into_values() {
        let corners: Vec<_> = draw.iter().map(|l| l.corners).collect();
        let mut draw: Vec<_> = draw.into_iter().map(Some).collect();
        out.extend(island_indices(&corners).iter().map(|piece| piece.iter().filter_map(|&i| draw[i].take()).collect()));
    }
    out
}

/// The lamp material with the pictures and the colour of a glowing one.
pub(super) fn lamp_shader(shaders: &mut Vec<Shader>, original: i64) -> i64 {
    if let Some(copy) = shaders.iter().position(|s| source(s).is_some_and(|i| i as i64 == original)) {
        return copy as i64;
    }
    let mut copy = Shader {
        name: Some(LAMP_SHADER.into()),
        name_hash: joaat(LAMP_SHADER).into(),
        ..shaders[original as usize].clone()
    };
    copy.extras.set(SOURCE, original);
    shaders.push(copy);
    shaders.len() as i64 - 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::signals::{tests::car, Point};
    use crate::ir::ShaderParam;
    use crate::value::Value;

    const BODY: i64 = 0;
    const LAMP: i64 = 0;
    const GLOW: i64 = 1;

    /// Rectangles as (corner, lamp number). Without a number they have a glowing material that is not for lamps.
    fn fixture(parts: &[(Point, Option<u8>)]) -> Fragment {
        let mut frag = car(&parts.iter().map(|&(at, n)| (BODY, n.unwrap_or(255), at, 0.1, 0.02)).collect::<Vec<_>>());
        let d = &mut frag.drawable;
        let lamp = d.shaders.iter().position(|s| s.name.as_deref() == Some(LAMP_SHADER)).unwrap();
        d.shaders.swap(LAMP as usize, lamp);
        d.shaders.truncate(1);
        d.shaders.push(Shader { name: Some(GLOWING[1].into()), draw_bucket: 3, ..Default::default() });
        for (g, (_, number)) in d.lods[0].as_mut().unwrap().models[0].geometries.iter_mut().zip(parts) {
            g.shader_index = if number.is_some() { LAMP } else { GLOW };
        }
        frag
    }

    /// Shader name and lamp number of every geometry.
    fn result(frag: &Fragment) -> Vec<(&str, i128)> {
        let d = &frag.drawable;
        let geometries = &d.lods[0].as_ref().unwrap().models[0].geometries;
        let number = |g: &Geometry| g.vertices.colors[0].as_ref().unwrap().get_int(3);
        geometries.iter().map(|g| (d.shaders[g.shader_index as usize].name.as_deref().unwrap(), number(g))).collect()
    }

    #[test]
    fn only_unassigned_door_lamps_pick_up_the_trim_colour() {
        for (bone, shared, number, slot, tinted) in [
            ("door_dside_f", "badges", 0, 6., true),
            ("door_pside_r", "door_dside_r", 0, 6., true),
            ("door_dside_f", "door_pside_f", 3, 6., false),
            ("door_dside_f", "door_pside_f", 0, 1., false),
            ("door_dside_f", "taillight_l", 0, 6., false),
            ("chassis", "badges", 0, 6., false),
        ] {
            let mut d = car(&[(0, 0, [0.; 3], 0.1, 0.02), (1, number, [1.; 3], 0.1, 0.02)]).drawable;
            let bones = &mut d.skeleton.as_mut().unwrap().bones;
            bones[0].name = bone.into();
            bones[1].name = shared.into();
            d.shaders[0].params.push(ShaderParam {
                name: Some("matDiffuseColor".into()),
                value: Value::Nd(NdArray::from_f32(vec![4], &[2., slot, slot, 0.])),
                ..Default::default()
            });
            tint_door_lights(&mut d, [255, 0, 128]);
            assert_eq!(own_colour(&d.shaders[0]).is_some(), tinted);
        }
    }

    #[test]
    fn glowing_pieces_next_to_lamps_become_lamps() {
        let brake = ([-0.7, -2.3, 0.6], Some(9));
        let head = ([-0.7, 2.1, 0.4], Some(1));
        let mut frag = fixture(&[brake, head, ([-0.6, -2.3, 0.6], None), ([-0.6, 2.1, 0.4], None)]);
        assert_eq!(lamps_from_glowing_materials(&mut frag), Ok(4));
        assert_eq!(result(&frag), [(LAMP_SHADER, 9), (LAMP_SHADER, 1), (LAMP_SHADER, 0), (LAMP_SHADER, 0)]);
        // Both use one copy of the material, which keeps everything but the name.
        assert_eq!(frag.drawable.shaders.len(), 3);
        assert_eq!(frag.drawable.shaders[2].draw_bucket, 3);
        assert_eq!(frag.drawable.shaders.iter().map(source).collect::<Vec<_>>(), [None, None, Some(GLOW as usize)]);
    }

    #[test]
    fn a_material_glows_with_its_colour_and_multiplier() {
        for (colour, multiplier, expected) in [
            (Some([0.5, 0.125, 0.]), Some(3.), 1.5),
            // The colour picks a paint, leaves the picture as it is, or is not there.
            (Some([2., 2., 2.]), Some(2.), 2.),
            (Some([2., 5., 5.]), None, 1.),
            (None, Some(2.), 2.),
            // An instrument.
            (Some([0.42, 0., 0.]), None, 0.42),
            // Black.
            (Some([0., 0., 0.]), Some(3.), 0.),
        ] {
            let param = |name: &str, value: &[f32]| ShaderParam {
                name: Some(name.into()),
                value: Value::Nd(NdArray::from_f32(vec![value.len()], value)),
                ..Default::default()
            };
            let colour = colour.map(|[r, g, b]| param("matDiffuseColor", &[r, g, b, 0.]));
            let multiplier = multiplier.map(|m| param("emissiveMultiplier", &[m, 0., 0., 0.]));
            let shader = Shader { params: colour.into_iter().chain(multiplier).collect(), ..Default::default() };
            assert!((strength(&shader) - expected).abs() < 1e-6, "{expected}");
        }
    }

    #[test]
    fn instruments_signs_and_far_pieces_stay() {
        let brake = ([-0.7, -2.3, 0.6], Some(9));
        // In the cabin a warning light has the number of a lamp too.
        let cabin = [([-0.4, 0.5, 0.6], Some(5)), ([-0.35, 0.5, 0.6], None)];
        let sign = ([-0.2, -2.3, 0.3], None);
        // A lamp that always glows does not count.
        let always = [([0.6, -2.3, 0.6], Some(0)), ([0.65, -2.3, 0.6], None)];
        let mut frag = fixture(&[brake, cabin[0], cabin[1], sign, always[0], always[1]]);
        assert_eq!(lamps_from_glowing_materials(&mut frag), Ok(0));
        assert_eq!(frag.drawable.shaders.len(), 2);
    }

    #[test]
    fn a_strip_of_single_lights_stays_whole() {
        let head = ([-0.9, 2.1, 0.4], Some(1));
        let light = |i: usize| ([-0.7 + 0.13 * i as f32, 2.1, 0.4], None);
        // The last one is not a part of the strip.
        let mut frag = fixture(&[head, light(0), light(1), light(2), light(3), ([0., 2.1, 0.4], None)]);
        // The opacity has no meaning here.
        let shades = [0, 80, 160, 255].map(|a| [255, 255, 255, a]).concat();
        let geometries = &mut frag.drawable.lods[0].as_mut().unwrap().models[0].geometries;
        geometries[2].vertices.colors = vec![Some(NdArray::from_u8(vec![4, 4], &shades))];
        assert_eq!(lamps_from_glowing_materials(&mut frag), Ok(8));
        assert_eq!(result(&frag)[5].0, GLOWING[1]);
    }

    #[test]
    fn a_draw_is_cut_between_its_pieces() {
        let mut frag = fixture(&[([-0.7, -2.3, 0.6], Some(9)), ([-0.6, -2.3, 0.6], None)]);
        let g = &mut frag.drawable.lods[0].as_mut().unwrap().models[0].geometries[1];
        let far = fixture(&[([0., -2.3, 0.2], None)]);
        let other = &far.drawable.lods[0].as_ref().unwrap().models[0].geometries[0];
        let points = [&g.vertices, &other.vertices].map(|v| v.positions.to_f32()).concat();
        g.vertices.positions = NdArray::from_f32(vec![8, 3], &points);
        g.vertices.colors = vec![];
        g.vertices.blend_indices = Some(NdArray::from_u8(vec![8, 4], &[0; 32]));
        g.vertices.blend_weights = Some(NdArray::from_u8(vec![8, 4], &[255, 0, 0, 0].repeat(8)));
        g.indices = NdArray::from_u32(vec![4, 3], &[0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7]);
        assert_eq!(lamps_from_glowing_materials(&mut frag), Ok(2));
        let geometries = &frag.drawable.lods[0].as_ref().unwrap().models[0].geometries;
        let sizes: Vec<_> = geometries.iter().map(|g| (g.shader_index, tris(&g.indices).len())).collect();
        assert_eq!(sizes, [(LAMP, 2), (GLOW, 2), (2, 2)]);
        assert_eq!(geometries[1].vertices.positions.to_f32()[2], 0.2);
    }
}
