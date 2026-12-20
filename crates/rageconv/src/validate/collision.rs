//! Port of rageconv/validate/collision.py: independent checks for type-5 collision geometry inside vehicle
//! fragments.
use super::mem::{opts, Mem, PyResult};
use std::collections::HashSet;

/// `np.allclose(a, b, rtol=rtol)` (atol 1e-8; equal infinities are close, NaN never is).
pub fn allclose(a: &[f64], b: &[f64], rtol: f64, atol: f64) -> bool {
    a.iter().zip(b).all(|(&x, &y)| {
        if x.is_infinite() || y.is_infinite() {
            return x == y;
        }
        (x - y).abs() <= atol + rtol * y.abs()
    })
}

/// `check_bounds(m, root, where)`.
pub fn check_bounds(m: &mut Mem, root: i64, where_: &str) -> PyResult<()> {
    let mut pending = vec![root];
    let mut seen = HashSet::new();
    while let Some(at) = pending.pop() {
        if !seen.insert(at) {
            continue;
        }
        let w = format!("{where_}.bound@0x{:X}", at);
        let kind = m.u8(at + 0x10)?;
        if kind == 5 {
            if m.claim('V', at, 0x150, "geometry BVH", &w) {
                check_geometry(m, at, &w)?;
            }
        } else if kind == 6 && m.claim('V', at, 0xB0, "composite", &w) {
            let n = m.u16(at + 0x98)? as i64;
            if n > 4096 || n > m.u16(at + 0x9A)? as i64 {
                m.err("bound.count", &w, "Invalid composite child count");
                continue;
            }
            let table = m.ptr(at + 0x70, &w, "children", opts().size(8 * n).req(n != 0))?;
            if let Some(table) = table {
                m.claim('V', table, 8 * n, "composite children", &w);
                for i in 0..n {
                    if let Some(child) =
                        m.ptr(table + 8 * i, &w, "child", opts().size(0x11).align(16))?
                    {
                        pending.push(child);
                    }
                }
            }
        }
    }
    Ok(())
}

fn block(m: &mut Mem, slot: i64, size: i64, kind: &str, w: &str) -> PyResult<Option<i64>> {
    let at = m.ptr(slot, w, kind, opts().align(16).size(size).req(true))?;
    if let Some(at) = at {
        m.claim('V', at, size, kind, w);
    }
    Ok(at)
}

fn u16s(m: &Mem, off: i64, n: usize) -> Vec<u16> {
    (0..n)
        .map(|i| u16::from_le_bytes([m.v[off as usize + 2 * i], m.v[off as usize + 2 * i + 1]]))
        .collect()
}

