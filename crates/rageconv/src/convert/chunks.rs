//! Join exporter-split body geometries back together.
//!
//! Some GTA V exporters split one large mesh into many consecutive geometries of about 256 KiB of
//! vertex data each (for example 3,852 vertices at a 68-byte stride, or 5,037 at 52 bytes), all with
//! the same material and bone palette. Converted cars built that way show bodywork holes in game
//! (missing fenders and wheel-arch panels, at every distance for some cars), although every triangle
//! is present in the output. Models exported without the split show all of their panels. Joining the
//! chunks before conversion made the panels appear on all three affected cars tested in game; the
//! in-game reason is not known.
//!
//! Only consecutive geometries with the same body material and the same bone palette are joined, and
//! only while the joined geometry stays within [`MAX_JOINED_VERTICES`]. Joining is lossless: vertices
//! and triangles are concatenated in order and the source bounding boxes are combined. The vehicle
//! glass block addresses geometries of the first model by position, so its geometry ids are moved to
//! the joined positions.
use crate::ir::{Fragment, Geometry, VertexData};
use crate::value::{DType, Dict, NdArray, Value};

/// Largest vertex count of one joined geometry: a margin below the 65,536 vertices that 16-bit
/// indices can address. The tested cars join runs of 3,852-5,037-vertex chunks up to this size.
const MAX_JOINED_VERTICES: usize = 60_000;

/// GTA V reader keys that describe one source geometry's own buffers. Nothing after reading uses
/// them, and they no longer describe a joined geometry, so joining drops them.
const SOURCE_BUFFER_KEYS: [&str; 10] = [
    "raw",
    "vertex_buffer",
    "index_buffer",
    "vertex_decl",
    "vertex_layout",
    "vertex_srv",
    "index_srv",
    "raw_vertex_bytes",
    "vertex_stride",
    "index_size",
];

/// GTA V reader keys for the source bounding box. Min and max are combined on joining; the `w`
/// pair has no meaning for a joined box and is dropped.
const BOX_MIN: &str = "aabb_min";
const BOX_MAX: &str = "aabb_max";
const BOX_W: &str = "aabb_w";

/// GTA V shader name prefixes of body materials. Glass, lights, decals and wheels are never joined.
const BODY_SHADER_PREFIXES: [&str; 5] = [
    "vehicle_paint",
    "vehicle_mesh",
    "vehicle_interior",
    "vehicle_detail",
    "vehicle_shuts",
];
const BODY_SHADER_GENERIC: &str = "vehicle_generic";

/// Vehicle glass block (`FragVehicleGlassWindows`): per window, the geometry id in the first model
/// is a u16 at this offset from the window record's start (`unk_ushort1` in the GTA V reader).
const GLASS_KEY: &str = "vehicle_glass_windows";
const GLASS_GEOMETRY_OFFSET: usize = 70;
const GLASS_GEOMETRY_FIELD: &str = "unk_ushort1";

/// One model whose geometry count went down.
#[derive(Debug, PartialEq, Eq)]
pub struct JoinedModel {
    pub lod: usize,
    pub model: usize,
    pub before: usize,
    pub after: usize,
}

fn is_body_shader(name: &str) -> bool {
    BODY_SHADER_PREFIXES.iter().any(|p| name.starts_with(p)) || name == BODY_SHADER_GENERIC
}

/// Joins chunked body geometries in every LOD of the fragment's main drawable and keeps the vehicle
/// glass block pointing at the same geometries.
///
/// # Errors
///
/// When the vehicle glass block has a window without an offset or geometry id, a window outside the
/// block, or a geometry id that no longer fits 16 bits.
pub fn join_chunked_geometries(frag: &mut Fragment) -> Result<Vec<JoinedModel>, String> {
    let body: Vec<bool> = frag
        .drawable
        .shaders
        .iter()
        .map(|s| s.name.as_deref().is_some_and(is_body_shader))
        .collect();
    let mut joined = vec![];
    // The glass block addresses the first model of the first present level.
    let mut first_model_map = None;
    let mut first_level = true;
    for (lod, level) in frag.drawable.lods.iter_mut().enumerate() {
        let Some(level) = level.as_mut() else {
            continue;
        };
        for (model, m) in level.models.iter_mut().enumerate() {
            let before = m.geometries.len();
            let map = join_geometries(&mut m.geometries, &body);
            if first_level && model == 0 {
                first_model_map = Some(map);
            }
            let after = m.geometries.len();
            if after < before {
                joined.push(JoinedModel {
                    lod,
                    model,
                    before,
                    after,
                });
            }
        }
        first_level = false;
    }
    if let Some(map) = first_model_map {
        remap_glass_geometries(&mut frag.extras, &map)?;
    }
    Ok(joined)
}

