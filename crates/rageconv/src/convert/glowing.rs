//! Outer lamps made of glowing materials that are not for lamps.
//!
//! GTA V has materials for instruments and signs that always glow, or glow while the lights are on. Some authors build
//! daytime strips and tail lamps with them. GTA VI lights a car's lamps on the joints of its lights, so such pieces stay
//! next to dark. Here they become lamps that always glow (number 0), and the later steps find their joints like for any
//! other lamp with that number: as daytime lights at the front, and as tail lamps on a car without numbered ones.
use super::lamps::LAMP_SHADER;
use super::signals::{faces, gap, lamps, zones, Lamp, Point, Zones, ALWAYS_ON};
use super::tail_lamps::NEAR_LAMP;
use crate::gta6::island_indices;
use crate::gta6::lamp_lenses::{_subset, tris};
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
    let switched: Vec<Point> = lamps.iter().filter(|l| SWITCHED.contains(&l.number)).map(|l| l.at).collect();
    let near = |a: &[Lamp], b: &[Point], reach: f32| {
        let mut corners = a.iter().flat_map(|l| l.corners);
        corners.any(|p| b.iter().any(|&q| zones.same_end(p, q) && gap(p, q) < reach))
    };
    let mut rest = pieces(faces(level, glows, false));
    let mut found: Vec<Vec<Lamp>> = rest.extract_if(.., |piece| near(piece, &switched, NEAR_LAMP)).collect();
    let mut next = 0;
    while next < found.len() {
        let end: Vec<Point> = found[next].iter().flat_map(|l| l.corners).collect();
        found.extend(rest.extract_if(.., |piece| near(piece, &end, SAME_STRIP)));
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
fn lamp_shader(shaders: &mut Vec<Shader>, original: i64) -> i64 {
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
    use crate::convert::signals::tests::car;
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
