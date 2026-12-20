//! Port of rageconv/gta6/bvh.py: type-5 vehicle collision meshes. Leaves refer to contiguous polygon ranges.
//!
//! Numerics are float32 throughout, as in numpy (Python int/float literals are weak under NEP 50); `np.rint` is
//! round-half-even and float -> int16 casts truncate (values are integral and clipped first).
use crate::ir::ConversionReport;
use crate::npcompat::round_half_even;
use crate::value::{Dict, NdArray, Value};

/// All 561 type-5 vehicle records sampled on 1.0.2.1 use this margin.
pub const MARGIN: f32 = 0.005;

/// Result of [`quantize`]: `(lo, hi, center, quantum, encoded)` in Python.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub lo: [f32; 3],
    pub hi: [f32; 3],
    pub center: [f32; 3],
    pub quantum: [f32; 3],
    pub encoded: Vec<[i16; 3]>,
}

impl Frame {
    /// The Python tuple `(lo, hi, center, quantum, encoded)` with numpy arrays.
    pub fn to_value(&self) -> Value {
        let v3 = |a: [f32; 3]| Value::Nd(NdArray::from_f32(vec![3], &a));
        let flat: Vec<i16> = self.encoded.iter().flatten().copied().collect();
        Value::Tuple(vec![
            v3(self.lo),
            v3(self.hi),
            v3(self.center),
            v3(self.quantum),
            Value::Nd(NdArray::from_i16(vec![self.encoded.len(), 3], &flat)),
        ])
    }
}

/// Build the common geometry/tree frame. Include the margin in all three extents.
pub fn quantize(xyz: &[[f32; 3]]) -> Result<Frame, String> {
    if xyz.is_empty() || xyz.len() > 65535 || !xyz.iter().flatten().all(|v| v.is_finite()) {
        return Err("Invalid BVH vertices".into());
    }
    let (mut lo, mut hi) = (xyz[0], xyz[0]);
    for p in xyz {
        for j in 0..3 {
            lo[j] = lo[j].min(p[j]);
            hi[j] = hi[j].max(p[j]);
        }
    }
    let lo = lo.map(|v| v - MARGIN);
    let hi = hi.map(|v| v + MARGIN);
    let center = [0, 1, 2].map(|j| (lo[j] + hi[j]) / 2.0);
    let quantum = [0, 1, 2].map(|j| (hi[j] - lo[j]) / 65534.0);
    if !center.iter().all(|v| v.is_finite()) || !quantum.iter().all(|v| v.is_finite()) || quantum.iter().any(|&q| q <= 0.0)
    {
        return Err("Invalid BVH frame".into());
    }
    let encoded = xyz
        .iter()
        .map(|p| [0, 1, 2].map(|j| (round_half_even(((p[j] - center[j]) / quantum[j]) as f64) as f32).clamp(-32767.0, 32767.0) as i16))
        .collect();
    Ok(Frame { lo, hi, center, quantum, encoded })
}

/// Fit a preorder binary tree without reordering triangles, materials or neighbours.
///
/// A branch stores its subtree length. A leaf stores (first polygon, count).
/// Reverse traversal verifies both children before computing their parent's box.
pub fn refit(
    vertices: &[[f32; 3]],
    triangles: &[[usize; 3]],
    lo: [f32; 3],
    hi: [f32; 3],
    margin: f32,
    topology: &[(i64, i64)],
) -> Result<Vec<u8>, String> {
    if triangles.is_empty() || triangles.len() > 65535 || topology.is_empty() || topology.len() > 65535 {
        return Err("Invalid BVH polygon or node count".into());
    }
    if triangles.iter().flatten().any(|&v| v >= vertices.len()) {
        return Err("BVH polygon vertex outside vertex array".into());
    }
    let center = [0, 1, 2].map(|j| (lo[j] + hi[j]) / 2.0);
    let scale = [0, 1, 2].map(|j| 65534f32 / (hi[j] - lo[j]));
    let n = topology.len();
    let mut boxes = vec![[[0i16; 3]; 2]; n];
    let mut sizes = vec![1i64; n];
    let mut seen = vec![false; triangles.len()];
    let mut raw = vec![0u8; 16 * n];
    let to_i16 = |v: f32| v.clamp(-32768.0, 32767.0) as i16;
    for i in (0..n).rev() {
        let (first, count) = topology[i];
        if count != 0 {
            let end = first + count;
            if first < 0 || count < 0 || end > triangles.len() as i64 || seen[first as usize..end as usize].iter().any(|&s| s) {
                return Err("Invalid or overlapping BVH leaf range".into());
            }
            let (mut mn, mut mx) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
            for t in first as usize..end as usize {
                seen[t] = true;
                for &v in &triangles[t] {
                    for j in 0..3 {
                        mn[j] = mn[j].min(vertices[v][j]);
                        mx[j] = mx[j].max(vertices[v][j]);
                    }
                }
            }
            boxes[i] = [
                [0, 1, 2].map(|j| to_i16(((mn[j] - margin - center[j]) * scale[j]).floor())),
                [0, 1, 2].map(|j| to_i16(((mx[j] + margin - center[j]) * scale[j]).ceil())),
            ];
        } else {
            let left = i + 1;
            if left >= n {
                return Err("Missing BVH subtree".into());
            }
            let right = left as i64 + sizes[left];
            if right >= n as i64 || first != 1 + sizes[left] + sizes[right as usize] {
                return Err("Invalid BVH subtree length".into());
            }
            let right = right as usize;
            sizes[i] = first;
            boxes[i] = [
                [0, 1, 2].map(|j| boxes[left][0][j].min(boxes[right][0][j])),
                [0, 1, 2].map(|j| boxes[left][1][j].max(boxes[right][1][j])),
            ];
        }
        let o = 16 * i;
        for (k, v) in boxes[i].iter().flatten().enumerate() {
            raw[o + 2 * k..o + 2 * k + 2].copy_from_slice(&v.to_le_bytes());
        }
        for (k, v) in [first, count].into_iter().enumerate() {
            let v = u16::try_from(v).map_err(|_| "ushort format requires 0 <= number <= (0x7fff * 2 + 1)".to_string())?;
            raw[o + 12 + 2 * k..o + 14 + 2 * k].copy_from_slice(&v.to_le_bytes());
        }
    }
    if sizes[0] != n as i64 || !seen.iter().all(|&s| s) {
        return Err("Incomplete BVH coverage".into());
    }
    Ok(raw)
}