/// Joins consecutive joinable geometries in place. Returns, for each old position, the position of
/// the geometry it ended up in.
fn join_geometries(geoms: &mut Vec<Geometry>, body: &[bool]) -> Vec<usize> {
    let mut out: Vec<Geometry> = Vec::with_capacity(geoms.len());
    let mut map = Vec::with_capacity(geoms.len());
    for g in geoms.drain(..) {
        if let Some(last) = out.last_mut() {
            if let Some(joined) = can_join(last, &g, body)
                .then(|| join_pair(last, &g))
                .flatten()
            {
                *last = joined;
                map.push(out.len() - 1);
                continue;
            }
        }
        map.push(out.len());
        out.push(g);
    }
    *geoms = out;
    map
}

fn can_join(a: &Geometry, b: &Geometry, body: &[bool]) -> bool {
    let joinable_extras = |d: &Dict| {
        d.keys_str()
            .all(|k| [BOX_MIN, BOX_MAX, BOX_W].contains(&k) || SOURCE_BUFFER_KEYS.contains(&k))
    };
    let is_body = usize::try_from(a.shader_index)
        .ok()
        .and_then(|i| body.get(i).copied())
        .unwrap_or(false);
    is_body
        && a.shader_index == b.shader_index
        && a.bone_palette == b.bone_palette
        && a.encoded.is_none()
        && b.encoded.is_none()
        && joinable_extras(&a.extras)
        && joinable_extras(&b.extras)
        && a.vertices.count() + b.vertices.count() <= MAX_JOINED_VERTICES
}

fn join_pair(a: &Geometry, b: &Geometry) -> Option<Geometry> {
    let vertices = join_vertices(&a.vertices, &b.vertices)?;
    let indices = join_indices(&a.indices, &b.indices, a.vertices.count())?;
    let mut extras = a.extras.clone();
    for k in SOURCE_BUFFER_KEYS.into_iter().chain([BOX_W]) {
        extras.remove(k);
    }
    union_box(&mut extras, &b.extras);
    Some(Geometry {
        vertices,
        indices,
        shader_index: a.shader_index,
        bone_palette: a.bone_palette.clone(),
        aabb_min: None,
        aabb_max: None,
        encoded: None,
        extras,
    })
}

/// Same element type and row shape: rows can be concatenated.
fn same_rows(a: &NdArray, b: &NdArray) -> bool {
    a.dtype == b.dtype
        && a.descr == b.descr
        && !a.shape.is_empty()
        && a.shape.len() == b.shape.len()
        && a.shape[1..] == b.shape[1..]
}

fn concat_rows(a: &NdArray, b: &NdArray) -> Option<NdArray> {
    if !same_rows(a, b) {
        return None;
    }
    let mut out = a.clone();
    out.shape[0] += b.shape[0];
    out.data.extend_from_slice(&b.data);
    Some(out)
}

/// Concatenates an optional stream that both sides must have or both must lack: `Ok(None)` when
/// both lack it, `Err(())` when only one has it or the rows differ.
fn concat_opt(a: Option<&NdArray>, b: Option<&NdArray>) -> Result<Option<NdArray>, ()> {
    match (a, b) {
        (None, None) => Ok(None),
        (Some(x), Some(y)) => concat_rows(x, y).map(Some).ok_or(()),
        _ => Err(()),
    }
}

