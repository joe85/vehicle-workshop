//! Port of rageconv/gta6/vertex_requirements.py (runtime part): per-shader vertex stream requirements of
//! native GTA VI geometry (data/vertex_requirements.json) and the fill policy for target-only streams.
//! `build()` (offline table generation from native fixtures) is not ported.
use crate::convert::tangents::derive_tangents_rows;
use crate::geometry::npx::{ints, rows_f64};
use crate::ir::{ConversionReport, VertexData};
use crate::npcompat::py_float_repr;
use crate::value::NdArray;
use serde_json::Value as J;
use std::sync::OnceLock;

pub const DEFAULT: &str = "rageconv/gta6/data/vertex_requirements.json";
pub const UV_SLOTS: [i64; 4] = [3, 4, 14, 15];
pub const COLOR_SLOTS: [i64; 3] = [1, 12, 13];

/// The default table (loaded once).
pub fn load() -> &'static J {
    static T: OnceLock<J> = OnceLock::new();
    T.get_or_init(|| {
        let p = crate::paths::data(DEFAULT);
        let s = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        serde_json::from_str(&s).expect("vertex_requirements.json")
    })
}

fn shader_entry(table: &J, shader_hash: u32) -> Option<&J> {
    table["shaders"].get(format!("{shader_hash:08x}"))
}

pub fn required_slots(shader_hash: u32, table: Option<&J>) -> Option<Vec<i64>> {
    let t = shader_entry(
        match table {
            Some(t) => t,
            None => load(),
        },
        shader_hash,
    )?;
    Some(
        t["required"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_i64().unwrap())
            .collect(),
    )
}

// A shared shader must work on every draw that uses it.
pub(crate) fn stream_masks(drawable: &crate::ir::Drawable, selected: Option<&[usize]>) -> Vec<u32> {
    let mut masks = vec![u32::MAX; drawable.shaders.len()];
    for (level, lod) in drawable.lods.iter().enumerate() {
        if selected.is_some_and(|indices| !indices.contains(&level)) { continue; }
        for g in lod.iter().flat_map(|l| &l.models).flat_map(|m| &m.geometries) {
            let v = &g.vertices;
            let mut mask = 1u32;
            if v.normals.is_some() { mask |= 1 << 2; }
            if v.tangents.is_some() { mask |= 1 << 8; }
            for slot in slot_keys(v) {
                if (0..32).contains(&slot) { mask |= 1 << slot; }
            }
            if let Some(entry) = masks.get_mut(g.shader_index as usize) { *entry &= mask; }
        }
    }
    masks
}

/// Slots that carry a value in IR (`_slot_values` keys), in Python dict order.
fn slot_keys(v: &VertexData) -> Vec<i64> {
    let mut out = vec![];
    for (i, c) in v.colors.iter().enumerate() {
        if c.is_some() && i < COLOR_SLOTS.len() {
            out.push(COLOR_SLOTS[i]);
        }
    }
    for (i, u) in v.uvs.iter().enumerate() {
        if u.is_some() && i < UV_SLOTS.len() {
            out.push(UV_SLOTS[i]);
        }
    }
    for (k, _) in v.extra_streams.iter() {
        if k.len() > 4 && &k[..4] == "slot" && k[4..].bytes().all(|b| b.is_ascii_digit()) {
            out.push(k[4..].parse().unwrap());
        }
    }
    for (k, _) in v.extra_tangents.iter() {
        if k.len() > 4 && k[4..].bytes().all(|b| b.is_ascii_digit()) {
            out.push(k[4..].parse().unwrap());
        }
    }
    out
}

/// A fill value list as numpy would hold it: ints stay ints unless any element is a float.
struct Fill(Vec<J>);

impl Fill {
    fn is_float(&self) -> bool {
        self.0.iter().any(|x| !x.is_i64() && !x.is_u64())
    }
    fn f64s(&self) -> Vec<f64> {
        self.0.iter().map(|x| x.as_f64().unwrap()).collect()
    }
    /// `np.asarray(v).tolist()` repr
    fn repr(&self) -> String {
        let items: Vec<String> = if self.is_float() {
            self.f64s().into_iter().map(py_float_repr).collect()
        } else {
            self.0
                .iter()
                .map(|x| x.as_i64().unwrap().to_string())
                .collect()
        };
        format!("[{}]", items.join(", "))
    }
    /// `.astype(np.float32)`
    fn f32s(&self) -> Vec<f32> {
        if self.is_float() {
            self.f64s().into_iter().map(|x| x as f32).collect()
        } else {
            self.0.iter().map(|x| x.as_i64().unwrap() as f32).collect()
        }
    }
    /// `.astype(np.uint8)` (C cast of int64 / float64)
    fn u8s(&self) -> Vec<u8> {
        if self.is_float() {
            self.f64s().into_iter().map(|x| x as i64 as u8).collect()
        } else {
            self.0.iter().map(|x| x.as_i64().unwrap() as u8).collect()
        }
    }
}

fn tile<T: Copy>(row: &[T], n: usize) -> Vec<T> {
    let mut v = Vec::with_capacity(row.len() * n);
    for _ in 0..n {
        v.extend_from_slice(row);
    }
    v
}

