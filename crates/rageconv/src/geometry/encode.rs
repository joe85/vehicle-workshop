//! Port of rageconv/geometry/encode.py.
//!
//! `EncodedGeometry` is shared with the writer (gta6::synth) and owned by the lead; the geometry port adds
//! `encode_geometry` and helpers.
use crate::ir::Geometry;
use crate::pyobj;
use crate::value::{Dict, NdArray, Value};

pyobj! {
    pub struct EncodedGeometry = "EncodedGeometry" {
        /// GPU bytes for the 0x1601 buffer object
        pub vertex_block: Vec<u8>,
        /// 0x140 CPU bytes (vertex buffer object +0x40)
        pub declaration: Vec<u8>,
        /// GPU bytes for the 0x1380 buffer object
        pub meshlet_block: Vec<u8>,
        pub vertex_count: i64,
        pub triangle_count: i64,
        pub meshlet_count: i64,
        pub vertex_list_length: i64,
        /// CPU meshlet holder fields: m, t, L, flag30, low byte
        pub holder: Dict,
        /// new vertex i = source vertex remap[i]
        pub remap: NdArray,
        /// slot -> (fmt, offset, elem size)
        pub layout: Dict,
        pub quant: Value,
        pub report: Vec<Value>,
    }
}

impl EncodedGeometry {
    pub fn vertex_words(&self) -> usize {
        self.vertex_block.len() / 4
    }
    pub fn meshlet_words(&self) -> usize {
        self.meshlet_block.len() / 4
    }
    /// Joints are stored per vertex (slot 8), not once for the whole geometry.
    pub fn joint_stream(&self) -> bool {
        self.layout.get_key(&Value::Int(8)).is_some()
    }
    /// Every meshlet start fits its 16-bit field.
    pub fn starts_fit(&self) -> bool {
        self.triangle_count.max(self.vertex_list_length) as usize <= M::MAX_START
    }
}

/// Encodes a geometry, halving its triangle list until every piece passes [`EncodedGeometry::starts_fit`].
pub fn encode_in_pieces<T>(
    g: Geometry,
    encode: &mut dyn FnMut(&Geometry) -> Result<T, String>,
    encoded: fn(&T) -> &EncodedGeometry,
) -> Result<Vec<(Geometry, T)>, String> {
    let whole = encode(&g)?;
    let count = g.indices.shape.first().copied().unwrap_or(0);
    if encoded(&whole).starts_fit() || count < 2 {
        return Ok(vec![(g, whole)]);
    }
    let mut out = vec![];
    for first in [true, false] {
        let mask: Vec<bool> = (0..count).map(|t| (t < count / 2) == first).collect();
        out.extend(encode_in_pieces(crate::gta6::lamp_lenses::_subset(&g, &mask), encode, encoded)?);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------- behaviour
// (geometry area) Port of encode_geometry / permute_vertexdata / holder_word / decode_geometry.
use super::formats::Quant;
use super::meshlets as M;
use super::npx::{ints, ncols, rows_f32, take_rows};
use super::vertexblock as VB;
use crate::ir::VertexData;

/// `vd` with every per-vertex array reordered: new vertex i = old vertex order[i].
pub fn permute_vertexdata(vd: &VertexData, order: &[i64]) -> VertexData {
    let p = |a: &NdArray| take_rows(a, order);
    VertexData {
        positions: p(&vd.positions),
        normals: vd.normals.as_ref().map(p),
        tangents: vd.tangents.as_ref().map(p),
        extra_tangents: crate::pyobj::StrMap(
            vd.extra_tangents
                .0
                .iter()
                .map(|(k, v)| (k.clone(), p(v)))
                .collect(),
        ),
        uvs: vd.uvs.iter().map(|u| u.as_ref().map(p)).collect(),
        colors: vd.colors.iter().map(|c| c.as_ref().map(p)).collect(),
        blend_indices: vd.blend_indices.as_ref().map(p),
        blend_weights: vd.blend_weights.as_ref().map(p),
        extra_streams: crate::pyobj::StrMap(
            vd.extra_streams
                .0
                .iter()
                .map(|(k, v)| (k.clone(), p(v)))
                .collect(),
        ),
    }
}

/// Optional arguments of `encode_geometry` (Python keyword defaults in `Default`).
#[derive(Clone, Debug)]
pub struct EncodeOptions<'a> {
    pub layout: Option<&'a VB::Layout>,
    pub quant: Option<&'a Quant>,
    pub palette_count: Option<i64>,
    pub rigid_bone: Option<i64>,
    /// "greedy" (the only builder the conversion uses; "meshopt" is not ported)
    pub builder: &'a str,
    pub reorder: bool,
    pub isolate_bones: &'a [i64],
}

impl Default for EncodeOptions<'_> {
    fn default() -> Self {
        EncodeOptions {
            layout: None,
            quant: None,
            palette_count: None,
            rigid_bone: None,
            builder: "greedy",
            reorder: true,
            isolate_bones: &[],
        }
    }
}