fn concat_streams(a: &[Option<NdArray>], b: &[Option<NdArray>]) -> Option<Vec<Option<NdArray>>> {
    if a.len() != b.len() {
        return None;
    }
    a.iter()
        .zip(b)
        .map(|(x, y)| concat_opt(x.as_ref(), y.as_ref()))
        .collect::<Result<_, _>>()
        .ok()
}

fn join_vertices(a: &VertexData, b: &VertexData) -> Option<VertexData> {
    let plain = |v: &VertexData| v.extra_tangents.0.is_empty() && v.extra_streams.0.is_empty();
    if !plain(a) || !plain(b) {
        return None;
    }
    let opt = |x: &Option<NdArray>, y: &Option<NdArray>| concat_opt(x.as_ref(), y.as_ref()).ok();
    Some(VertexData {
        positions: concat_rows(&a.positions, &b.positions)?,
        normals: opt(&a.normals, &b.normals)?,
        tangents: opt(&a.tangents, &b.tangents)?,
        extra_tangents: a.extra_tangents.clone(),
        uvs: concat_streams(&a.uvs, &b.uvs)?,
        colors: concat_streams(&a.colors, &b.colors)?,
        blend_indices: opt(&a.blend_indices, &b.blend_indices)?,
        blend_weights: opt(&a.blend_weights, &b.blend_weights)?,
        extra_streams: a.extra_streams.clone(),
    })
}

/// Appends `b`'s triangles to `a`'s with `b`'s vertex ids moved past `a`'s `offset` vertices, in
/// `a`'s index type. `None` when an id is negative or does not fit that type.
fn join_indices(a: &NdArray, b: &NdArray, offset: usize) -> Option<NdArray> {
    if !same_rows(a, b) {
        return None;
    }
    let offset = i128::try_from(offset).ok()?;
    let ids: Vec<i128> = (0..a.size())
        .map(|i| a.get_int(i))
        .chain((0..b.size()).map(|i| b.get_int(i) + offset))
        .collect();
    let mut shape = a.shape.clone();
    shape[0] += b.shape[0];
    Some(match a.dtype {
        DType::U16 => NdArray::from_u16(shape, &cast_ids(&ids)?),
        DType::U32 => NdArray::from_u32(shape, &cast_ids(&ids)?),
        DType::I32 => NdArray::from_i32(shape, &cast_ids(&ids)?),
        DType::I64 => NdArray::from_i64(shape, &cast_ids(&ids)?),
        _ => return None,
    })
}

/// `None` when an id does not fit `T`.
fn cast_ids<T: TryFrom<i128>>(ids: &[i128]) -> Option<Vec<T>> {
    ids.iter().map(|&x| T::try_from(x).ok()).collect()
}

/// Combines the source bounding box in `b` into `a`; drops it when either side has none.
fn union_box(a: &mut Dict, b: &Dict) {
    let corner = |d: &Dict, k: &str| d.get(k).and_then(Value::as_nd).map(NdArray::to_f32);
    for (key, pick) in [
        (BOX_MIN, f32::min as fn(f32, f32) -> f32),
        (BOX_MAX, f32::max),
    ] {
        let (Some(x), Some(y)) = (corner(a, key), corner(b, key)) else {
            a.remove(key);
            continue;
        };
        let merged: Vec<f32> = x.iter().zip(&y).map(|(&p, &q)| pick(p, q)).collect();
        a.set(
            key,
            Value::Nd(NdArray::from_f32(vec![merged.len()], &merged)),
        );
    }
}

/// Moves the glass block's per-window geometry ids (raw bytes and the reader's parsed copy) to the
/// joined positions of the first model. A fragment without a glass block is left as it is.
pub(super) fn remap_glass_geometries(extras: &mut Dict, map: &[usize]) -> Result<(), String> {
    let Some(glass) = extras.get_mut(GLASS_KEY).and_then(Value::as_dict_mut) else {
        return Ok(());
    };
    let mut offsets = vec![];
    if let Some(Value::List(windows)) = glass.get_mut("windows") {
        for w in windows.iter_mut().filter_map(Value::as_dict_mut) {
            let at = w.get("offset_in_block").and_then(Value::as_int);
            let at = at
                .and_then(|o| usize::try_from(o).ok())
                .ok_or("vehicle glass window without an offset")?;
            let old = usize::try_from(
                w.get(GLASS_GEOMETRY_FIELD)
                    .and_then(Value::as_int)
                    .unwrap_or(-1),
            )
            .map_err(|_| "vehicle glass window without a geometry id")?;
            let new = new_geometry_id(map, old)?;
            w.set(GLASS_GEOMETRY_FIELD, i64::from(new));
            offsets.push((at + GLASS_GEOMETRY_OFFSET, new));
        }
    }
    if let Some(Value::Bytes(raw)) = glass.get_mut("raw") {
        for (at, new) in offsets {
            let field = raw
                .get_mut(at..at + 2)
                .ok_or("vehicle glass window outside its block")?;
            field.copy_from_slice(&new.to_le_bytes());
        }
    }
    Ok(())
}

