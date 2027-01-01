//! Light patterns that an author drew on the ground, such as the logos below open doors.
use super::chunks::remap_glass_geometries;
use super::lamp_glass::{faces_of, is_solid};
use crate::gta6::island_indices;
use crate::gta6::lamp_lenses::_subset;
use crate::ir::{Bone, Fragment, Geometry, Lod, Shader};
use crate::skeleton::{derive::worlds_any, la};
use crate::value::NdArray;

/// A projected logo is a flat sheet, up to this thick (metres).
const SHEET_THICKNESS: f32 = 0.01;
/// It hangs at least this far below the rest of the car. Two measured cars have 0.087 m.
const SHEET_DROP: f32 = 0.05;
/// Keep the logo clear of the road when the car settles on its suspension.
const LOGO_CLEARANCE: f32 = 0.018;
pub(crate) const PUDDLE_LIGHT: &str = "workshop_puddle_light";

#[derive(Clone, Copy, PartialEq)]
enum Surface { Body, Drop, Logo }

/// One connected piece of a geometry: its triangles and the lowest and highest point.
struct Piece {
    faces: Vec<usize>,
    bottom: f32,
    top: f32,
}

fn pieces(faces: &[[[f32; 3]; 3]]) -> Vec<Piece> {
    island_indices(faces)
        .into_iter()
        .map(|island| {
            let heights = || island.iter().flat_map(|&i| faces[i]).map(|p| p[2]);
            let (bottom, top) = (heights().fold(f32::INFINITY, f32::min), heights().fold(f32::NEG_INFINITY, f32::max));
            Piece { faces: island, bottom, top }
        })
        .collect()
}

/// Whether the geometry moves with the wheels, which reach lower than the body.
fn on_wheels(g: &Geometry, wheels: &[bool]) -> bool {
    let palette = g.bone_palette.as_deref().unwrap_or_default();
    !palette.is_empty() && palette.iter().all(|&b| usize::try_from(b).is_ok_and(|b| wheels.get(b) == Some(&true)))
}

/// Keep a textured puddle light that swings out from under a door. Some
/// exporters put a second, stationary set of sheets in the very same draw.
fn door_logo(g: &Geometry, piece: &Piece, shaders: &[Shader], bones: &[Bone]) -> bool {
    let v = &g.vertices;
    let Some(palette) = &g.bone_palette else { return false };
    let Some(uv) = v.uvs.first().and_then(Option::as_ref) else { return false };
    let Some(colour) = v.colors.first().and_then(Option::as_ref) else { return false };
    let (Some(ids), Some(weights)) = (&v.blend_indices, &v.blend_weights) else { return false };
    if !super::lamps::is_lamp(shaders, g) || v.count() == 0
        || uv.size() != v.count() * 2 || colour.size() != v.count() * 4
        || ids.size() != weights.size() || ids.size() % v.count() != 0 {
        return false;
    }
    // Inspect only this island, even when many projections share one mesh.
    let stride = ids.size() / v.count();
    let rigid_joint = |i: usize| {
        let slot = (i * stride..(i + 1) * stride).find(|&k| weights.get_int(k) == 255)?;
        usize::try_from(ids.get_int(slot)).ok()
    };
    let vertices = || piece.faces.iter().flat_map(|&f| (0..3).map(move |k| g.indices.get_int(f * 3 + k) as usize));
    let Some(joint) = vertices().next().and_then(rigid_joint) else { return false };
    let Some(bone) = palette.get(joint).and_then(|&i| bones.get(i as usize)) else { return false };
    if !matches!(bone.name.to_ascii_lowercase().as_str(), "door_dside_f" | "door_pside_f" | "door_dside_r" | "door_pside_r") {
        return false;
    }
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for i in vertices() {
        if rigid_joint(i) != Some(joint) || colour.get_int(4 * i + 3) != 0 {
            return false;
        }
        for k in 0..2 {
            let t = uv.get_f64(2 * i + k);
            lo[k] = lo[k].min(t);
            hi[k] = hi[k].max(t);
        }
    }
    // Reject collapsed UVs on helper planes that sample just a single swatch.
    (0..2).all(|k| hi[k] - lo[k] > 0.05)
}

