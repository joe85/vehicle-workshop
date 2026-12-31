//! A mirror swatch can be shared by interior glass and wheel hardware.
//! Select only the matching side faces in a single draw.
use crate::gta6::{island_indices, lamp_lenses};
use crate::ir::{Geometry, Shader, Texture};
use crate::materials::mapping;
use std::collections::HashMap;

pub fn candidate(s: &Shader, assets: &HashMap<String, Texture>) -> bool {
    if s.name.as_deref() != Some("vehicle_mesh")
        || s.draw_bucket != 0
        || !mapping::mesh_texture(s, "DiffuseSampler")
            .is_some_and(|n| n.eq_ignore_ascii_case("mirror"))
        || !mapping::mesh_texture(s, "SpecSampler")
            .is_some_and(|n| n.eq_ignore_ascii_case("vehicle_generic_smallspecmap"))
        || !mapping::mesh_texture(s, "BumpSampler")
            .is_some_and(|n| n.eq_ignore_ascii_case("blank_normal"))
        // Some packs ship their own copy of the shared maps. The shared specular
        // map measures as white, so accept a copy that is.
        || !assets.get("vehicle_generic_smallspecmap").is_none_or(|t| {
            mapping::uniform_pixel(t).is_some_and(|[r, g, b, _]| r.min(g).min(b) >= 250)
        })
        || !assets.get("blank_normal").is_none_or(mapping::flat_trim_normal)
    {
        return false;
    }
    let Some([r, g, b, 255]) = assets.get("mirror").and_then(mapping::uniform_pixel) else {
        return false;
    };
    r.max(g).max(b) - r.min(g).min(b) <= 16
}