fn unique_sorted(mut v: Vec<i64>) -> Vec<i64> {
    v.sort_unstable();
    v.dedup();
    v
}

/// Encode one geometry (see encode.py `encode_geometry`). `indices`: (t,3) triangle list into vd.
pub fn encode_geometry(
    vd: &VertexData,
    indices: &NdArray,
    opts: &EncodeOptions,
) -> Result<EncodedGeometry, String> {
    let flat = ints(indices);
    let mut tris: Vec<[i64; 3]> = flat.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
    let n = vd.count();
    let mut report: Vec<String> = vec![];
    if tris.is_empty() {
        return Err("geometry without triangles".into());
    }
    if flat.iter().any(|&x| x < 0 || x >= n as i64) {
        return Err("triangle index outside the vertex range".into());
    }
    let ndeg = tris
        .iter()
        .filter(|t| t[0] == t[1] || t[1] == t[2] || t[0] == t[2])
        .count();
    if ndeg > 0 {
        report.push(format!(
            "approximation: removed {ndeg} degenerate triangles (repeated index)"
        ));
        tris.retain(|t| !(t[0] == t[1] || t[1] == t[2] || t[0] == t[2]));
    }
    let ut: Vec<[usize; 3]> = tris.iter().map(|t| t.map(|x| x as usize)).collect();
    let mut mls: Vec<M::Meshlet> = if opts.builder == "greedy"
        && !opts.isolate_bones.is_empty()
        && vd.blend_indices.as_ref().is_some_and(|b| ncols(b) == 1)
        && !ut.is_empty()
    {
        let bi = vd.blend_indices.as_ref().unwrap();
        let groups: Vec<i64> = ut
            .iter()
            .map(|t| {
                let ids = t.map(|v| bi.get_int(v) as i64);
                if ids[0] == ids[1] && ids[0] == ids[2] && opts.isolate_bones.contains(&ids[0]) {
                    ids[0]
                } else {
                    -1
                }
            })
            .collect();
        let mut out = vec![];
        let mut start = 0;
        for i in 1..=ut.len() {
            if i == ut.len() || groups[i] != groups[i - 1] {
                out.extend(M::greedy_meshlets(&ut[start..i], M::MAX_VERTS, M::MAX_TRIS));
                start = i;
            }
        }
        out
    } else if opts.builder == "greedy" {
        M::greedy_meshlets(&ut, M::MAX_VERTS, M::MAX_TRIS)
    } else if opts.builder == "meshopt" {
        return Err("builder 'meshopt' (meshoptimizer binding) is not ported".into());
    } else {
        return Err(opts.builder.to_string());
    };
    let (vd, remap) = if opts.reorder {
        let mut seen = vec![-1i64; n];
        let mut order: Vec<i64> = vec![];
        for k in &mls {
            for &v in &k.vertices {
                if seen[v] < 0 {
                    seen[v] = order.len() as i64;
                    order.push(v as i64);
                }
            }
        }
        let unused: Vec<usize> = (0..n).filter(|&v| seen[v] < 0).collect();
        if !unused.is_empty() {
            report.push(format!(
                "info: {} vertices referenced by no triangle kept at the end",
                unused.len()
            ));
            for v in unused {
                seen[v] = order.len() as i64;
                order.push(v as i64);
            }
        }
        let vd2 = permute_vertexdata(vd, &order);
        for k in mls.iter_mut() {
            for v in k.vertices.iter_mut() {
                *v = seen[*v] as usize;
            }
        }
        (vd2, order)
    } else {
        (vd.clone(), (0..n as i64).collect())
    };
    if vd.count() > 0x10000 {
        return Err(
            "more than 65536 vertices: the u16 meshlet vertex list cannot address them; split"
                .into(),
        );
    }
    let ev = VB::encode(
        &vd,
        opts.layout,
        opts.quant,
        None,
        opts.palette_count,
        None,
        None,
    )?;
    report.extend(ev.report.iter().cloned());
    let lay = &ev.layout;
    let skinned = lay.contains(8);
    let weighted = skinned && lay.get(8).unwrap().0 != 0;
    let mut head_bits = 0u32;
    let mut per_meshlet: Option<Vec<u16>> = None;
    if !skinned {
        let bone = opts.rigid_bone.unwrap_or(0);
        if opts.rigid_bone.is_none() {
            report.push(
                "assumption: unskinned geometry given rigid bone 0 (meshlet head bits 17-28)"
                    .into(),
            );
        }
        if !(0..=0xFFF).contains(&bone) {
            return Err("rigid bone index must fit in 12 unsigned bits".into());
        }
        // Native rigid draws store the joint at bit 17 of the header, but
        // the per-meshlet table stores the same index without a shift.
        head_bits = (1 << 13) | ((bone as u32) << 1);
        per_meshlet = Some(vec![bone as u16; mls.len()]);
    } else if !weighted {
        let bi = vd.blend_indices.as_ref().unwrap();
        let k = ncols(bi);
        let idx: Vec<i64> = (0..vd.count()).map(|i| bi.get_int(i * k) as i64).collect();
        per_meshlet = Some(
            mls.iter()
                .map(|m| {
                    let u = unique_sorted(m.vertices.iter().map(|&v| idx[v]).collect());
                    if u.len() == 1 {
                        u[0] as u16
                    } else {
                        0xFFFF
                    }
                })
                .collect(),
        );
        if lay.get(8).unwrap().2 == 2 {
            head_bits = 1 << 1;
        }
    } else if lay.get(8).unwrap().0 != 0x8C {
        let w = vd.blend_weights.as_ref().unwrap();
        let bi = vd.blend_indices.as_ref().unwrap();
        let (kw, kb) = (ncols(w), ncols(bi));
        let bone: Vec<i64> = (0..vd.count())
            .map(|i| {
                let row: Vec<i128> = (0..kw).map(|j| w.get_int(i * kw + j)).collect();
                let mx = *row.iter().max().unwrap();
                if mx == 255 {
                    let am = row.iter().position(|&x| x == mx).unwrap();
                    bi.get_int(i * kb + am) as i64
                } else {
                    -1
                }
            })
            .collect();
        let pm: Vec<u16> = mls
            .iter()
            .map(|m| {
                let u = unique_sorted(m.vertices.iter().map(|&v| bone[v]).collect());
                if u.len() == 1 && u[0] >= 0 {
                    u[0] as u16
                } else {
                    0xFFFF
                }
            })
            .collect();
        if pm.iter().any(|&v| v != 0xFFFF) {
            per_meshlet = Some(pm);
        }
    }
    let positions = rows_f32::<3>(&vd.positions);
    let blk = M::build(&mls, &positions, per_meshlet.as_deref(), head_bits)?;
    let errs = M::validate(&blk, Some(vd.count()));
    if !errs.is_empty() {
        return Err(format!(
            "internal: built meshlet block invalid: {}",
            errs.join("; ")
        ));
    }
    let raw = M::serialize(&blk);
    let mut holder = Dict::new();
    holder.set("meshlet_count", Value::Int(blk.count() as i128));
    holder.set("triangle_count", Value::Int(blk.tri_count as i128));
    holder.set("vertex_list_length", Value::Int(blk.list_len as i128));
    holder.set("flag30", Value::Bool(blk.flag30()));
    holder.set("low_byte", Value::Int(if weighted { 0x00 } else { 0x80 }));
    let remap_arr = NdArray::from_i64(vec![remap.len()], &remap);
    Ok(EncodedGeometry {
        vertex_block: ev.block,
        declaration: ev.declaration,
        meshlet_block: raw,
        vertex_count: vd.count() as i64,
        triangle_count: blk.tri_count as i64,
        meshlet_count: blk.count() as i64,
        vertex_list_length: blk.list_len as i64,
        holder,
        remap: remap_arr,
        layout: match VB::layout_to_value(&ev.layout) {
            Value::Dict(d) => d,
            _ => unreachable!(),
        },
        quant: VB::quant_to_value(ev.quant.0, ev.quant.1, ev.quant.2),
        report: report.into_iter().map(Value::Str).collect(),
    })
}