fn rows3_f32(a: &NdArray) -> Vec<[f32; 3]> {
    (0..a.shape[0]).map(|i| [0, 1, 2].map(|j| a.get_f64(3 * i + j) as f32)).collect()
}

/// Translate the triangle-only type-5 layout measured in native vehicles.
///
/// `translate_polygons(raw, vertices, report)` is the caller's polygon translator (Python passes it in);
/// `fields` is updated in place like `dict.update`. Returns `dict(vertices=, bvh_nodes=, polygons=)`.
pub fn translate<F>(x: &Dict, fields: &mut Dict, translate_polygons: F, report: &mut ConversionReport) -> Result<Dict, String>
where
    F: FnOnce(&Value, &[[f64; 3]], &mut ConversionReport) -> Result<Value, String>,
{
    let polygons = x.get("polygons").ok_or("KeyError: 'polygons'")?;
    let types = polygons.get("types").and_then(Value::as_nd).ok_or("KeyError: 'types'")?;
    if (0..types.size()).any(|i| types.get_int(i) != 0) {
        return Err("Type-5 vehicle BVH contains non-triangle collision primitives".into());
    }
    let tree = x.get("bvh").filter(|t| !t.is_none());
    let nodes = tree.and_then(|t| t.get("nodes")).and_then(Value::as_nd);
    let count = tree.and_then(|t| t.get("raw")).and_then(|r| r.get("nodes_count")).and_then(Value::as_int);
    let (nodes, count) = match (nodes, count) {
        (Some(n), Some(c)) if 0 < c && c <= n.shape[0] as i128 => (n, c as usize),
        _ => return Err("Missing or truncated collision BVH".into()),
    };
    let rec = nodes.dtype.size();
    let i16_at = |o: usize| i16::from_le_bytes([nodes.data[o], nodes.data[o + 1]]) as i64;
    let topology: Vec<(i64, i64)> = (0..count).map(|i| (i16_at(i * rec + 12), i16_at(i * rec + 14))).collect();
    let frame = quantize(&rows3_f32(x.get("vertices").and_then(Value::as_nd).ok_or("KeyError: 'vertices'")?))?;
    let (lo, hi, center, q) = (frame.lo, frame.hi, frame.center, frame.quantum);
    let vertices: Vec<[f32; 3]> = frame.encoded.iter().map(|e| [0, 1, 2].map(|j| e[j] as f32 * q[j] + center[j])).collect();
    let tv = polygons.get("tri_vertices").and_then(Value::as_nd).ok_or("KeyError: 'tri_vertices'")?;
    let triangles: Vec<[usize; 3]> = (0..tv.shape[0]).map(|i| [0, 1, 2].map(|j| tv.get_int(3 * i + j) as usize)).collect();
    let nodes_raw = refit(&vertices, &triangles, lo, hi, MARGIN, &topology)?;
    let te = polygons.get("tri_edges").and_then(Value::as_nd).ok_or("KeyError: 'tri_edges'")?;
    let closed = !(0..te.size()).any(|i| te.get_int(i) == 0xffff);
    let fl = |a: &[f32]| Value::List(a.iter().map(|&v| Value::Float(v as f64)).collect());
    let m = MARGIN;
    fields.set("flags", Value::Int(0x41));
    fields.set("box_min", fl(&lo));
    fields.set("box_max_margin", fl(&[hi[0], hi[1], hi[2], m]));
    fields.set("centre", fl(&[center[0], center[1], center[2], m / 2.0]));
    fields.set("quantum", fl(&[q[0], q[1], q[2], m / 65534.0]));
    fields.set("inertia_volume", Value::List(vec![Value::Float(1.0); 4]));
    fields.set(
        "unk_d8",
        Value::List([0, closed as i128, 1, 0, 0, 0, 0, 0].into_iter().map(Value::Int).collect()),
    );
    let raw = polygons.get("raw").ok_or("KeyError: 'raw'")?;
    let npoly = raw.as_nd().map(|a| a.shape[0]).or_else(|| raw.as_seq().map(<[Value]>::len)).unwrap_or(0);
    report.add("info", "collision", format!("Refitted {} BVH nodes for {} triangles", topology.len(), npoly));
    let as_f64: Vec<[f64; 3]> = vertices.iter().map(|v| v.map(|c| c as f64)).collect();
    let polys = translate_polygons(raw, &as_f64, report)?;
    let mut out = Dict::new();
    out.set("vertices", Value::List(frame.encoded.iter().flatten().map(|&v| Value::Int(v as i128)).collect()));
    out.set("bvh_nodes", Value::Bytes(nodes_raw));
    out.set("polygons", polys);
    Ok(out)
}