/// Fold the picture edge-on under the sill. The door carries its outside edge,
/// the parent holds back the inside. Their separation opens the picture, so a
/// closed door hides its own light even while another door is open.
fn fold_logo(mut g: Geometry, bones: &[Bone], world: &[la::M4]) -> Option<Geometry> {
    let palette = g.bone_palette.as_mut()?;
    let v = &mut g.vertices;
    let (joints, _) = crate::gta6::lamp_lenses::dominant(v);
    let mut points = crate::gta6::lamp_lenses::rows3_f32(&v.positions);
    let mut outside = vec![0f32; palette.len()];
    for (p, &j) in points.iter().zip(&joints) {
        outside[j] = outside[j].max(p[0].abs());
    }
    let mut indices = Vec::new();
    let mut weights = Vec::new();
    let angle = 70f32.to_radians();
    for (p, &j) in points.iter_mut().zip(&joints) {
        let door = palette[j] as usize;
        let parent = bones[door].parent;
        if parent < 0 { return None }
        let anchor = palette.iter().position(|&b| b == parent).unwrap_or_else(|| {
            palette.push(parent);
            palette.len() - 1
        });
        let [x, y, _] = la::trans(&world[door]).map(|s| s as f32);
        let back = y - p[1];
        let inset = outside[j] - p[0].abs();
        if back <= 0. || x * p[0] <= 0. { return None }
        // At full swing, solve for the distance along the sill and the
        // door's share of the motion that recover the source UV rectangle.
        let radius = back + inset * (angle * 0.5).tan();
        let share = (back - inset / angle.tan()) / radius;
        let weight = (255. * share.clamp(0., 1.)).round() as u8;
        indices.extend([j as u16, anchor as u16]);
        weights.extend([weight, 255 - weight]);
        // Retain a few microns of width so packed triangles have valid normals.
        *p = [x - x.signum() * inset * 0.00002, y - radius, p[2] + LOGO_CLEARANCE];
    }
    let n = points.len();
    v.positions = NdArray::from_f32(vec![n, 3], points.as_flattened());
    v.blend_indices = Some(NdArray::from_u16(vec![n, 2], &indices));
    v.blend_weights = Some(NdArray::from_u8(vec![n, 2], &weights));
    Some(g)
}

/// Remove stationary light sheets that float beside the car. Return the number of removed triangles.
pub fn drop_ground_projections(frag: &mut Fragment) -> Result<usize, String> {
    let drawable = &mut frag.drawable;
    let bones = drawable.skeleton.as_ref().map_or(&[][..], |s| s.bones.as_slice());
    let wheels: Vec<bool> = bones.iter()
        .map(|b| b.name.to_ascii_lowercase().starts_with("wheel"))
        .collect();
    let mut dropped = 0;
    let mut logos = vec![false; drawable.shaders.len()];
    let mut shared = vec![false; drawable.shaders.len()];
    let mut first_model = None;
    let mut world = None;
    for level in drawable.lods.iter_mut().flatten() {
        let sheets = ground_sheets(level, &drawable.shaders, &wheels, bones);
        for (model, marks) in level.models.iter_mut().zip(sheets) {
            let mut map = vec![];
            let mut kept = vec![];
            for (g, marks) in std::mem::take(&mut model.geometries).into_iter().zip(marks) {
                map.push(kept.len());
                let si = g.shader_index as usize;
                let body = marks.iter().filter(|&&m| m == Surface::Body).count();
                if body == 0 && marks.contains(&Surface::Logo) {
                    let light = _subset(&g, &marks.iter().map(|&m| m == Surface::Logo).collect::<Vec<_>>());
                    let transforms = world.get_or_insert_with(|| worlds_any(bones));
                    if let Some(logo) = transforms.as_ref().ok().and_then(|w| fold_logo(light, bones, w)) {
                        logos[si] = true;
                        dropped += marks.len() - logo.indices.size() / 3;
                        kept.push(logo);
                        continue;
                    }
                }
                dropped += marks.len() - body;
                if body > 0 || marks.is_empty() {
                    if let Some(other) = shared.get_mut(si) { *other = true }
                    kept.push(if body == marks.len() { g } else {
                        _subset(&g, &marks.iter().map(|&m| m == Surface::Body).collect::<Vec<_>>())
                    });
                }
            }
            model.geometries = kept;
            // The glass block addresses the first model of the first present level.
            first_model.get_or_insert(map);
        }
    }
    for (i, shader) in drawable.shaders.iter_mut().enumerate() {
        if logos[i] && !shared[i] {
            shader.extras.set(PUDDLE_LIGHT, true);
        }
    }
    if let Some(map) = first_model.filter(|_| dropped > 0) {
        remap_glass_geometries(&mut frag.extras, &map)?;
    }
    Ok(dropped)
}

