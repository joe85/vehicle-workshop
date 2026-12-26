//! Light patterns that an author drew on the ground, such as the logos below open doors.
use super::chunks::remap_glass_geometries;
use super::lamp_glass::{faces_of, is_solid};
use crate::gta6::island_indices;
use crate::gta6::lamp_lenses::_subset;
use crate::ir::{Fragment, Geometry, Lod, Shader};

/// A projected logo is a flat sheet, up to this thick (metres).
const SHEET_THICKNESS: f32 = 0.01;
/// It hangs at least this far below the rest of the car. Two measured cars have 0.087 m.
const SHEET_DROP: f32 = 0.05;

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

/// Removes door logos and other light patterns that the author drew as see-through sheets on the ground. The sheet
/// moves with the car, so in GTA VI it floats next to it. Returns the number of removed triangles.
pub fn drop_ground_projections(frag: &mut Fragment) -> Result<usize, String> {
    let drawable = &mut frag.drawable;
    let wheels: Vec<bool> = drawable
        .skeleton
        .iter()
        .flat_map(|s| &s.bones)
        .map(|b| b.name.to_ascii_lowercase().starts_with("wheel"))
        .collect();
    let mut dropped = 0;
    let mut first_model = None;
    for level in drawable.lods.iter_mut().flatten() {
        let sheets = ground_sheets(level, &drawable.shaders, &wheels);
        for (model, marks) in level.models.iter_mut().zip(sheets) {
            let mut map = vec![];
            let mut kept = vec![];
            for (g, marks) in std::mem::take(&mut model.geometries).into_iter().zip(marks) {
                map.push(kept.len());
                let n = marks.iter().filter(|&&m| m).count();
                dropped += n;
                if n == 0 {
                    kept.push(g);
                } else if n < marks.len() {
                    kept.push(_subset(&g, &marks.iter().map(|m| !m).collect::<Vec<_>>()));
                }
            }
            model.geometries = kept;
            // The glass block addresses the first model of the first present level.
            first_model.get_or_insert(map);
        }
    }
    if let Some(map) = first_model.filter(|_| dropped > 0) {
        remap_glass_geometries(&mut frag.extras, &map)?;
    }
    Ok(dropped)
}

/// For each model and geometry of a level, which triangles belong to a sheet on the ground.
fn ground_sheets(level: &Lod, shaders: &[Shader], wheels: &[bool]) -> Vec<Vec<Vec<bool>>> {
    let mut body = f32::INFINITY;
    let mut sheets = vec![];
    let mut marks: Vec<Vec<Vec<bool>>> = vec![];
    for (m, model) in level.models.iter().enumerate() {
        marks.push(vec![]);
        for (k, g) in model.geometries.iter().enumerate() {
            let faces = faces_of(g);
            marks[m].push(vec![false; faces.len()]);
            if on_wheels(g, wheels) {
                continue;
            }
            let see_through = !is_solid(shaders, g);
            for piece in pieces(&faces) {
                if see_through && piece.top - piece.bottom <= SHEET_THICKNESS {
                    sheets.push((m, k, piece));
                } else {
                    body = body.min(piece.bottom);
                }
            }
        }
    }
    for (m, k, piece) in sheets.into_iter().filter(|s| s.2.top + SHEET_DROP <= body && body.is_finite()) {
        for face in piece.faces {
            marks[m][k][face] = true;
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
        let bone = |name: &str| Bone { name: name.into(), parent: -1, ..Default::default() };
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
    fn a_solid_plate_below_the_car_stays() -> Result<(), String> {
        let mut frag = car(vec![slab(0.), sheets(PAINT, 0, &[[0., 0., 1., -0.1]])]);
        assert_eq!(drop_ground_projections(&mut frag)?, 0);
        assert_eq!(geometries(&frag).len(), 2);
        Ok(())
    }
}