/// `check_geometry(m, b, w)`.
pub fn check_geometry(m: &mut Mem, b: i64, w: &str) -> PyResult<()> {
    let (nv, nt, nm) = (
        m.u32(b + 0xD0)? as i64,
        m.u32(b + 0xD4)? as i64,
        m.u8(b + 0x120)? as i64,
    );
    if !(0 < nv && nv <= 65535 && 0 < nt && nt <= 65535 && nm != 0) {
        m.err("bvh.count", w, "Invalid vertex, polygon or material count");
        return Ok(());
    }
    let mut layout_bad = m.u8(b + 0x11)? != 0x41 || m.u32(b + 0x84)? as i64 != nv;
    if !layout_bad {
        for slot in [0x78, 0xC0, 0xC8, 0x108] {
            if m.u64(b + slot)? != 0 {
                layout_bad = true;
                break;
            }
        }
    }
    if layout_bad {
        m.err(
            "bvh.layout",
            w,
            "Unexpected flags, hull count or plain geometry buffers",
        );
    }
    let vertices = block(m, b + 0xB0, nv * 6, "BVH vertices", w)?;
    let polygons = block(m, b + 0x88, nt * 16, "BVH triangles", w)?;
    block(m, b + 0xF0, nm * 8, "BVH materials", w)?;
    let indices = block(m, b + 0x118, nt, "BVH material indices", w)?;
    let tree = block(m, b + 0x130, 0x70, "BVH tree", w)?;
    let (Some(vertices), Some(polygons), Some(indices), Some(tree)) =
        (vertices, polygons, indices, tree)
    else {
        return Ok(());
    };
    let (count, capacity) = (m.u32(tree + 0x58)? as i64, m.u32(tree + 0x5C)? as i64);
    if !(0 < count && count <= capacity.min(2 * nt - 1)) || capacity > 0x100000 {
        m.err("bvh.nodes", w, "Invalid node count or capacity");
        return Ok(());
    }
    let Some(nodes) = block(m, tree + 0x50, capacity * 16, "BVH nodes", w)? else {
        return Ok(());
    };
    let mx = m.v[indices as usize..(indices + nt) as usize]
        .iter()
        .copied()
        .max()
        .unwrap_or(0) as i64;
    if mx >= nm {
        m.err("bvh.material", w, "Polygon material outside table");
    }
    let nt_u = nt as usize;
    let tris = u16s(m, polygons, 8 * nt_u); // (nt, 8)
    let tri = |t: usize, c: usize| tris[8 * t + c] as i64;
    let any_type = (0..nt_u).any(|t| tri(t, 1) >> 8 != 0);
    let vmax = (0..nt_u)
        .flat_map(|t| (2..5).map(move |c| (t, c)))
        .map(|(t, c)| tri(t, c))
        .max()
        .unwrap();
    let bad_adj = (0..nt_u).any(|t| (5..8).any(|c| tri(t, c) != 65535 && tri(t, c) >= nt));
    if any_type || vmax >= nv || bad_adj {
        m.err(
            "bvh.triangle",
            w,
            "Invalid triangle type, vertex or neighbour",
        );
        return Ok(());
    }
    let open = (0..nt_u).any(|t| (5..8).any(|c| tri(t, c) == 65535));
    if m.u8(b + 0xD9)? as i64 != (!open) as i64 {
        m.err("bvh.closed", w, "Closed flag disagrees with open edges");
    }
    let q = m.f32n(tree + 0x40, 3)?;
    let c = m.f32n(tree + 0x20, 3)?;
    let lo_frame = m.f32n(b + 0x30, 3)?;
    let hi_frame = m.f32n(b + 0x20, 3)?;
    let frame_bad = (|| -> PyResult<bool> {
        if m.u32(tree + 12)? != 1
            || !c.iter().all(|x| x.is_finite())
            || !q.iter().all(|x| x.is_finite())
        {
            return Ok(true);
        }
        if q.iter().any(|&x| x <= 0.0) {
            return Ok(true);
        }
        let ext: Vec<f64> = (0..3).map(|k| hi_frame[k] - lo_frame[k]).collect();
        let q65: Vec<f64> = q.iter().map(|x| x * 65534.0).collect();
        if !allclose(&ext, &q65, 1e-5, 1e-8) {
            return Ok(true);
        }
        let mid: Vec<f64> = (0..3).map(|k| (hi_frame[k] + lo_frame[k]) / 2.0).collect();
        if !allclose(&mid, &c, 1e-5, 1e-6) {
            return Ok(true);
        }
        let inv = m.f32n(tree + 0x30, 3)?;
        let prod: Vec<f64> = (0..3).map(|k| q[k] * inv[k]).collect();
        if !allclose(&prod, &[1.0; 3], 1e-5, 1e-8) {
            return Ok(true);
        }
        if !allclose(&q, &m.f32n(b + 0x90, 3)?, 1e-5, 1e-8) {
            return Ok(true);
        }
        if c != m.f32n(b + 0xA0, 3)? {
            return Ok(true);
        }
        if m.f32n(tree, 3)? != m.f32n(b + 0x30, 3)?
            || m.f32n(tree + 16, 4)? != m.f32n(b + 0x20, 4)?
        {
            return Ok(true);
        }
        Ok(false)
    })()?;
    if frame_bad {
        m.err("bvh.frame", w, "Tree and mesh frames disagree");
        return Ok(());
    }
    let xyz: Vec<i64> = u16s(m, vertices, 3 * nv as usize)
        .iter()
        .map(|&x| x as i16 as i64)
        .collect();
    let mut covered = vec![false; nt_u];
    let cnt = count as usize;
    let mut ends = vec![0i64; cnt];
    let boxes: Vec<i64> = u16s(m, nodes, 8 * cnt)
        .iter()
        .map(|&x| x as i16 as i64)
        .collect();
    let bx = |i: usize, k: usize| boxes[8 * i + k];
    for i in (0..cnt).rev() {
        let start = m.u16(nodes + 16 * i as i64 + 12)? as i64;
        let size = m.u16(nodes + 16 * i as i64 + 14)? as i64;
        if size != 0 {
            let stop = start + size;
            if stop > nt || covered[start as usize..stop as usize].iter().any(|&x| x) {
                m.err(
                    "bvh.leaf",
                    w,
                    format!("Node {i} has an invalid triangle range"),
                );
                return Ok(());
            }
            for x in &mut covered[start as usize..stop as usize] {
                *x = true;
            }
            let mut miss = false;
            'outer: for t in start as usize..stop as usize {
                for cc in 2..5 {
                    let v = tri(t, cc) as usize;
                    for k in 0..3 {
                        let p = xyz[3 * v + k];
                        if p < bx(i, k) - 1 || p > bx(i, 3 + k) + 1 {
                            miss = true;
                            break 'outer;
                        }
                    }
                }
            }
            if miss {
                m.err("bvh.box", w, format!("Leaf {i} misses its vertices"));
                return Ok(());
            }
            ends[i] = i as i64 + 1;
        } else {
            let left = i + 1;
            let right = if left < cnt { ends[left] } else { count };
            if right >= count || ends[right as usize] != i as i64 + start {
                m.err("bvh.branch", w, format!("Node {i} has an invalid escape"));
                return Ok(());
            }
            for child in [left, right as usize] {
                if (0..3).any(|k| bx(child, k) < bx(i, k))
                    || (0..3).any(|k| bx(child, 3 + k) > bx(i, 3 + k))
                {
                    m.err("bvh.box", w, format!("Branch {i} misses child {child}"));
                    return Ok(());
                }
            }
            ends[i] = ends[right as usize];
        }
    }
    if ends[0] != count || !covered.iter().all(|&x| x) {
        m.err("bvh.coverage", w, "Unreachable nodes or uncovered polygons");
    }
    Ok(())
}