/// Some models use a glass shader with solid black artwork for the mirror
/// casings and window frames. Require contact with both identified faces so
/// the same swatch on a lamp or a tinted window is not enough.
pub fn housing_color(
    g: &Geometry,
    s: &Shader,
    assets: &HashMap<String, Texture>,
    faces: &[f32],
) -> Option<[u8; 3]> {
    if s.name.as_deref() != Some("vehicle_vehglass") || faces.is_empty() {
        return None;
    }
    let name = mapping::mesh_texture(s, "DiffuseSampler")?.to_lowercase();
    let [r, green, b, 255] = mapping::uniform_pixel(assets.get(&name)?)? else {
        return None;
    };
    let colors = g.vertices.colors.first()?.as_ref()?;
    if r.max(green).max(b) > 32
        || colors.dtype != crate::value::DType::U8
        || colors.shape != [g.vertices.count(), 4]
        || colors.data.chunks_exact(4).any(|c| c[3] != 255)
    {
        return None;
    }
    let mut contact = [false; 2];
    for p in g.vertices.positions.to_f32().chunks_exact(3) {
        let side = usize::from(p[0] > 0.);
        if !contact[side]
            && faces
                .chunks_exact(3)
                .any(|q| (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f32>() < 0.025f32.powi(2))
        {
            contact[side] = true;
            if contact == [true, true] {
                return Some([r, green, b]);
            }
        }
    }
    None
}

/// Return the untouched remainder (if any) and the side glass. Both the
/// converter and gallery use source-space geometry before wheel instancing.
pub fn split_pair(g: &Geometry) -> Option<(Option<Geometry>, Geometry)> {
    let v = &g.vertices;
    let normals = v.normals.as_ref()?;
    let stride = *normals.shape.get(1)?;
    if stride < 3 || normals.shape[0] != v.count() || v.positions.shape.get(1) != Some(&3) {
        return None;
    }
    let xyz = v.positions.to_f32();
    let n = normals.to_f32();
    let tri = lamp_lenses::tris(&g.indices);
    if tri.iter().flatten().any(|&i| i >= v.count()) {
        return None;
    }
    let faces: Vec<_> = tri
        .iter()
        .map(|t| t.map(|i| [xyz[i * 3], xyz[i * 3 + 1], xyz[i * 3 + 2]]))
        .collect();
    let mut mask = vec![false; faces.len()];
    let mut bounds = [None, None];
    for island in island_indices(&faces) {
        let side = usize::from(faces[island[0]][0][0] > 0.);
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        let rear_facing = island.iter().all(|&t| {
            tri[t].iter().all(|&i| {
                let x = xyz[i * 3];
                let y = xyz[i * 3 + 1];
                let z = xyz[i * 3 + 2];
                for (k, value) in [x.abs(), y, z].into_iter().enumerate() {
                    lo[k] = lo[k].min(value);
                    hi[k] = hi[k].max(value);
                }
                usize::from(x > 0.) == side
                    && (0.55..1.55).contains(&x.abs())
                    && (-0.55..1.6).contains(&y)
                    && (0.05..1.5).contains(&z)
                    && (-1.01..-0.70).contains(&n[i * stride + 1])
            })
        });
        let size = [0, 1, 2].map(|k| hi[k] - lo[k]);
        if !rear_facing
            || !(0.07..0.32).contains(&size[0])
            || size[1] >= 0.19
            || !(0.04..0.32).contains(&size[2])
        {
            continue;
        }
        if bounds[side].replace((lo, hi)).is_some() {
            return None; // ambiguous
        }
        for t in island {
            mask[t] = true;
        }
    }
    let [Some((a, b)), Some((c, d))] = bounds else {
        return None;
    };
    if (0..3).any(|k| (a[k] - c[k]).abs() > 0.035 || (b[k] - d[k]).abs() > 0.035) {
        return None;
    }
    if mask.iter().all(|&glass| glass) {
        return Some((None, g.clone()));
    }
    let glass = lamp_lenses::_subset(g, &mask);
    mask.iter_mut().for_each(|bit| *bit = !*bit);
    Some((Some(lamp_lenses::_subset(g, &mask)), glass))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::NdArray;
    fn panels(centres: &[f32]) -> Geometry {
        let mut g = Geometry::default();
        let mut positions = vec![];
        let mut indices = vec![];
        for &x in centres {
            let i = (positions.len() / 3) as u32;
            positions.extend([
                x - 0.08,
                0.3,
                0.35,
                x + 0.08,
                0.3,
                0.35,
                x + 0.08,
                0.3,
                0.45,
                x - 0.08,
                0.3,
                0.45,
            ]);
            indices.extend([i, i + 1, i + 2, i, i + 2, i + 3]);
        }
        let n = positions.len() / 3;
        g.vertices.positions = NdArray::from_f32(vec![n, 3], &positions);
        g.vertices.normals = Some(NdArray::from_f32(vec![n, 3], &[0., -1., 0.].repeat(n)));
        g.indices = NdArray::from_u32(vec![indices.len() / 3, 3], &indices);
        g
    }
    #[test]
    fn only_solid_trim_at_both_mirrors_is_opaque() {
        use crate::ir::ShaderParam;
        use crate::value::{Dict, Value};
        let mut fields = Dict::new();
        fields.set("name", "trim");
        let shader = Shader {
            name: Some("vehicle_vehglass".into()),
            params: vec![ShaderParam {
                name: Some("DiffuseSampler".into()),
                value: Value::Dict(fields),
                ..Default::default()
            }],
            ..Default::default()
        };
        let texture = Texture {
            width: 4,
            height: 4,
            dxgi_format: 28,
            mips: vec![[0, 0, 0, 255].repeat(16)].into(),
            ..Default::default()
        };
        let mut assets = HashMap::from([("trim".to_string(), texture)]);
        let mut g = panels(&[-0.86, 0.86]);
        g.vertices.colors = vec![Some(NdArray::from_u8(vec![8, 4], &[255; 32]))];
        let pair = panels(&[-0.85, 0.85]).vertices.positions.to_f32();
        assert_eq!(housing_color(&g, &shader, &assets, &pair), Some([0; 3]));
        assert!(housing_color(&g, &shader, &assets, &pair[..12]).is_none());
        assert!(housing_color(&g, &shader, &HashMap::new(), &pair).is_none());
        assets.get_mut("trim").unwrap().mips[0][3] = 100;
        assert!(housing_color(&g, &shader, &assets, &pair).is_none());
        assets.get_mut("trim").unwrap().mips[0][3] = 255;
        g.vertices.colors[0].as_mut().unwrap().data[3] = 0;
        assert!(housing_color(&g, &shader, &assets, &pair).is_none());
    }

    #[test]
    fn parts_left_on_the_mirror_swatch_stay_reflective() {
        use crate::ir::ShaderParam;
        use crate::materials::mapping::{mesh_trim_finish, TrimFinish};
        use crate::value::{Dict, Value};
        let sampler = |param: &str, name: &str| {
            let mut fields = Dict::new();
            fields.set("name", name);
            ShaderParam { name: Some(param.into()), value: Value::Dict(fields), ..Default::default() }
        };
        let shader = Shader {
            name: Some("vehicle_mesh".into()),
            params: vec![
                sampler("DiffuseSampler", "mirror"),
                sampler("SpecSampler", "vehicle_generic_smallspecmap"),
                sampler("BumpSampler", "blank_normal"),
                ShaderParam {
                    name: Some("matDiffuseColor".into()),
                    value: Value::Nd(NdArray::from_f32(vec![3], &[2., 5., 5.])),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let swatch = |pixel: [u8; 4]| Texture {
            width: 4, height: 4, dxgi_format: 28, mips: vec![pixel.repeat(16)].into(), ..Default::default()
        };
        let mut assets = HashMap::from([("mirror".to_string(), swatch([90, 93, 99, 255]))]);
        let check = |assets: &HashMap<String, Texture>| {
            let chrome = matches!(mesh_trim_finish(&shader, |n| assets.get(n)),
                Some(TrimFinish::Calibrated(t)) if t.diffuse.iter().all(|&v| v >= 250) && t.finish == [255, 0, 255, 255]);
            (candidate(&shader, assets), chrome)
        };
        assert_eq!(check(&assets), (true, true));
        // Packs can ship their own copies of the shared maps.
        assets.insert("vehicle_generic_smallspecmap".into(), swatch([255; 4]));
        assets.insert("blank_normal".into(), swatch([128, 127, 255, 255]));
        assert_eq!(check(&assets), (true, true));
        assets.insert("vehicle_generic_smallspecmap".into(), swatch([90, 90, 90, 255]));
        assert_eq!(check(&assets), (false, false));
    }

    #[test]
    fn keeps_other_parts_of_a_shared_draw() {
        let (rest, glass) = split_pair(&panels(&[-0.85, 0., 0.85])).unwrap();
        assert_eq!(glass.indices.shape, [4, 3]);
        let rest = rest.unwrap();
        assert_eq!(rest.indices.shape, [2, 3]);
        assert!(rest
            .vertices
            .positions
            .to_f32()
            .chunks_exact(3)
            .all(|p| p[0].abs() < 0.1));
        assert!(split_pair(&panels(&[-0.85, 0.85])).unwrap().0.is_none());
    }
    #[test]
    fn skips_absent_ambiguous_or_mismatched_faces() {
        for xs in [&[0.][..], &[-0.85, 0.], &[-0.85, 1.2], &[-0.85, 0.85, 1.2]] {
            assert!(split_pair(&panels(xs)).is_none());
        }
        let mut g = panels(&[-0.85, 0.85]);
        g.vertices.normals = Some(NdArray::from_f32(vec![8, 3], &[0., 1., 0.].repeat(8)));
        assert!(split_pair(&g).is_none());
    }
}