/// u32 at meshlet holder +0x0C: low byte | vertex-list length << 8 | flag30 << 31.
pub fn holder_word(holder: &Dict) -> u32 {
    let g = |k: &str| holder.get(k).and_then(|v| v.as_int()).unwrap_or(0) as u64;
    let flag = holder.get("flag30").map_or(0, |v| {
        v.as_bool()
            .map(|b| b as u64)
            .unwrap_or_else(|| v.as_int().unwrap_or(0) as u64)
    });
    ((g("low_byte") | (g("vertex_list_length") & 0x7FFFFF) << 8 | flag << 31) & 0xFFFF_FFFF) as u32
}

/// Inverse helper: -> (VertexData, triangles (t,3)).
pub fn decode_geometry(
    vertex_block: &[u8],
    meshlet_block: &[u8],
    declaration: Option<&[u8]>,
) -> Result<(VertexData, Vec<[u32; 3]>), String> {
    let vb = VB::parse(vertex_block, declaration)?;
    let vd = VB::to_vertexdata(&vb)?;
    let mb = M::parse(meshlet_block)?;
    let errs = M::validate(&mb, Some(vb.count));
    if !errs.is_empty() {
        return Err(errs.join("; "));
    }
    Ok((vd, M::triangles(&mb)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rigid_header_matches_native_draws_and_unshifted_joint_table() {
        let vd = VertexData {
            positions: NdArray::from_f32(vec![3, 3], &[0., 0., 0., 1., 0., 0., 0., 1., 0.]),
            ..Default::default()
        };
        let indices = NdArray::from_u16(vec![1, 3], &[0, 1, 2]);
        let encode = |bone| {
            let opts = EncodeOptions {
                rigid_bone: Some(bone),
                ..Default::default()
            };
            encode_geometry(&vd, &indices, &opts)
        };
        for (bone, upper) in [(4, 0xe008), (165, 0xe14a), (62, 0xe07c), (5, 0xe00a)] {
            let block = M::parse(&encode(bone).unwrap().meshlet_block).unwrap();
            assert_eq!(block.head >> 16, upper);
            assert_eq!(block.per_meshlet.unwrap(), vec![bone as u16]);
        }
        assert!(!encode(4).unwrap().joint_stream());
        let mixed = VertexData {
            blend_indices: Some(NdArray::from_u16(vec![3, 1], &[4, 4, 5])),
            blend_weights: Some(NdArray::from_u8(vec![3, 1], &[255; 3])),
            ..vd.clone()
        };
        assert!(encode_geometry(&mixed, &indices, &EncodeOptions::default()).unwrap().joint_stream());
        assert!(encode(-1).is_err());
        assert!(encode(4096).is_err());
    }

    /// A start past 65,535 wraps to zero, and the game then draws another panel's triangles.
    #[test]
    fn oversized_geometry_becomes_pieces_with_the_same_triangles() {
        const VERTICES: usize = 400;
        const TRIANGLES: usize = 70_000;
        let positions: Vec<f32> = (0..VERTICES).flat_map(|v| [(v % 20) as f32, (v / 20) as f32, (v * v % 7) as f32]).collect();
        let faces: Vec<u32> = (0..TRIANGLES).flat_map(|t| [t, t + 1, t + 2].map(|v| (v % VERTICES) as u32)).collect();
        let g = Geometry {
            vertices: VertexData { positions: NdArray::from_f32(vec![VERTICES, 3], &positions), ..Default::default() },
            indices: NdArray::from_u32(vec![TRIANGLES, 3], &faces),
            shader_index: 4,
            ..Default::default()
        };
        let corners = |g: &Geometry| -> Vec<[f32; 3]> {
            let p = rows_f32::<3>(&g.vertices.positions);
            (0..g.indices.size()).map(|i| p[g.indices.get_int(i) as usize]).collect()
        };
        let mut encode = |g: &Geometry| encode_geometry(&g.vertices, &g.indices, &EncodeOptions::default());
        assert!(!encode(&g).unwrap().starts_fit());

        let pieces = encode_in_pieces(g.clone(), &mut encode, |e| e).unwrap();

        assert_eq!(pieces.len(), 2);
        assert!(pieces.iter().all(|(p, e)| e.starts_fit() && p.shader_index == 4));
        assert_eq!(pieces.iter().flat_map(|(p, _)| corners(p)).collect::<Vec<_>>(), corners(&g));
    }
}