/// For each model and geometry of a level, which triangles belong to a sheet on the ground.
fn ground_sheets(level: &Lod, shaders: &[Shader], wheels: &[bool], bones: &[Bone]) -> Vec<Vec<Vec<Surface>>> {
    let mut body = f32::INFINITY;
    let mut sheets = vec![];
    let mut marks = vec![];
    for (m, model) in level.models.iter().enumerate() {
        marks.push(vec![]);
        for (k, g) in model.geometries.iter().enumerate() {
            let faces = faces_of(g);
            marks[m].push(vec![Surface::Body; faces.len()]);
            if on_wheels(g, wheels) {
                continue;
            }
            // Solid pieces only contribute their lowest point, regardless of connectivity.
            if is_solid(shaders, g) {
                body = faces.iter().flatten().map(|p| p[2]).fold(body, f32::min);
                continue;
            }
            for piece in pieces(&faces) {
                if piece.top - piece.bottom <= SHEET_THICKNESS {
                    sheets.push((m, k, piece));
                } else {
                    body = body.min(piece.bottom);
                }
            }
        }
    }
    for (m, k, piece) in sheets.into_iter().filter(|s| s.2.top + SHEET_DROP <= body && body.is_finite()) {
        let surface = if door_logo(&level.models[m].geometries[k], &piece, shaders, bones) {
            Surface::Logo
        } else { Surface::Drop };
        for face in piece.faces {
            marks[m][k][face] = surface;
        }
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gta6::lamp_lenses::rows3_f32;
    use crate::ir::{Bone, Drawable, Model, Skeleton};
    use crate::value::NdArray;

    const PAINT: i64 = 0;
    const LIGHT: i64 = 1;

    /// Flat squares given by one corner, the size and the height, facing up.
    fn sheets(shader: i64, bone: i64, squares: &[[f32; 4]]) -> Geometry {
        let mut g = Geometry { shader_index: shader, bone_palette: Some(vec![bone]), ..Default::default() };
        let points: Vec<f32> =
            squares.iter().flat_map(|&[x, y, s, z]| [x, y, z, x + s, y, z, x + s, y + s, z, x, y + s, z]).collect();
        let n = points.len() / 3;
        g.vertices.positions = NdArray::from_f32(vec![n, 3], &points);
        g.vertices.normals = Some(NdArray::from_f32(vec![n, 3], &[0., 0., 2.].repeat(n)));
        let ids: Vec<u32> = (0..squares.len() as u32).flat_map(|q| [0, 1, 2, 0, 2, 3].map(|i| 4 * q + i)).collect();
        g.indices = NdArray::from_u32(vec![ids.len() / 3, 3], &ids);
        g
    }

    /// A slab of the body from `z` upwards.
    fn slab(z: f32) -> Geometry {
        let mut g = sheets(PAINT, 0, &[[0., 0., 1., z]]);
        let mut p = g.vertices.positions.to_f32();
        p[11] += 0.5;
        g.vertices.positions = NdArray::from_f32(vec![4, 3], &p);
        g
    }

    fn car(geometries: Vec<Geometry>) -> Fragment {
        let named = |name: &str, bucket| Shader { name: Some(name.into()), draw_bucket: bucket, ..Default::default() };
        let bone = |name: &str| Bone {
            name: name.into(), parent: -1,
            translation: NdArray::from_f32(vec![3], &[0.; 3]),
            rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
            scale: NdArray::from_f32(vec![3], &[1.; 3]),
            ..Default::default()
        };
        let shaders = vec![named("vehicle_paint1", 0), named("vehicle_lightsemissive", 1)];
        Fragment {
            drawable: Drawable {
                shaders,
                skeleton: Some(Skeleton { bones: vec![bone("chassis"), bone("wheel_lf")], ..Default::default() }),
                lods: vec![Some(Lod {
                    models: vec![Model { geometries, ..Default::default() }],
                    ..Default::default()
                })],
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn geometries(frag: &Fragment) -> &[Geometry] {
        &frag.drawable.lods[0].as_ref().unwrap().models[0].geometries
    }

    fn heights(g: &Geometry) -> Vec<f32> {
        rows3_f32(&g.vertices.positions).iter().map(|p| p[2]).collect()
    }

    #[test]
    fn logos_on_the_ground_go_and_everything_else_stays() -> Result<(), String> {
        let logo_and_lamp = sheets(LIGHT, 0, &[[2., 0., 0.4, -0.09], [2., 0., 0.4, 0.5]]);
        let mut frag = car(vec![
            sheets(LIGHT, 0, &[[2., 0., 0.4, -0.088]]),
            slab(0.),
            logo_and_lamp,
            sheets(LIGHT, 0, &[[0., 0., 0.4, -0.02]]),
            sheets(PAINT, 1, &[[0., 3., 0.4, -0.3]]),
        ]);
        assert_eq!(drop_ground_projections(&mut frag)?, 4);
        let left: Vec<_> = geometries(&frag).iter().map(|g| (g.shader_index, heights(g)[0])).collect();
        assert_eq!(left, [(PAINT, 0.), (LIGHT, 0.5), (LIGHT, -0.02), (PAINT, -0.3)]);
        Ok(())
    }

    #[test]
    fn door_logo_survives_without_its_stationary_copy() -> Result<(), String> {
        let mut g = sheets(LIGHT, 0, &[
            [0.8, 0., 0.25, -0.09], [0.8, 0., 0.25, -0.091],
            [0.8, 1., 0.25, -0.09], [0.8, 2., 0.25, -0.09],
        ]);
        g.bone_palette = Some(vec![0, 2]);
        let v = &mut g.vertices;
        let mut ids = [1u8; 16];
        ids[..4].fill(0);
        v.blend_indices = Some(NdArray::from_u8(vec![16, 1], &ids));
        v.blend_weights = Some(NdArray::from_u8(vec![16, 1], &[255; 16]));
        let mut colours = [255, 255, 255, 0].repeat(16);
        colours[63] = 3; // A numbered lamp in the last piece.
        v.colors = vec![Some(NdArray::from_u8(vec![16, 4], &colours))];
        let mut uv = [0., 0., 1., 0., 1., 1., 0., 1.].repeat(4);
        uv[16..24].fill(0.1); // Collapsed helper.
        v.uvs = vec![Some(NdArray::from_f32(vec![16, 2], &uv))];
        let mut frag = car(vec![slab(0.), g]);
        let bones = &mut frag.drawable.skeleton.as_mut().unwrap().bones;
        bones.push(Bone {
            name: "door_pside_f".into(), parent: 0,
            translation: NdArray::from_f32(vec![3], &[0.9, 0.8, 0.]),
            ..bones[0].clone()
        });
        assert_eq!(drop_ground_projections(&mut frag)?, 6);
        let logo = &geometries(&frag)[1];
        assert_eq!(logo.indices.size(), 6);
        assert_eq!(heights(logo), [-0.091 + LOGO_CLEARANCE; 4]);
        assert!(frag.drawable.shaders[LIGHT as usize].extras.get(PUDDLE_LIGHT).is_some());
        let points = rows3_f32(&logo.vertices.positions);
        let weights = logo.vertices.blend_weights.as_ref().unwrap();
        let indices = logo.vertices.blend_indices.as_ref().unwrap();
        let angle = 70f32.to_radians();
        for (i, p) in points.iter().enumerate() {
            assert!((p[0] - 0.9).abs() < 0.00001, "visible when shut");
            assert_eq!([indices.get_int(2 * i), indices.get_int(2 * i + 1)], [1, 0]);
            let share = weights.get_int(2 * i) as f32 / 255.;
            let back = 0.8 - p[1];
            let (dx, dy) = (share * back * angle.sin(), share * back * (1. - angle.cos()));
            let inset = if i == 0 || i == 3 { 0.25 } else { 0. };
            let depth = if i < 2 { 0.8 } else { 0.55 };
            assert!((dx - (depth * angle.sin() - inset * angle.cos())).abs() < 0.003);
            assert!((back - dy - (depth * angle.cos() + inset * angle.sin())).abs() < 0.003);
        }
        Ok(())
    }

    #[test]
    fn a_solid_plate_below_the_car_stays() -> Result<(), String> {
        let mut frag = car(vec![slab(0.), sheets(PAINT, 0, &[[0., 0., 1., -0.1]])]);
        assert_eq!(drop_ground_projections(&mut frag)?, 0);
        assert_eq!(geometries(&frag).len(), 2);
        Ok(())
    }
}