/// Return a copy of `vd` with every required-but-missing stream added (each addition reported).
pub fn fill_missing(
    vd: &VertexData,
    tris: &NdArray,
    shader_hash: u32,
    report: &mut ConversionReport,
    where_: &str,
    table: Option<&J>,
) -> VertexData {
    let table = match table {
        Some(t) => t,
        None => load(),
    };
    let Some(t) = shader_entry(table, shader_hash) else {
        report.add(
            "unsupported",
            "gta6.vertex",
            format!(
                "{where_}: shader 0x{shader_hash:08X} has no native vertex requirements (never seen on a native \
                 geometry); streams left as translated"
            ),
        );
        return vd.clone();
    };
    let mut vd = vd.clone();
    let n = vd.count();
    let mut have = slot_keys(&vd);
    if vd.normals.is_some() {
        have.push(2);
    }
    let fv = |s: i64| -> Option<Fill> {
        let key = s.to_string();
        let pick = |x: Option<&J>| {
            x.and_then(|v| v.as_array())
                .filter(|a| !a.is_empty())
                .cloned()
        };
        pick(t["fill"].get(&key))
            .or_else(|| pick(table["default_fill"].get(&key)))
            .map(Fill)
    };
    let required: Vec<i64> = t["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_i64().unwrap())
        .collect();
    let mut added: Vec<(i64, String)> = vec![];
    for &s in &required {
        if have.contains(&s) || [0, 2, 6, 7, 8, 9].contains(&s) {
            continue;
        }
        if let Some(k) = UV_SLOTS.iter().position(|&x| x == s) {
            while vd.uvs.len() < k {
                vd.uvs.push(None);
            }
            let (val, why) = if s == 4 && matches!(vd.uvs.first(), Some(Some(_))) {
                let u0 = vd.uvs[0].as_ref().unwrap();
                let flat: Vec<f32> = rows_f64::<2>(u0)
                    .iter()
                    .flatten()
                    .map(|&x| x as f32)
                    .collect();
                (
                    NdArray::from_f32(vec![n, 2], &flat),
                    "copy of uv0".to_string(),
                )
            } else {
                let f = fv(s).expect("fill value");
                let row = f.f32s();
                let suffix = match s {
                    14 => " (livery UV: liveries not converted)",
                    15 => " (sticker UV: stickers not converted)",
                    _ => "",
                };
                (
                    NdArray::from_f32(vec![n, row.len()], &tile(&row, n)),
                    format!("native modal constant {}{suffix}", f.repr()),
                )
            };
            if vd.uvs.len() == k {
                vd.uvs.push(Some(val));
            } else {
                vd.uvs[k] = Some(val);
            }
            added.push((s, why));
        } else if let Some(k) = COLOR_SLOTS.iter().position(|&x| x == s) {
            while vd.colors.len() < k {
                vd.colors.push(None);
            }
            let f = fv(s).expect("fill value");
            let row = f.u8s();
            let val = NdArray::from_u8(vec![n, row.len()], &tile(&row, n));
            if vd.colors.len() == k {
                vd.colors.push(Some(val));
            } else {
                vd.colors[k] = Some(val);
            }
            added.push((
                s,
                format!("native modal colour {} (meaning unknown)", f.repr()),
            ));
        } else if s == 17 {
            let f = fv(s).expect("fill value");
            let row = f.u8s();
            vd.extra_streams.insert(
                "slot17",
                NdArray::from_u8(vec![n, row.len()], &tile(&row, n)),
            );
            let id = row[0] as u32 | (row[1] as u32) << 8;
            added.push((
                s,
                format!("native modal region id {id}, 6 undecoded bytes = 0 (semantics UNKNOWN, runtime risk)"),
            ));
        } else if [11, 18, 19].contains(&s) {
            continue;
        } else {
            report.add(
                "unsupported",
                "gta6.vertex",
                format!("{where_}: required slot {s} has no fill rule"),
            );
        }
    }
    if required.contains(&11) && !have.contains(&11) {
        let uv1 = vd.uvs.get(1).and_then(|u| u.as_ref());
        if let (Some(uv1), Some(nr)) = (uv1, vd.normals.as_ref()) {
            let tr: Vec<[usize; 3]> = ints(tris)
                .chunks_exact(3)
                .map(|c| [c[0] as usize, c[1] as usize, c[2] as usize])
                .collect();
            let (tan, st) = derive_tangents_rows(
                &rows_f64::<3>(&vd.positions),
                &rows_f64::<3>(nr),
                &rows_f64::<2>(uv1),
                &tr,
            );
            let flat: Vec<f32> = tan
                .iter()
                .flat_map(|t| [t[0], t[1], t[2], if t[3] < 0.0 { 3.0 } else { 0.0 }])
                .collect();
            vd.extra_tangents
                .insert("slot11", NdArray::from_f32(vec![tan.len(), 4], &flat));
            added.push((
                11,
                format!(
                    "tangent of uv1 derived ({} degenerate fallbacks)",
                    st.degenerate_fallback
                ),
            ));
        } else {
            report.add(
                "unsupported",
                "gta6.vertex",
                format!("{where_}: slot 11 required but no uv1/normals to derive it"),
            );
        }
    }
    for (s, why) in added {
        report.add(
            "approximation",
            "gta6.vertex",
            format!("{where_}: target-only slot {s} filled: {why}"),
        );
    }
    vd
}
