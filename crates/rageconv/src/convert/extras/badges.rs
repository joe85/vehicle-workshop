//! Recover paired fairing badges when a custom paint layer covers the badge caps.
use super::retain_faces;
use crate::ir::{Drawable, Geometry, Texture};
use crate::value::NdArray;
use std::collections::HashMap;

// Only use the upper-left tile on sheets with this specific roundel layout.
// Check the transparent corners, blue/white quarters and outer ring.
fn roundel_sheet(t: &Texture) -> bool {
    if t.width != t.height || !(128..=4096).contains(&t.width) {
        return false;
    }
    let w = t.width as usize;
    let Some(mip) = t.mips.first() else {
        return false;
    };
    let Ok(img) = crate::textures::decode::decode_rgba(mip, w, w, t.dxgi_format) else {
        return false;
    };
    let pixel = |x: usize, y: usize| {
        let i = 4 * ((y * w / 128) * w + x * w / 128);
        &img.data[i..i + 4]
    };
    [2, 42]
        .iter()
        .all(|&x| [2, 42].iter().all(|&y| pixel(x, y)[3] < 64))
        && [16, 29].iter().all(|&x| {
            [16, 29].iter().all(|&y| {
                let p = pixel(x, y);
                p[3] > 192
                    && if x == y {
                        p[2].saturating_sub(p[0]) > 100
                    } else {
                        p[..3].iter().all(|&c| c > 180)
                    }
            })
        })
        && pixel(4, 22)[3] > 192
}

fn position(g: &Geometry, i: usize) -> [f64; 3] {
    [0, 1, 2].map(|j| g.vertices.positions.get_f64(i * 3 + j))
}

// A cap is a fan with a common centre, a closed rim and a roughly
// constant radius. Reject bolts and require a mirror pair on the fairing.
fn split_caps(g: &Geometry, badge: i64) -> Option<(Geometry, Geometry)> {
    let idx: Vec<_> = (0..g.indices.size())
        .map(|i| g.indices.get_int(i) as u64)
        .collect();
    let mut counts = vec![0usize; g.vertices.count()];
    for &i in &idx {
        *counts.get_mut(i as usize)? += 1;
    }
    let mut caps = Vec::new();
    for (i, &n) in counts.iter().enumerate() {
        if !(20..=40).contains(&n) {
            continue;
        }
        let centre = position(g, i);
        let [x, y, z] = centre;
        if x.abs() < 0.15 || y < 0.25 || z < 0.1 {
            continue;
        }
        let mut rim = HashMap::new();
        for f in idx.chunks_exact(3).filter(|f| f.contains(&(i as u64))) {
            for &j in f {
                if j != i as u64 {
                    *rim.entry(j).or_insert(0usize) += 1;
                }
            }
        }
        if rim.len() != n || rim.values().any(|&v| v != 2) {
            continue;
        }
        let radii = rim.keys().map(|&j| {
            let [a, b, c] = position(g, j as usize);
            (a - x).hypot(b - y).hypot(c - z)
        });
        let min = radii.clone().fold(f64::INFINITY, f64::min);
        let max = radii.fold(0., f64::max);
        if min >= 0.02 && max <= 0.045 && max <= min * 1.08 {
            caps.push((i as u64, centre));
        }
    }
    let [(a, l), (b, r)] = caps.as_slice() else {
        return None;
    };
    if (l[0] + r[0]).abs() > 0.001 || (l[1] - r[1]).hypot(l[2] - r[2]) > 0.001 {
        return None;
    }
    let mask: Vec<_> = idx
        .chunks_exact(3)
        .map(|f| f.contains(a) || f.contains(b))
        .collect();
    let mut panel = retain_faces(g.clone(), &idx, &mask)?;
    let mut discs = retain_faces(
        g.clone(),
        &idx,
        &mask.iter().map(|v| !v).collect::<Vec<_>>(),
    )?;
    let mut uv = Vec::new();
    for i in 0..discs.vertices.count() {
        let [x, y, z] = position(&discs, i);
        let c = if x * l[0] > 0. { l } else { r };
        let (dy, dz) = (y - c[1], z - c[2]);
        let scale = 22. / dy.hypot(dz).max(0.001);
        uv.extend([
            (22.5 + x.signum() * dy * scale) as f32 / 128.,
            (22.5 - dz * scale) as f32 / 128.,
        ]);
    }
    *discs.vertices.uvs.first_mut()? = Some(NdArray::from_f32(vec![uv.len() / 2, 2], &uv));
    discs.shader_index = badge;
    discs.encoded = None;
    panel.encoded = None;
    Some((panel, discs))
}

pub fn restore_fairing_badges(
    d: &mut Drawable,
    assets: &HashMap<String, Texture>,
    layers: &HashMap<usize, String>,
) -> usize {
    if layers.is_empty() || !assets.get("decal_logo").is_some_and(roundel_sheet) {
        return 0;
    }
    let Some(badge) = d.shaders.iter().position(|s| {
        s.name.as_deref() == Some("vehicle_badges")
            && s.params.iter().any(|p| {
                p.name.as_deref() == Some("DiffuseSampler")
                    && p.value
                        .get("name")
                        .and_then(|v| v.as_str())
                        .is_some_and(|n| n.eq_ignore_ascii_case("decal_logo"))
            })
    }) else {
        return 0;
    };
    let mut count = 0;
    for m in d.lods.iter_mut().flatten().flat_map(|l| &mut l.models) {
        for i in 0..m.geometries.len() {
            let g = &m.geometries[i];
            if !layers.contains_key(&(g.shader_index as usize)) {
                continue;
            }
            if let Some((panel, discs)) = split_caps(g, badge as i64) {
                m.geometries[i] = panel;
                m.geometries.push(discs);
                count += 2;
            }
        }
    }
    count
}