fn new_geometry_id(map: &[usize], old: usize) -> Result<u16, String> {
    // A window pointing past the model is left for the glass converter to reject as before.
    let new = map.get(old).copied().unwrap_or(old);
    u16::try_from(new).map_err(|_| format!("vehicle glass geometry id {new} does not fit 16 bits"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRI: [[u32; 3]; 1] = [[0, 1, 2]];
    const BODY: [bool; 2] = [true, false];

    fn chunk(shader: i64, first: f32, verts: usize, tris: &[[u32; 3]]) -> Geometry {
        let mut g = Geometry::default();
        let pos: Vec<f32> = (0..verts)
            .flat_map(|i| [first + i as f32, 0.0, 0.0])
            .collect();
        g.vertices.positions = NdArray::from_f32(vec![verts, 3], &pos);
        let uv = NdArray::from_f32(vec![verts, 2], &vec![0.5; verts * 2]);
        g.vertices.uvs = vec![Some(uv), None];
        g.indices = NdArray::from_u32(vec![tris.len(), 3], &tris.concat());
        g.shader_index = shader;
        g.bone_palette = Some(vec![0, 3, 7]);
        let lo = [first, -1.0, -1.0];
        let hi = [first + verts as f32, 1.0, 1.0];
        g.extras
            .set(BOX_MIN, Value::Nd(NdArray::from_f32(vec![3], &lo)));
        g.extras
            .set(BOX_MAX, Value::Nd(NdArray::from_f32(vec![3], &hi)));
        g.extras.set(
            BOX_W,
            Value::Tuple(vec![Value::Float(0.0), Value::Float(0.0)]),
        );
        g.extras.set("vertex_stride", 52i64);
        g
    }

    fn corner(g: &Geometry, k: &str) -> Vec<f32> {
        g.extras.get(k).and_then(Value::as_nd).unwrap().to_f32()
    }

    #[test]
    fn consecutive_body_chunks_join_losslessly() {
        let mut geoms = vec![
            chunk(0, 0.0, 3, &TRI),
            chunk(0, 10.0, 4, &[[0, 1, 2], [1, 2, 3]]),
        ];
        assert_eq!(join_geometries(&mut geoms, &BODY), vec![0, 0]);
        assert_eq!(geoms.len(), 1);
        let g = &geoms[0];
        assert_eq!(g.vertices.positions.shape, vec![7, 3]);
        assert_eq!(g.vertices.positions.to_f32()[9..12], [10.0, 0.0, 0.0]);
        assert_eq!(g.vertices.uvs[0].as_ref().unwrap().shape, vec![7, 2]);
        assert!(g.vertices.uvs[1].is_none());
        assert_eq!(g.indices.shape, vec![3, 3]);
        assert_eq!(g.indices.to_u32(), vec![0, 1, 2, 3, 4, 5, 4, 5, 6]);
        assert_eq!(g.bone_palette, Some(vec![0, 3, 7]));
        assert_eq!(corner(g, BOX_MIN), vec![0.0, -1.0, -1.0]);
        assert_eq!(corner(g, BOX_MAX), vec![14.0, 1.0, 1.0]);
        assert!(!g.extras.contains(BOX_W));
        assert!(!g.extras.contains("vertex_stride"));
    }

    #[test]
    fn index_type_is_kept() {
        let mut a = chunk(0, 0.0, 3, &TRI);
        let mut b = chunk(0, 10.0, 3, &TRI);
        for g in [&mut a, &mut b] {
            g.indices = NdArray::from_u16(vec![1, 3], &[0, 1, 2]);
        }
        let mut geoms = vec![a, b];
        join_geometries(&mut geoms, &BODY);
        assert_eq!(geoms[0].indices.dtype, DType::U16);
        assert_eq!(geoms[0].indices.to_u16(), vec![0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn different_material_palette_or_non_body_chunks_stay_apart() {
        let mut other_palette = chunk(0, 10.0, 3, &TRI);
        other_palette.bone_palette = Some(vec![0, 3]);
        let no_material = chunk(-1, 40.0, 3, &TRI);
        let mut geoms = vec![
            chunk(0, 0.0, 3, &TRI),
            other_palette,
            chunk(1, 20.0, 3, &TRI),
            chunk(1, 30.0, 3, &TRI),
            no_material.clone(),
            no_material,
        ];
        assert_eq!(join_geometries(&mut geoms, &BODY), vec![0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn joined_geometry_stays_within_the_vertex_limit() {
        let half = MAX_JOINED_VERTICES / 2;
        let mut geoms = vec![
            chunk(0, 0.0, half, &TRI),
            chunk(0, 1.0, half, &TRI),
            chunk(0, 2.0, 3, &TRI),
        ];
        assert_eq!(join_geometries(&mut geoms, &BODY), vec![0, 0, 1]);
        let counts: Vec<usize> = geoms.iter().map(|g| g.vertices.count()).collect();
        assert_eq!(counts, vec![MAX_JOINED_VERTICES, 3]);
    }

    #[test]
    fn mismatched_vertex_streams_stay_apart() {
        let mut no_uv = chunk(0, 10.0, 3, &TRI);
        no_uv.vertices.uvs = vec![None, None];
        let mut geoms = vec![chunk(0, 0.0, 3, &TRI), no_uv];
        assert_eq!(join_geometries(&mut geoms, &BODY), vec![0, 1]);
    }

    #[test]
    fn glass_windows_follow_their_geometry() {
        // Two windows at offsets 32 and 160 point at geometries 3 and 5; after joining 0-2 they are 1 and 3.
        let map = [0, 0, 0, 1, 2, 3];
        let mut raw = vec![0u8; 288];
        let mut windows = vec![];
        for (at, old) in [(32usize, 3u16), (160, 5)] {
            raw[at + GLASS_GEOMETRY_OFFSET..at + GLASS_GEOMETRY_OFFSET + 2]
                .copy_from_slice(&old.to_le_bytes());
            let mut w = Dict::new();
            w.set("offset_in_block", at as i64);
            w.set(GLASS_GEOMETRY_FIELD, i64::from(old));
            windows.push(Value::Dict(w));
        }
        let mut glass = Dict::new();
        glass.set("raw", Value::Bytes(raw));
        glass.set("windows", Value::List(windows));
        let mut extras = Dict::new();
        extras.set(GLASS_KEY, Value::Dict(glass));

        remap_glass_geometries(&mut extras, &map).unwrap();

        let glass = extras.get(GLASS_KEY).unwrap();
        let raw = glass.get("raw").and_then(Value::as_bytes).unwrap();
        let id_at = |at: usize| {
            u16::from_le_bytes([
                raw[at + GLASS_GEOMETRY_OFFSET],
                raw[at + GLASS_GEOMETRY_OFFSET + 1],
            ])
        };
        assert_eq!((id_at(32), id_at(160)), (1, 3));
        let parsed: Vec<i128> = glass
            .get("windows")
            .and_then(Value::as_seq)
            .unwrap()
            .iter()
            .map(|w| w.get(GLASS_GEOMETRY_FIELD).and_then(Value::as_int).unwrap())
            .collect();
        assert_eq!(parsed, vec![1, 3]);
    }

    #[test]
    fn fragment_without_glass_is_unchanged() {
        let mut extras = Dict::new();
        remap_glass_geometries(&mut extras, &[0, 0]).unwrap();
        assert!(extras.is_empty());
    }
}
