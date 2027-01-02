//! Port of rageconv/gta6/from_v.py: assemble a GTA VI-ready `ir::Fragment` from a GTA V fragment.
//!
//! This module only routes data between the subsystem translators (skeleton, materials, geometry, physics);
//! bound translation (polygon re-encoding, edge codes, material ids) lives here.
use crate::ir::{Bound, ConversionReport};
use crate::npcompat::py_floordiv;
use crate::pyobj::ToValue;
use crate::value::{DType, Dict, NdArray, Value};

pub const SUB: &str = "gta6.from_v";
pub const EDGE_STEP_DEG: f64 = 180.0 / 255.0;

/// `V_TO_VI_TYPE`
pub fn vi_type(kind: &str) -> Option<i64> {
    Some(match kind {
        "sphere" => 0,
        "capsule" => 1,
        "box" => 3,
        "geometry" => 4,
        "bvh" => 5,
        "disc" => 8,
        "cylinder" => 9,
        _ => return None,
    })
}

/// `NATIVE_MATERIAL`
pub fn native_material(t: i64) -> i64 {
    match t {
        4 => 0x715E,
        5 => 0x3056,
        3 => 0x317B,
        8 => 0x3056,
        _ => 0x715E,
    }
}

/// Cross-area functions, wired to their owners' modules at integration.
/// Cross-area functions.
pub(crate) mod deps {
    use crate::ir::ConversionReport;
    use crate::value::{Dict, Value};
    pub fn hull_material(part: &str, source: &Value, mat: i64) -> i64 {
        crate::convert::tank::hull_material(part, source.as_dict().expect("material dict"), mat)
    }
    pub fn bvh_translate(x: &Dict, g: &mut Dict, r: &mut ConversionReport) -> Result<Dict, String> {
        crate::gta6::bvh::translate(
            x,
            g,
            |raw: &Value, v: &[[f64; 3]], rep: &mut ConversionReport| {
                let bytes = match raw {
                    Value::Nd(a) => a.data.clone(),
                    Value::Bytes(b) => b.clone(),
                    other => return Err(format!("polygons raw: unexpected {}", other.kind())),
                };
                let flat: Vec<f64> = v.iter().flatten().copied().collect();
                Ok(Value::Bytes(super::translate_polygons(&bytes, &flat, rep)))
            },
            r,
        )
    }
    pub fn mat_to_quat(m: &[[f64; 3]; 3]) -> [f64; 4] {
        crate::physics::fragment_translate::mat_to_quat(m)
    }
}

fn row3(v: &[f64], i: usize) -> [f64; 3] {
    [v[3 * i], v[3 * i + 1], v[3 * i + 2]]
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// float64 3-vector `a @ b` (numpy/BLAS: sequential, no FMA; see PORTING.md).
fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// VI triangle bytes 0-2: 0xFF open edge; 0 convex/flat; concave: max(1, floor(dihedral / (180/255) deg)).
/// `v`: (nv, 3) float64 flat, `tris`: (t, 3) vertex indices, `nbrs`: (t, 3) neighbour polygon indices.
pub fn edge_codes(v: &[f64], tris: &[[i64; 3]], nbrs: &[[u16; 3]]) -> Vec<[u8; 3]> {
    let mut out = vec![[0u8; 3]; tris.len()];
    // n = cross(V1 - V0, V2 - V0) (numpy cross: products then subtraction), normalised by max(norm, 1e-30)
    let n: Vec<[f64; 3]> = tris
        .iter()
        .map(|t| {
            let p0 = row3(v, t[0] as usize);
            let a = sub3(row3(v, t[1] as usize), p0);
            let b = sub3(row3(v, t[2] as usize), p0);
            let c = [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ];
            let norm = ((c[0] * c[0] + c[1] * c[1]) + c[2] * c[2]).sqrt();
            let d = norm.max(1e-30);
            [c[0] / d, c[1] / d, c[2] / d]
        })
        .collect();
    for i in 0..tris.len() {
        for e in 0..3 {
            let j = nbrs[i][e] as usize;
            if j == 0xFFFF || j >= tris.len() {
                out[i][e] = 0xFF;
                continue;
            }
            let opp: Vec<i64> = tris[j]
                .iter()
                .copied()
                .filter(|x| !tris[i].contains(x))
                .collect();
            let side = if let Some(&o) = opp.first() {
                dot3(
                    sub3(row3(v, o as usize), row3(v, tris[i][0] as usize)),
                    n[i],
                )
            } else {
                0.0
            };
            if side >= -1e-9 {
                continue;
            }
            let c = dot3(n[i], n[j]).clamp(-1.0, 1.0);
            let ang = c.acos() * (180.0 / std::f64::consts::PI);
            let q = py_floordiv(ang, EDGE_STEP_DEG);
            if q.is_nan() {
                panic!("cannot convert float NaN to integer");
            }
            out[i][e] = (q as i64).clamp(1, 254) as u8;
        }
    }
    out
}

/// Re-encode GTA V bound polygons (16 bytes each) in the GTA VI layout.
/// `raw`: polygon bytes (n * 16), `v`: (nv, 3) float64 vertices (flat).
pub fn translate_polygons(raw: &[u8], v: &[f64], report: &mut ConversionReport) -> Vec<u8> {
    let n = raw.len() / 16;
    let u16at =
        |i: usize, k: usize| u16::from_le_bytes([raw[16 * i + 2 * k], raw[16 * i + 2 * k + 1]]);
    let t: Vec<u8> = (0..n).map(|i| raw[16 * i] & 7).collect();
    let tv: Vec<[i64; 3]> = (0..n)
        .map(|i| [2, 3, 4].map(|k| (u16at(i, k) & 0x7FFF) as i64))
        .collect();
    let nb: Vec<[u16; 3]> = (0..n).map(|i| [5, 6, 7].map(|k| u16at(i, k))).collect();
    let tri_idx: Vec<usize> = (0..n).filter(|&i| t[i] == 0).collect();
    let codes = if tri_idx.is_empty() {
        vec![]
    } else {
        let tris: Vec<[i64; 3]> = tri_idx.iter().map(|&i| tv[i]).collect();
        let nbs: Vec<[u16; 3]> = tri_idx.iter().map(|&i| nb[i]).collect();
        edge_codes(v, &tris, &nbs)
    };
    let mut out = vec![0u8; n * 16];
    let mut k = 0;
    for i in 0..n {
        let r = &mut out[16 * i..16 * i + 16];
        let src = &raw[16 * i..16 * i + 16];
        match t[i] {
            0 => {
                r[0..3].copy_from_slice(&codes[k]);
                k += 1;
                for (m, x) in tv[i]
                    .iter()
                    .map(|&x| x as u16)
                    .chain(nb[i].iter().copied())
                    .enumerate()
                {
                    r[4 + 2 * m..6 + 2 * m].copy_from_slice(&x.to_le_bytes());
                }
            }
            1 | 2 | 4 => {
                r[3] = t[i];
                r[0..2].copy_from_slice(&u16at(i, 1).to_le_bytes());
                r[4..8].copy_from_slice(&src[4..8]);
                if t[i] != 1 {
                    r[8..10].copy_from_slice(&u16at(i, 4).to_le_bytes());
                }
            }
            3 => {
                r[3] = 3;
                r[4..12].copy_from_slice(&src[4..12]);
            }
            other => report.add(
                "unsupported",
                SUB,
                format!("bound polygon type {other} not translated"),
            ),
        }
    }
    out
}

/// Composite child matrix as stored in VI: column-major 3x4, w lanes 0, 4qw^2, 1 - 4qw^2, joaat(group bone).
/// `m`: 4x4 float64 row-major.
pub fn encode_composite_matrix(m: &[[f64; 4]; 4], bone_hash: u32) -> Vec<u8> {
    let r3 = [
        [m[0][0], m[0][1], m[0][2]],
        [m[1][0], m[1][1], m[1][2]],
        [m[2][0], m[2][1], m[2][2]],
    ];
    let q = deps::mat_to_quat(&r3);
    let qw = q[3] as f32;
    let four = 4.0f32 * qw * qw;
    let lanes = [0.0f32, four, 1.0f32 - four];
    let mut out = Vec::with_capacity(64);
    for c in 0..3 {
        for r in 0..3 {
            out.extend_from_slice(&(m[r][c] as f32).to_le_bytes());
        }
        out.extend_from_slice(&lanes[c].to_le_bytes());
    }
    for r in 0..3 {
        out.extend_from_slice(&(m[r][3] as f32).to_le_bytes());
    }
    out.extend_from_slice(&bone_hash.to_le_bytes());
    out
}

fn floats(v: &Value) -> Vec<f64> {
    match v {
        Value::Nd(a) | Value::Np(a) => a.as_f64_vec(),
        other => other
            .as_seq()
            .unwrap_or(&[])
            .iter()
            .map(|x| x.as_f64().unwrap())
            .collect(),
    }
}

fn float_list(v: &[f64]) -> Value {
    Value::List(v.iter().map(|&x| Value::Float(x)).collect())
}

fn int_list<T: Into<Value> + Copy>(v: &[T]) -> Value {
    Value::List(v.iter().map(|&x| x.into()).collect())
}

fn ints(v: &Value) -> Vec<i64> {
    match v {
        Value::Nd(a) | Value::Np(a) => (0..a.size()).map(|i| a.get_int(i) as i64).collect(),
        other => other
            .as_seq()
            .unwrap_or(&[])
            .iter()
            .map(|x| x.as_int().unwrap() as i64)
            .collect(),
    }
}

/// Translate one GTA V bound (a composite child) to the GTA VI child bound description.
pub fn bound(
    b: &Bound,
    index: i64,
    report: &mut ConversionReport,
    tank_part: &str,
) -> Result<Bound, String> {
    let x = &b.extras;
    let t = vi_type(&b.kind)
        .ok_or_else(|| format!("GTA V bound kind {} has no measured VI layout", b.kind))?;
    let mat = native_material(t);
    let f =
        |k: &str| -> Result<&Value, String> { x.get(k).ok_or_else(|| format!("KeyError: '{k}'")) };
    let mut g = Dict::new();
    g.set("type", t);
    g.set("flags", if t == 4 { 0x43i64 } else { 1 });
    g.set("part_index", index);
    g.set(
        "radius",
        Value::Float(f("sphere_radius")?.as_f64().unwrap()),
    );
    let mut bmm = floats(f("box_max")?);
    bmm.push(f("margin")?.as_f64().unwrap());
    g.set("box_max_margin", float_list(&bmm));
    g.set("box_min", float_list(&floats(f("box_min")?)));
    g.set("ref_count", 2i64);
    g.set("centroid", float_list(&floats(f("box_center")?)));
    g.set("cg", float_list(&floats(f("sphere_center")?)));
    let mut iv = floats(f("unk_60")?);
    iv.push(f("volume")?.as_f64().unwrap());
    g.set("inertia_volume", float_list(&iv));
    g.set(
        "material",
        if t == 4 || t == 5 {
            int_list(&[0i64, 0, 0, 0])
        } else {
            int_list(&[mat & 0xFF, mat >> 8, 0, 0])
        },
    );
    let mut arrays: Option<Dict> = None;
    if t == 4 {
        let vq = ints(f("vertices_quantized")?);
        let sq = match x.get("vertices_shrunk_quantized") {
            Some(s) => ints(s),
            None => vq.clone(),
        };
        let q = floats(f("quantum")?);
        let c = floats(f("center_geom")?);
        let verts: Vec<f64> = vq
            .iter()
            .enumerate()
            .map(|(i, &qv)| qv as f64 * q[i % 3] + c[i % 3])
            .collect();
        let polys_raw = f("polygons")?.get("raw").ok_or("KeyError: 'raw'")?;
        let raw = match polys_raw {
            Value::Nd(a) => a.data.clone(),
            Value::Bytes(b) => b.clone(),
            other => return Err(format!("polygons raw: unexpected {}", other.kind())),
        };
        let polys = translate_polygons(&raw, &verts, report);
        let mut qq = q.clone();
        qq.push(0.0);
        let mut cc = c.clone();
        cc.push(0.0);
        g.set("quantum", float_list(&qq));
        g.set("centre", float_list(&cc));
        g.set("unk_d8", int_list(&[0i64, 1, 1, 0, 0, 0, 0, 0]));
        let mut a = Dict::new();
        a.set("vertices", int_list(&vq));
        a.set("shrunk_vertices", int_list(&sq));
        a.set("polygons", Value::Bytes(polys));
        arrays = Some(a);
    } else if t == 5 {
        arrays = Some(deps::bvh_translate(x, &mut g, report)?);
    }
    if t == 4 || t == 5 {
        let a = arrays.as_mut().unwrap();
        let src_mats: Vec<Value> = match x.get("materials").and_then(|m| m.as_seq()) {
            Some(s) if !s.is_empty() => s.to_vec(),
            _ => vec![Value::Dict({
                let mut d = Dict::new();
                d.set("flags", 0i64);
                d
            })],
        };
        let mut mats: Vec<i64> = src_mats
            .iter()
            .map(|m| mat | ((m.at("flags").as_int().unwrap() as i64 & 0xFF) << 24))
            .collect();
        if !tank_part.is_empty() {
            if let Some(s) = x.get("materials").and_then(|m| m.as_seq()) {
                for (i, source) in s.iter().enumerate() {
                    mats[i] = deps::hull_material(tank_part, source, mats[i]);
                }
            }
        }
        g.set("material_count", mats.len() as i64);
        a.set("materials", int_list(&mats));
        let pm = match x.get("polygon_material_indices") {
            Some(Value::Nd(arr)) => Value::List(
                (0..arr.size())
                    .map(|i| {
                        Value::Np(NdArray {
                            dtype: arr.dtype,
                            shape: vec![],
                            data: arr.data[i * arr.dtype.size()..(i + 1) * arr.dtype.size()]
                                .to_vec(),
                            descr: None,
                        })
                    })
                    .collect(),
            ),
            Some(other) => Value::List(other.as_seq().unwrap_or(&[]).to_vec()),
            None => {
                let n = a
                    .get("polygons")
                    .and_then(|p| p.as_bytes())
                    .map(|b| b.len() / 16)
                    .unwrap_or(0);
                int_list(&vec![0i64; n])
            }
        };
        a.set("polygon_materials", pm);
    }
    let mut extras = Dict::new();
    extras.set("gta6", Value::Dict(g));
    if let Some(a) = arrays {
        extras.set("arrays", Value::Dict(a));
    }
    Ok(Bound {
        kind: b.kind.clone(),
        extras,
        children: vec![],
        transforms: vec![],
    })
}

#[allow(dead_code)]
fn _dtype_used(_: DType) {}

// ------------------------------------------------------------------------------------------------ orchestration
use crate::convert::geometry::{repair_surface, translate_geometry};
use crate::convert::signals::Beams;
use crate::convert::{glowing, lenses, plates};
use crate::convert::glowing::DOOR_LIGHT;
use crate::gta6::lamp_lenses::{self, SplitLenses, Variants};
use crate::gta6::panel_returns::{dash_backs, door_returns};
use crate::gta6::unique_materials;
use crate::gta6::vertex_requirements::{fill_missing, required_slots};
use crate::hashes::name_hash;
use crate::ir::{
    Drawable, Fragment, Geometry, Lod, Model, ReportItem, Shader, Skeleton, Texture, VertexData,
};
use crate::materials::mapping::{self, MaterialPlan};
use crate::materials::registry::ShaderRegistry;
use crate::materials::shadergroup::ShaderRecord;
use crate::skeleton::derive::{derive_for_file, tuck_brakes, DerivationPlan};
use crate::skeleton::shared::SharedRig;
use crate::textures::material_colour;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

mod native_livery;
pub use native_livery::NativeLivery;
mod wrap;
use wrap::{has_wrap_uv, record_wrap, wrap_candidate, wrap_panel, wrap_vertices};

/// Options of `prepare_from_gta5` (Python keyword arguments).
#[derive(Clone, Default)]
pub struct PrepareOptions {
    pub rider: Option<crate::convert::rider::Contacts>,
    pub factory: crate::preview_style::VehiclePaint,
    pub plate_mounts: crate::convert::plates::Mounts,
    pub plate: Option<Texture>,
    pub front_entries: crate::convert::entry::FrontEntries,
    pub aircraft_entries: Option<crate::convert::entry::AircraftEntries>,
    pub high_beams: Option<crate::skeleton::derive::HighBeams>,
    pub beams: Beams,
    pub cabin_light: Option<crate::skeleton::derive::CabinLight>,
    pub tyres: Option<crate::convert::wheels::TyreFit>,
    /// How far inside of its wheel the front and the rear brakes have to sit, in metres.
    pub brake_inset: [f64; 2],
    pub motorcycle: bool,
    pub door_hinges: bool,
    pub recover_physics: bool,
    pub group_draw_buckets: bool,
    pub no_panel_bounds: bool,
    pub window_movers: Vec<crate::gta6::window_collision::WindowMover>,
    /// Joints of all detail files. Without them the file gets joints of its own.
    pub shared_rig: Option<SharedRig>,
    /// The joints of an earlier file probably decide where the plate lamps are.
    pub skip_plate_search: bool,
    pub lods: Option<Vec<usize>>,
    pub lod_distances: Option<Vec<f64>>,
    pub prune_shaders: bool,
    pub derived_bones: String,
    pub lowest_detail: bool,
    pub available_textures: Option<HashSet<String>>,
    pub secondary_color: Option<[u8; 3]>,
    pub texture_assets: Option<HashMap<String, Texture>>,
    pub tank: bool,
    pub primary_color: Option<[u8; 3]>,
    /// The primary colour was picked by the user, so every body panel has to show it.
    pub picked_paint: bool,
    pub pearl: Option<[u8; 3]>,
    pub dashboard: Option<[u8; 3]>,
    pub secondary_trim: Option<[u8; 3]>,
    pub bike_livery_colour: Option<[u8; 3]>,
    pub paint_layers: HashMap<usize, String>,
    pub matte_trim: HashSet<usize>,
    pub paint_swatch: Option<(String, u64, i64)>,
    pub secondary_swatch: Option<(String, u64, i64)>,
    pub finish_namespace: Option<String>,
    pub preserve_skin: bool,
    pub alpha_badges: bool,
    pub livery_bindings: HashMap<usize, String>,
    pub livery: Option<String>,
    pub native_livery: Option<NativeLivery>,
    pub livery_paintable: Option<bool>,
    pub livery_bg: Option<[u8; 3]>,
    /// Raw shader-group records of attached body shells, in the order their parsed shaders were appended.
    pub extra_shader_records: Vec<ShaderRecord>,
    pub material_overrides: Option<crate::convert::material_overrides::MaterialOverridesFile>,
}

/// `rgb / 255` to linear (sRGB EOTF), as numpy computes it.
fn srgb_linear(c: [u8; 3]) -> Vec<f64> {
    c.iter()
        .map(|&x| {
            let v = x as f64 / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        })
        .collect()
}

fn decode_rgba_bytes(data: &[u8], w: i64, h: i64, fmt: i64) -> Result<Vec<u8>, String> {
    crate::textures::decode::decode_rgba(data, w as usize, h as usize, fmt)
        .map(|a| a.data)
        .map_err(|e| format!("{e:?}"))
}

// Read the effective binding after Workshop applies the livery selection.
// The original drawable still names the model's default skin.
fn bound_texture(rec: &ShaderRecord, hash: u32) -> Option<&str> {
    let slot = rec.descriptor.params.iter()
        .find(|p| p.kind() == 0 && p.hash == hash)?
        .index();
    rec.textures.get(slot)?.as_ref()?.name.as_deref()
}

fn secondary_diffuse(rec: &ShaderRecord) -> Option<&str> {
    bound_texture(rec, mapping::SECOND_DIFFUSE)
}

#[test]
fn selected_livery_follows_the_secondary_slot_even_when_the_skin_changes() {
    use crate::materials::shadergroup::{ParamDesc, TextureSlot};
    let mut rec = ShaderRecord::default();
    rec.descriptor.params = vec![
        ParamDesc::new(0xC8E8C282, 0),
        ParamDesc::new(mapping::SECOND_DIFFUSE, 1 << 2),
    ];
    let texture = |name: &str| Some(TextureSlot {
        name: Some(name.into()),
        ..Default::default()
    });
    rec.textures = vec![texture("body"), texture("dukes_sign_1")];
    assert_eq!(secondary_diffuse(&rec), Some("dukes_sign_1"));
    rec.textures[1] = texture("dukes_sign_9");
    assert_eq!(secondary_diffuse(&rec), Some("dukes_sign_9"));
    rec.textures[1] = None;
    assert_eq!(secondary_diffuse(&rec), None);
}

// Only decide how to composite artwork after resolving the texture binding.
// With automatic paint, every transparent pixel must still reveal the body.
fn bake_livery(rgba: &[u8], paintable: Option<bool>, fixed_colour: bool) -> bool {
    fixed_colour || !paintable.unwrap_or_else(|| rgba.chunks_exact(4).any(|p| p[3] != 255))
}

#[test]
fn livery_coverage_does_not_disable_paint() {
    let mut pixels = [20, 30, 40, 255].repeat(16);
    assert!(bake_livery(&pixels, None, false));
    assert!(!bake_livery(&pixels, Some(true), false));
    pixels[3] = 128;
    assert!(!bake_livery(&pixels, None, false));
    assert!(bake_livery(&pixels, Some(false), false));
    assert!(bake_livery(&pixels, None, true));
}

// A fully transparent livery adds no colour. Only flatten it when we can
// read the complete surface, so missing assets or partial decals stay layered.
fn empty_livery(tex: &Texture) -> bool {
    let Some(data) = tex.mips.first() else { return false };
    let Some(pixels) = tex.width.checked_mul(tex.height) else { return false };
    if tex.width <= 0 || tex.height <= 0 || pixels > 4096 * 4096 {
        return false;
    }
    tex.cached("transparent", || decode_rgba_bytes(data, tex.width, tex.height, tex.dxgi_format).is_ok_and(|rgba| {
        rgba.len() == pixels as usize * 4 && rgba.chunks_exact(4).all(|p| p[3] == 0)
    }))
}

#[test]
fn only_completely_transparent_liveries_allow_fixed_paint() {
    let mut tex = Texture {
        width: 2,
        height: 1,
        dxgi_format: 28,
        mips: vec![vec![255, 255, 255, 0, 0, 0, 0, 0]].into(),
        ..Default::default()
    };
    assert!(empty_livery(&tex));
    for alpha in [1, 128, 255] {
        tex.mips[0][7] = alpha;
        assert!(!empty_livery(&tex));
    }
    tex.dxgi_format = -1;
    assert!(!empty_livery(&tex));
    tex.mips.clear();
    assert!(!empty_livery(&tex));
}

fn fixed_paint_eligible(
    plan: &MaterialPlan,
    shader: Option<&Shader>,
    assets: Option<&HashMap<String, Texture>>,
) -> bool {
    if !plan.native_paint_base() {
        return false;
    }
    match plan.v_shader.as_str() {
        "vehicle_paint1" => true,
        "vehicle_paint3" | "vehicle_paint4" => {
            // Keep authored detail maps on their original layered material.
            if plan.actions.iter().any(|a| {
                (a.source.eq_ignore_ascii_case("BumpTex") || a.source.eq_ignore_ascii_case("SpecularTex"))
                    && a.source_value.as_str().is_some_and(|name| {
                        assets.is_some_and(|a| a.contains_key(&name.to_ascii_lowercase()))
                    })
            }) {
                return false;
            }
            shader
                .and_then(|s| s.params.iter().find(|p| p.name.as_deref() == Some("DiffuseSampler2")))
                .and_then(|p| p.value.get("name")?.as_str())
                .and_then(|name| assets?.get(&name.to_ascii_lowercase()))
                .is_some_and(empty_livery)
        }
        _ => false,
    }
}

use crate::preview_style::panel_pattern as patterned_base;

#[test]
fn only_a_patterned_panel_texture_is_kept_under_a_picked_colour() {
    let mut reference = Dict::new();
    reference.set("name", "Paint");
    let shader = Shader {
        params: vec![crate::ir::ShaderParam {
            name: Some("DiffuseSampler".into()), value: Value::Dict(reference), ..Default::default()
        }],
        ..Default::default()
    };
    let assets = |pixels: Vec<u8>| HashMap::from([("paint".to_string(), Texture {
        width: 2, height: 1, dxgi_format: 28, mips: vec![pixels].into(), ..Default::default()
    })]);
    assert_eq!(patterned_base(&shader, &assets(vec![218, 218, 218, 255, 218, 218, 218, 255])), None);
    assert_eq!(patterned_base(&shader, &assets(vec![218, 218, 218, 255, 90, 90, 90, 255])).as_deref(), Some("paint"));
    assert_eq!(patterned_base(&shader, &HashMap::new()), None);
}

#[test]
fn fixed_paint_requires_a_known_empty_overlay_and_no_local_detail_map() {
    use mapping::ParamAction;
    let mut plan = MaterialPlan {
        v_shader: "vehicle_paint3".into(),
        ..Default::default()
    };
    plan.actions.push(ParamAction {
        source: "DiffuseTex".into(),
        action: "native".into(),
        source_value: "vehicle_generic_smallspecmap".into(),
        ..Default::default()
    });
    let mut reference = Dict::new();
    reference.set("name", "Overlay");
    let mut shader = Shader::default();
    shader.params.push(crate::ir::ShaderParam {
        name: Some("DiffuseSampler2".into()),
        value: Value::Dict(reference),
        ..Default::default()
    });
    let tex = Texture {
        width: 1,
        height: 1,
        dxgi_format: 28,
        mips: vec![vec![255, 255, 255, 0]].into(),
        ..Default::default()
    };
    let assets = HashMap::from([("overlay".into(), tex), ("detail".into(), Texture::default())]);
    assert!(!fixed_paint_eligible(&plan, Some(&shader), None));
    assert!(fixed_paint_eligible(&plan, Some(&shader), Some(&assets)));
    for kind in ["vehicle_paint3", "vehicle_paint4"] {
        plan.v_shader = kind.into();
        assert!(fixed_paint_eligible(&plan, Some(&shader), Some(&assets)));
        for name in ["BumpTex", "SpecularTex"] {
            plan.actions.push(ParamAction {
                source: name.into(),
                source_value: "detail".into(),
                ..Default::default()
            });
            assert!(!fixed_paint_eligible(&plan, Some(&shader), Some(&assets)));
            plan.actions.pop();
        }
    }
}

fn has_list_prefix(plan: &MaterialPlan, prefix: [f64; 3]) -> bool {
    plan.actions.iter().any(|a| {
        a.source.to_lowercase() == "diffusecolor"
            && matches!(a.source_value, Value::List(_))
            && a.source_floats()
                .map(|v| v.len() >= 3 && v[..3] == prefix)
                .unwrap_or(false)
    })
}

/// `_chrome_candidate`: restrict the chrome approximation to untextured white vehicle mesh trim.
fn chrome_candidate(
    plan: &MaterialPlan,
    assets: Option<&HashMap<String, Texture>>,
) -> Result<bool, String> {
    let Some(assets) = assets.filter(|a| !a.is_empty()) else {
        return Ok(false);
    };
    if plan.v_shader != "vehicle_mesh"
        || !matches!(
            plan.target.as_deref(),
            Some("standard_vehicle_2lyr") | Some("standard_vehicle_2lyr_lod")
        )
    {
        return Ok(false);
    }
    let mut values: Vec<(String, &Value)> = vec![];
    for a in &plan.actions {
        let k = a.source.to_lowercase();
        if let Some(slot) = values.iter_mut().find(|(x, _)| *x == k) {
            slot.1 = &a.source_value;
        } else {
            values.push((k, &a.source_value));
        }
    }
    let get = |k: &str| values.iter().find(|(x, _)| x == k).map(|(_, v)| *v);
    let dc = get("diffusecolor")
        .and_then(|v| v.as_seq())
        .map(|s| s.iter().take(3).map(|x| x.as_f64()).collect::<Vec<_>>());
    let dc_ok = dc
        .map(|v| v == vec![Some(2.0), Some(5.0), Some(5.0)])
        .unwrap_or(false);
    let truthy = |v: Option<&Value>| match v {
        None | Some(Value::None) => false,
        Some(Value::Str(s)) => !s.is_empty(),
        Some(Value::List(l)) => !l.is_empty(),
        Some(_) => true,
    };
    if !dc_ok
        || truthy(get("bumptex"))
        || get("speculartex").and_then(|v| v.as_str()) != Some("vehicle_generic_smallspecmap")
        || assets.contains_key("vehicle_generic_smallspecmap")
    {
        return Ok(false);
    }
    let dt = get("diffusetex")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_lowercase();
    let Some(t) = assets.get(&dt) else {
        return Ok(false);
    };
    if t.mips.is_empty() || t.width * t.height > 1024 * 1024 {
        return Ok(false);
    }
    match crate::textures::decode::decode_rgba(
        &t.mips[0],
        t.width as usize,
        t.height as usize,
        t.dxgi_format,
    ) {
        Ok(a) => Ok(a.data.iter().all(|&x| x == 255)),
        Err(crate::textures::decode::DecodeError::Value(e)) => Err(e),
        Err(_) => Ok(false),
    }
}

/// GTA V darkens the colour and the reflection of trim by the red of its vertex colour. Green and blue hold damage and
/// dirt, which would tint the baked finish.
fn trim_shading(vd: &VertexData) -> Vec<Option<NdArray>> {
    let Some(Some(c)) = vd.colors.first() else { return vec![] };
    let Some(&width) = c.shape.get(1).filter(|&&w| w > 0) else { return vec![] };
    let shade: Vec<u8> = c.to_u8().chunks_exact(width).flat_map(|p| [p[0], p[0], p[0], 255]).collect();
    vec![Some(NdArray::from_u8(vec![vd.count(), 4], &shade))]
}

#[test]
fn trim_shading_keeps_only_the_occlusion() {
    let mut vd = VertexData {
        positions: NdArray::from_f32(vec![2, 3], &[0.; 6]),
        ..Default::default()
    };
    assert!(trim_shading(&vd).is_empty());
    vd.colors = vec![Some(NdArray::from_u8(vec![2, 4], &[103, 0, 7, 9, 255, 255, 255, 255])), None];
    let out = trim_shading(&vd);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].as_ref().unwrap().to_u8(), [103, 103, 103, 255, 255, 255, 255, 255]);
}

/// `_primary_panel_colors`
pub fn primary_panel_colors(vd: &VertexData) -> VertexData {
    let mut out = vd.clone();
    if out.colors.is_empty() {
        out.colors = vec![None];
    }
    let n = vd.count();
    let mut panel: Vec<u8> = [216u8, 0, 0, 1].repeat(n);
    if let Some(c0) = &out.colors[0] {
        let c = c0.to_u8();
        let k = c0.shape[1];
        for i in 0..n {
            panel[4 * i] =
                crate::npcompat::round_half_even(c[k * i] as f64 * (216.0 / 255.0)) as u8;
        }
    }
    out.colors[0] = Some(NdArray::from_u8(vec![n, 4], &panel));
    out
}

/// One geometry of `_split_emblems` (yields 1 or 2 geometries; report items belong before the last).
#[allow(clippy::too_many_arguments)]
fn split_emblem(
    g: Geometry,
    drawable: &Drawable,
    candidates: &HashSet<i64>,
    variants: &mut Vec<(i64, i64)>,
    shaders: &mut Vec<Shader>,
    reg: &ShaderRegistry,
    report: &mut ConversionReport,
) -> Result<Vec<Geometry>, String> {
    let (Some(bmin), Some(bmax)) = (&drawable.bbox_min, &drawable.bbox_max) else {
        return Ok(vec![g]);
    };
    if candidates.is_empty() || !candidates.contains(&g.shader_index) {
        return Ok(vec![g]);
    }
    let p = g.vertices.positions.to_f32();
    let (lo, hi) = (bmin.get_f64(1), bmax.get_f64(1));
    let f32b = bmin.dtype == DType::F32;
    let n = g.vertices.count();
    let vmask: Vec<bool> = (0..n)
        .map(|i| {
            let (x, y) = (p[3 * i], p[3 * i + 1]);
            let ends = if f32b {
                y < (lo as f32 + 0.25f32) || y > (hi as f32 - 0.25f32)
            } else {
                (y as f64) < lo + 0.25 || (y as f64) > hi - 0.25
            };
            ends && x.abs() < 0.18f32
        })
        .collect();
    let idx = &g.indices;
    let tri: Vec<bool> = (0..idx.shape[0])
        .map(|t| (0..3).all(|k| vmask[idx.get_int(3 * t + k) as usize]))
        .collect();
    let count = tri.iter().filter(|&&b| b).count();
    if count == 0 {
        return Ok(vec![g]);
    }
    let mut out = vec![];
    if count < tri.len() {
        let rest: Vec<bool> = tri.iter().map(|b| !b).collect();
        out.push(lamp_lenses::_subset(&g, &rest));
    }
    let mut badge = lamp_lenses::_subset(&g, &tri);
    let vi = match variants.iter().find(|(k, _)| *k == g.shader_index) {
        Some(&(_, v)) => v,
        None => {
            let name = shaders[g.shader_index as usize]
                .name
                .clone()
                .unwrap_or_default();
            let mut mat = reg.instantiate(name.as_str(), Some(0))?;
            mapping::_panel_defaults(&mut mat)?;
            let v = shaders.len() as i64;
            variants.push((g.shader_index, v));
            let mut extras = Dict::new();
            extras.set("v_shader", "vehicle_mesh");
            shaders.push(Shader {
                name: mat.schema.name.clone(),
                name_hash: mat.schema.hash,
                draw_bucket: 0,
                material: Some(Box::new(mat)),
                extras,
                ..Default::default()
            });
            v
        }
    };
    badge.shader_index = vi;
    let bn = badge.vertices.count();
    badge.vertices.colors = vec![Some(NdArray::from_u8(
        vec![bn, 4],
        &[216u8, 0, 0, 11].repeat(bn),
    ))];
    report.add(
        "approximation",
        "materials",
        format!("{count} centre emblem triangles use chrome preset 11"),
    );
    out.push(badge);
    Ok(out)
}

/// Run a splitter on one geometry with a scratch report; its report items precede its last output.
fn staged(
    report: &mut ConversionReport,
    f: impl FnOnce(&mut ConversionReport) -> Result<Vec<Geometry>, String>,
) -> Result<Vec<(Vec<ReportItem>, Geometry)>, String> {
    let mut scratch = ConversionReport::default();
    let pieces = f(&mut scratch)?;
    let _ = report;
    let n = pieces.len();
    let mut items = Some(scratch.items);
    Ok(pieces
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            (
                if i + 1 == n {
                    items.take().unwrap_or_default()
                } else {
                    vec![]
                },
                p,
            )
        })
        .collect())
}

/// Skeleton stage results the geometry/material stage needs (`tsk` in Python).
pub struct SkeletonStage {
    /// translated VI bones (ir form with extras gta6 attach_hash/mirror)
    pub bones: Vec<crate::ir::Bone>,
    pub skeleton: Skeleton,
    /// V bones with the names that they have in the VI skeleton
    pub source_bones: Vec<crate::ir::Bone>,
    /// `tsk.bone_remap`: V bone index -> VI bone index
    pub remap: Vec<i64>,
    pub joint_limits: Value,
    pub derived_bones: Value,
}

/// A GTA V body with repaired physics and wipers, and its own joints.
struct Rigged<'a> {
    body: Cow<'a, Fragment>,
    wipers: Option<Drawable>,
    skeleton: Skeleton,
    plan: DerivationPlan,
}

impl<'a> Rigged<'a> {
    fn new(source: &'a Fragment, report: &mut ConversionReport, o: &PrepareOptions) -> Result<Self, String> {
        let mut body = Cow::Borrowed(source);
        if let Some(rooted) = super::recovery::chassis::under_chassis(source, report) {
            body = Cow::Owned(rooted);
        }
        if let Some(quartered) = super::window_collision::quarter_windows(&body) {
            report.add("approximation", SUB, "Added paired fixed quarter glass collision and damage children");
            body = Cow::Owned(quartered);
        }
        let native = o.derived_bones == "native";
        let recover = o.recover_physics && !o.tank;
        if recover {
            if let Some(recovered) = super::recovery::recover(&body, report) {
                body = Cow::Owned(recovered);
            }
        }
        let wipers = if recover && native { super::wipers::prepare(&body.drawable, report) } else { None };
        let drawable = wipers.as_ref().unwrap_or(&body.drawable);
        let own = drawable.skeleton.as_ref().ok_or("'NoneType' object has no attribute 'bones'")?;
        let cabin = o.cabin_light.map(|lamp| lamp.position());
        let (mut skeleton, plan) =
            derive_for_file(own, &o.derived_bones, Some(drawable), Some(&mut *report), cabin, o.high_beams,
                // The shared joints replace the ones made here.
                o.shared_rig.is_none() && !o.skip_plate_search)?;
        if native {
            tuck_brakes(&mut skeleton, o.brake_inset, report)?;
        }
        super::window_collision::align_movers(&mut skeleton, &o.window_movers, report)?;
        if o.tank && native {
            skeleton = crate::convert::tank::gunner_markers(&skeleton)?;
        }
        // Derivation and lamp placement must see the native frame first.
        o.plate_mounts.apply(&mut skeleton);
        Ok(Self { body, wipers, skeleton, plan })
    }
}

/// The joints that `prepare_from_gta5` gives this body.
pub fn own_rig(source: &Fragment, o: &PrepareOptions) -> Result<SharedRig, String> {
    let Rigged { body, wipers, skeleton, plan } = Rigged::new(source, &mut ConversionReport::default(), o)?;
    let drawable = wipers.as_ref().unwrap_or(&body.drawable);
    let limits = drawable.extras.get("joints").cloned();
    let steering_rim = crate::convert::driver::Rim::measure(drawable, &plan);
    Ok(SharedRig { skeleton, limits, steering_rim })
}

/// Materials and geometry of `prepare_from_gta5` (between the skeleton and physics stages).
/// GTA V fragment (`read_yft` result) -> VI-ready `ir::Fragment` for `synth::synthesize`.
pub fn prepare_from_gta5(
    g5: &crate::gta5::Gta5Fragment,
    report: &mut ConversionReport,
    o: &PrepareOptions,
) -> Result<Fragment, String> {
    prepare_level(&g5.fragment, &g5.rsc, report, o, &mut None)
}

pub(crate) fn prepare_level(
    source: &Fragment,
    rsc: &crate::container::rsc7::Rsc7,
    report: &mut ConversionReport,
    o: &PrepareOptions,
    body_rig: &mut Option<crate::skeleton::translate::TranslatedSkeleton>,
) -> Result<Fragment, String> {
    use crate::convert::tank;
    use crate::skeleton::translate::translate_skeleton;
    let Rigged { body, wipers, skeleton: mut sk5, plan: dplan } = Rigged::new(source, report, o)?;
    let src0 = body.as_ref();
    let d5 = wipers.as_ref().unwrap_or(&src0.drawable);
    let rim = match &o.shared_rig {
        Some(shared) => shared.steering_rim,
        None => crate::convert::driver::Rim::measure(d5, &dplan),
    };
    let reg = ShaderRegistry::load()?;
    // ---- skeleton
    let mut source_bones = d5.skeleton.as_ref().ok_or("'NoneType' object has no attribute 'bones'")?.bones.clone();
    let mut limits = d5.extras.get("joints");
    // V bone index -> index in the joint list of the car
    let mut places: Vec<usize> = (0..sk5.bones.len()).collect();
    if let Some(shared) = &o.shared_rig {
        let mut rig = shared.clone();
        places = rig.add(&sk5.bones)?;
        if rig.skeleton.bones.len() != shared.skeleton.bones.len() {
            return Err("The joint list of the car misses joints of this file".into());
        }
        sk5 = rig.skeleton;
        limits = shared.limits.as_ref();
        for (bone, &place) in source_bones.iter_mut().zip(&places) {
            bone.name.clone_from(&sk5.bones[place].name);
        }
    }
    let mut tsk = translate_skeleton(&sk5, limits, Some(&mut *report))?;
    tsk.bone_remap = places.iter().map(|&place| tsk.bone_remap[place]).collect();
    if let Some(plan) = o.aircraft_entries {
        crate::convert::entry::bind_aircraft_entries(&mut tsk,plan)?;
        report.add("approximation", SUB, "Bound canopy roles to authored aircraft entry sides using paired native animations");
    } else if !o.tank && o.front_entries != crate::convert::entry::FrontEntries::Standard {
        let authored = o.front_entries == crate::convert::entry::FrontEntries::Reversed;
        if crate::convert::entry::bind_front_entries(&mut tsk)? {
            report.add("approximation", SUB, if authored {
                "Applied vehiclelayouts.meta front door and handle links using native entry animations"
            } else {
                "Inferred right-hand drive from the steering wheel, front seats, doors and handles"
            });
        } else if authored {
            report.add("info", SUB, "Kept existing door bindings: rig did not confirm reversed front entry links");
        }
    }
    if o.tank {
        if o.derived_bones == "native" && tank::align_gunner(&mut tsk)? {
            report.add("approximation", SUB, "Aligned the independent upper turret with the VI gunner frame");
        }
        if tank::align_primary(&mut tsk)? {
            report.add("info", SUB, "Aligned primary barrel, elevation and muzzle to native tank axes");
        }
        let drop = tank::fit_driver(&mut tsk, src0)?;
        if drop != 0.0 {
            report.add("approximation", SUB, format!("Lowered tank driver socket {drop:.3} m for hull clearance"));
        }
    }
    if o.derived_bones == "native" && !o.tank {
        if let Some(high) = body_rig {
            tsk.match_body_layout(high, report);
        } else {
            *body_rig = Some(tsk.clone());
        }
    }
    let bones: Vec<crate::ir::Bone> = tsk
        .skeleton
        .bones
        .iter()
        .map(|v| {
            let mut g6 = Dict::new();
            g6.set("attach_hash", v.attach_hash);
            g6.set("mirror", v.mirror);
            let mut extras = Dict::new();
            extras.set("gta6", Value::Dict(g6));
            crate::ir::Bone {
                name: v.name.clone(),
                name_hash: v.name_hash,
                tag: v.tag,
                parent: v.parent,
                translation: NdArray::from_f32(vec![3], &v.translation),
                rotation: NdArray::from_f32(vec![4], &v.rotation),
                scale: NdArray::from_f32(vec![3], &v.scale),
                flags: v.flags,
                inverse_bind: v.inverse_bind.map(|m| NdArray::from_f64(vec![4, 4], &m.concat())),
                extras,
            }
        })
        .collect();
    let (s0, s1, s2) = tsk.skeleton.signatures;
    let mut sg6 = Dict::new();
    sg6.set("signatures", Value::List(vec![Value::Int(s0 as i128), s1.into(), Value::Int(s2 as i128)]));
    let mut skx = Dict::new();
    skx.set("gta6", Value::Dict(sg6));
    let sk = Skeleton { bones: bones.clone(), extras: skx };
    // Keep physics on the original joints. Only the visible brake carrier
    // follows the non-spinning caliper sibling instead of the rotating hub.
    let mut remap: Vec<i64> = tsk.bone_remap.iter().map(|&x| x as i64).collect();
    for (source, target) in &dplan.caliper_meshes {
        if let Some(index) = bones.iter().position(|b| b.name == *target) {
            remap[*source] = index as i64;
            report.add("info", SUB, format!("Bound {} geometry to {target}", source_bones[*source].name));
        }
    }
    let stage = SkeletonStage {
        bones,
        skeleton: sk.clone(),
        source_bones,
        remap,
        joint_limits: Value::List(tsk.joint_limits.iter().map(|j| j.to_value()).collect()),
        derived_bones: dplan.as_dict(),
    };
    let mut finishes = Vec::new();
    let (mut shaders, mut lods, sel) = translate_drawable(
        rsc, source.name.as_deref(), d5, &stage, &reg, o, report, &mut finishes,
    )?;
    if o.prune_shaders {
        let mut used: Vec<i64> = lods.iter().flatten().flat_map(|l| &l.models).flat_map(|m| &m.geometries).map(|g| g.shader_index).collect();
        used.sort();
        used.dedup();
        if used.len() < shaders.len() {
            for g in lods.iter_mut().flatten().flat_map(|l| l.models.iter_mut()).flat_map(|m| m.geometries.iter_mut()) {
                g.shader_index = used.iter().position(|&u| u == g.shader_index).unwrap() as i64;
            }
            report.add(
                "info",
                SUB,
                format!(
                    "shader group: {} of {} GTA V shaders are drawn by the selected LODs; the {} undrawn ones are \
                     not written (GTA V indices kept: [{}])",
                    used.len(),
                    shaders.len(),
                    shaders.len() - used.len(),
                    used.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", ")
                ),
            );
            let mut old: Vec<Option<Shader>> = shaders.into_iter().map(Some).collect();
            shaders = used.iter().map(|&i| old[i as usize].take().unwrap()).collect();
        }
    }
    let copies = unique_materials::unshare(&mut shaders, &mut lods);
    if copies > 0 {
        report.add("info", "materials", format!("{copies} material copies: no model uses a material twice"));
    }
    report.add(
        "info",
        SUB,
        "blend indices remapped V palette -> translated VI skeleton bone index; single-bone geometries use the \
         meshlet-head rigid bone; bone masks = {0} + bones used",
    );
    let nchild_geo: usize = src0
        .children
        .iter()
        .filter_map(|c| c.drawable.as_ref())
        .flat_map(|d| d.lods.iter().flatten())
        .flat_map(|l| &l.models)
        .map(|m| m.geometries.len())
        .sum();
    if nchild_geo > 0 {
        report.add(
            "unsupported",
            SUB,
            format!(
                "{nchild_geo} geometries of GTA V child drawables (wheel rim/tyre) not converted: GTA VI draws wheels \
                 from separate shared rim/tyre resources (policy: reuse a native GTA VI rim; GTA V rim conversion not \
                 implemented, optional); wheel dimensions are extracted into the report (rageconv.convert.wheels)"
            ),
        );
    }
    // drawable bbox must contain every selected LOD
    let (mut bmin, mut bmax) = (d5.bbox_min.clone(), d5.bbox_max.clone());
    let allp: Vec<&NdArray> = sel
        .iter()
        .filter_map(|&k| d5.lods[k].as_ref())
        .flat_map(|l| &l.models)
        .flat_map(|m| &m.geometries)
        .map(|g| &g.vertices.positions)
        .collect();
    if let (Some(lo_a), Some(hi_a), false) = (&bmin, &bmax, allp.is_empty()) {
        let mut vlo = [f32::INFINITY; 3];
        let mut vhi = [f32::NEG_INFINITY; 3];
        for p in &allp {
            let v = p.to_f32();
            for r in v.chunks_exact(3) {
                for k in 0..3 {
                    // numpy min/max propagate NaN; the fixtures have none
                    vlo[k] = vlo[k].min(r[k]);
                    vhi[k] = vhi[k].max(r[k]);
                }
            }
        }
        let lo: Vec<f64> = (0..3).map(|i| lo_a.get_f64(i)).collect();
        let hi: Vec<f64> = (0..3).map(|i| hi_a.get_f64(i)).collect();
        if (0..3).any(|k| (vlo[k] as f64) < lo[k] - 1e-3) || (0..3).any(|k| (vhi[k] as f64) > hi[k] + 1e-3) {
            let nlo: Vec<f64> = (0..3).map(|k| lo[k].min(vlo[k] as f64)).collect();
            let nhi: Vec<f64> = (0..3).map(|k| hi[k].max(vhi[k] as f64)).collect();
            report.add(
                "approximation",
                SUB,
                format!(
                    "drawable bbox: the GTA V box does not contain all LOD geometry; widened to [{}]..[{}] (GTA VI \
                     boxes contain every LOD on all natives with an untranslated frame)",
                    nlo.iter().map(|x| format!("{x:.4}")).collect::<Vec<_>>().join(", "),
                    nhi.iter().map(|x| format!("{x:.4}")).collect::<Vec<_>>().join(", ")
                ),
            );
            bmin = Some(NdArray::from_f64(vec![3], &nlo));
            bmax = Some(NdArray::from_f64(vec![3], &nhi));
        }
    }
    let name = format!("{}.#ft", src0.name.clone().unwrap_or_else(|| "converted".into()).rsplit('/').next().unwrap());
    let mut dx = Dict::new();
    dx.set("joint_limits", stage.joint_limits.clone());
    let mut dg6 = Dict::new();
    dg6.set("unk_100", 0x3F19_0003i64);
    dx.set("gta6", Value::Dict(dg6));
    let dr = Drawable {
        name: Some(name.clone()),
        shaders,
        lods,
        skeleton: Some(sk.clone()),
        bounding_sphere: d5.bounding_sphere.clone(),
        bbox_min: bmin,
        bbox_max: bmax,
        embedded_textures: finishes,
        unknown: vec![],
        extras: dx,
    };
    let mut frag = Fragment { name: Some(name), drawable: dr, ..Default::default() };
    frag.extras.set("derived_bones", stage.derived_bones.clone());
    // ---- physics
    if src0.bound.is_some() && !src0.groups.is_empty() && !src0.children.is_empty() {
        let mut windowed;
        let src = if o.derived_bones == "native" {
            windowed = crate::gta6::window_collision::window_collisions(src0, report)?;
            if o.recover_physics && !o.tank {
                super::recovery::align_crossed_wheels(&mut windowed, &sk5, report)?;
            }
            if let Some(fit) = o.tyres {
                super::recovery::fit_tyres(&mut windowed, &sk5, fit, report);
            }
            if o.door_hinges && !o.tank {
                super::recovery::hinges(&mut windowed, &sk5, report)?;
            }
            &windowed
        } else {
            src0
        };
        physics_stage(&mut frag, src, &tsk, &sk, o.tank, report)?;
        if let Some(fit) = o.rider {
            let worlds = crate::skeleton::vi_skeleton::bind_worlds(&tsk.skeleton.bones)?;
            let rows = super::damage::rider(fit, &frag.drawable, &worlds)?;
            report.add("approximation", SUB, format!("Derived {} motorcycle rider bounds", rows.len()));
            frag.extras.set("rider_bounds", Value::List(rows));
        }
        if let Some(rim) = rim {
            frag.extras.set("steering_rim", NdArray::from_f32(vec![3], &[rim.depth, rim.radius, rim.half_width]));
            report.add("approximation", SUB, format!(
                "Derived steeringwheel grip bounds (depth {:.4} m, rim radius {:.4} m, half-width {:.4} m)",
                rim.depth, rim.radius, rim.half_width));
        }
        if let Some(rows) = super::recovery::audit(source, src) {
            frag.extras.set("collision_audit", rows);
        }
        if !o.no_panel_bounds {
            let worlds = crate::skeleton::vi_skeleton::bind_worlds(&tsk.skeleton.bones)?;
            let boxes = super::damage::derive(d5, &frag.drawable, &stage.remap, &worlds);
            if !boxes.is_empty() {
                report.add("info", SUB, format!("derived {} bone-local panel bounds", boxes.len()));
                frag.extras.set("panel_bounds", Value::List(boxes));
            }
        }
    }
    report.add(
        "unsupported",
        SUB,
        "deformation lattice, vehicle record and the per-bone matrix set are not generated",
    );
    Ok(frag)
}

// Recovered panes are fitted to vehicle_vehglass triangles. Inner glass and
// the outer pane can share both a bone and a VI shader. Use the original
// material to distinguish them even when another LOD reorders the draws.
// Authored glass records already identify their own source geometry.
#[derive(Debug, PartialEq, Eq)]
enum PaneDraw {
    Unique(u16),
    Missing,
    Ambiguous,
}

fn pane_draw_status(geos: &[Geometry], shaders: &[Shader], bone: i64, authored: Option<u16>) -> PaneDraw {
    let mut matches = geos.iter().enumerate().filter(|(_, g)| {
        if !g.bone_palette.as_ref().is_some_and(|p| p.contains(&bone)) {
            return false;
        }
        let shader = &shaders[g.shader_index as usize];
        shader.name_hash as u32 == 0xfa9cc069 && match authored {
            Some(source) => g.extras.get("source_geometry").and_then(Value::as_int) == Some(source as i128),
            None => shader.extras.get("v_shader").and_then(Value::as_str) == Some("vehicle_vehglass"),
        }
    });
    let Some((index, _)) = matches.next() else { return PaneDraw::Missing };
    if matches.next().is_some() { return PaneDraw::Ambiguous; }
    u16::try_from(index).map_or(PaneDraw::Missing, PaneDraw::Unique)
}

#[cfg(test)]
fn pane_draw(geos: &[Geometry], shaders: &[Shader], bone: i64, authored: Option<u16>) -> Option<u16> {
    match pane_draw_status(geos, shaders, bone, authored) {
        PaneDraw::Unique(index) => Some(index),
        PaneDraw::Missing | PaneDraw::Ambiguous => None,
    }
}

fn has_exterior_glass_draw(geos: &[Geometry], shaders: &[Shader]) -> bool {
    geos.iter().any(|g| {
        let shader = &shaders[g.shader_index as usize];
        shader.name_hash as u32 == 0xfa9cc069
            && shader.extras.get("v_shader").and_then(Value::as_str) == Some("vehicle_vehglass")
    })
}

#[test]
fn recovered_glass_distinguishes_inner_skin_from_breakable_pane() {
    let shaders = ["vehicle_vehglass_inner", "vehicle_vehglass"].map(|source| {
        let mut shader = Shader { name_hash: 0xfa9cc069, ..Default::default() };
        shader.extras.set("v_shader", source);
        shader
    });
    let mut geos = [0, 1].map(|shader_index| {
        let mut g = Geometry { shader_index, bone_palette: Some(vec![7]), ..Default::default() };
        g.extras.set("source_geometry", shader_index + 10);
        g
    });
    assert_eq!(pane_draw(&geos, &shaders, 7, None), Some(1));
    assert_eq!(pane_draw(&geos, &shaders, 7, Some(10)), Some(0));
    assert_eq!(pane_draw(&geos, &shaders, 8, None), None);
    assert_eq!(pane_draw_status(&geos, &shaders, 8, None), PaneDraw::Missing);
    assert_eq!(pane_draw(&geos[..1], &shaders, 7, None), None);
    geos.reverse();
    assert_eq!(pane_draw(&geos, &shaders, 7, None), Some(0));
    geos[1].shader_index = 1;
    assert_eq!(pane_draw(&geos, &shaders, 7, None), None);
    assert_eq!(pane_draw_status(&geos, &shaders, 7, None), PaneDraw::Ambiguous);
}

#[test]
fn level_without_exterior_glass_draw_is_recognized() {
    let mut exterior = Shader { name_hash: 0xfa9cc069, ..Default::default() };
    exterior.extras.set("v_shader", "vehicle_vehglass");
    let mut inner = Shader { name_hash: 0xfa9cc069, ..Default::default() };
    inner.extras.set("v_shader", "vehicle_vehglass_inner");
    let geos = [0, 1].map(|shader_index| Geometry {
        shader_index,
        ..Default::default()
    });
    let shaders = [inner, exterior];
    assert!(has_exterior_glass_draw(&geos[1..], &shaders));
    assert!(!has_exterior_glass_draw(&geos[..1], &shaders));
    assert!(!has_exterior_glass_draw(&[], &shaders));
}

fn physics_stage(
    frag: &mut Fragment,
    src: &Fragment,
    tsk: &crate::skeleton::translate::TranslatedSkeleton,
    sk: &Skeleton,
    tank: bool,
    report: &mut ConversionReport,
) -> Result<(), String> {
    use crate::physics::fragment_translate::{child_world, serialize_physics, translate_fragment_physics};
    let po = translate_fragment_physics(src, tsk, Some(&mut *report))?;
    let ph = &po.physics;
    let worlds = crate::skeleton::vi_skeleton::bind_worlds(&tsk.skeleton.bones)?;
    let sb = src.bound.as_ref().unwrap();
    let kids5: Vec<&Bound> = if sb.kind == "composite" { sb.children.iter().collect() } else { vec![sb] };
    let mut order = vec![0usize; kids5.len()];
    for (old, &new) in po.child_remap.iter().enumerate() {
        order[new] = old;
    }
    let cx = &sb.extras;
    let fl = |k: &str| -> Result<f64, String> { cx.get(k).and_then(|v| v.as_f64()).ok_or(format!("KeyError: '{k}'")) };
    let fs = |k: &str| -> Result<Vec<f64>, String> { cx.get(k).map(floats).ok_or(format!("KeyError: '{k}'")) };
    let mut g6 = Dict::new();
    g6.set("type", 6i64);
    g6.set("flags", 1i64);
    g6.set("ref_count", 2i64);
    g6.set("unk_9c", 7i64);
    g6.set("radius", fl("sphere_radius")?);
    let mut bmm = fs("box_max")?;
    bmm.push(fl("margin")?);
    g6.set("box_max_margin", float_list(&bmm));
    g6.set("box_min", float_list(&fs("box_min")?));
    g6.set("centroid", float_list(&fs("box_center")?));
    g6.set("cg", float_list(&fs("sphere_center")?));
    let mut iv = fs("unk_60")?;
    iv.push(fl("volume")?);
    g6.set("inertia_volume", float_list(&iv));
    let mut comp = Bound { kind: "composite".into(), ..Default::default() };
    let mut raw_t: Vec<u8> = vec![];
    let mut flags: Vec<Value> = vec![];
    for (new, &old) in order.iter().enumerate() {
        let ch = &ph.children[new];
        let grp = &ph.groups[ch.group as usize];
        let part = sk.bones[grp.bone as usize].name.to_lowercase();
        let mut b = bound(kids5[old], new as i64, report, if tank { &part } else { "" })?;
        let src_mats = kids5[old].extras.get("materials").and_then(|m| m.as_seq()).map(|s| s.to_vec()).unwrap_or_default();
        if !tank && b.kind == "geometry" {
            let arrays = b.extras.get_mut("arrays").unwrap().as_dict_mut().unwrap();
            let mats = arrays.get_mut("materials").unwrap();
            if let Value::List(l) = mats {
                for (i, m) in src_mats.iter().enumerate() {
                    // Dominator and Elegy: painted sheet metal, tempered glass, laminated windshield.
                    let id = match (m.at("type").as_int(), m.at("flags").as_int()) {
                        (Some(116), Some(0)) => 0x3056,
                        (Some(120 | 121), Some(0x84)) => 0x8400_364f,
                        (Some(122), Some(0x84)) => 0x8400_5dcc,
                        _ => continue,
                    };
                    if let Some(slot) = l.get_mut(i) {
                        *slot = Value::Int(id);
                    }
                }
            }
        }
        if part == "chassis_dummy" && b.kind == "box" {
            b.extras.get_mut("gta6").unwrap().as_dict_mut().unwrap().set("material", int_list(&[0i64, 0, 0, 0]));
        } else if part == "chassis_lowlod" && b.kind == "geometry" {
            let arrays = b.extras.get_mut("arrays").unwrap().as_dict_mut().unwrap();
            if let Some(Value::List(l)) = arrays.get_mut("materials") {
                for m in l.iter_mut() {
                    let v = m.as_int().unwrap() as i64;
                    *m = Value::Int(((v & 0xffff0000) | 0x3056) as i128);
                }
            }
        }
        comp.children.push(b);
        let m = child_world(ph, &worlds, new);
        raw_t.extend(encode_composite_matrix(&m, grp.bone_hash as u32));
        flags.push(Value::Int(ch.type_flags as i128));
        flags.push(Value::Int(ch.include_flags as i128));
    }
    let mut arrays = Dict::new();
    arrays.set("transforms_raw", Value::Bytes(raw_t));
    arrays.set("child_flags", Value::List(flags));
    // Native vehicle composites carry a spatial index even when the V
    // source omitted it. Synth builds it from the final child order and poses.
    arrays.set("bvh", !comp.children.is_empty());
    let mut ex = Dict::new();
    ex.set("gta6", Value::Dict(g6));
    ex.set("arrays", Value::Dict(arrays));
    comp.extras = ex;
    frag.bound = Some(comp);
    let (img, offs) = serialize_physics(&po, None);
    let buf = img.buf;
    let ad = crate::gta6::schemas::ARCHETYPE.decode(&buf, offs.archetype)?;
    let mut a6 = Dict::new();
    for (k, v) in ad.iter() {
        if !matches!(k.as_str(), Some("name") | Some("bound")) {
            a6.set(k.clone(), v.clone());
        }
    }
    let mut arch = Dict::new();
    arch.set("gta6", Value::Dict(a6));
    frag.archetype = arch;
    for i in 0..ph.groups.len() {
        let gd = crate::gta6::reader::FRAG_GROUP.decode(&buf, offs.groups + 0x70 * i)?;
        let mut ex = Dict::new();
        ex.set("gta6", Value::Dict(gd));
        frag.groups.push(crate::ir::FragmentGroup { name: None, parent_index: -1, child_index: 0, child_count: 0, extras: ex });
    }
    for i in 0..ph.children.len() {
        let mut cd = crate::gta6::reader::FRAG_CHILD.decode(&buf, offs.children + 0x50 * i)?;
        cd.remove("bound");
        let group = cd.get("group").and_then(|v| v.as_int()).unwrap_or(0) as i64;
        let mass = cd.get("mass").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let mut ex = Dict::new();
        ex.set("gta6", Value::Dict(cd));
        frag.children.push(crate::ir::FragmentChild { bone_tag: 0, group_index: group, mass, damaged_mass: 0.0, drawable: None, damaged_drawable: None, extras: ex });
    }
    let mut fg = Dict::new();
    fg.set(
        "bbox_min",
        match ph.cg {
            Some(c) => {
                let mut v: Vec<f64> = c.iter().map(|&x| x as f64).collect();
                v.push(0.0);
                float_list(&v)
            }
            None => Value::None,
        },
    );
    frag.extras.set("gta6", Value::Dict(fg));
    if let Some(raw) = src.extras.get("quarter_glass_raw")
        .or_else(|| src.extras.get("recovered_glass_raw"))
        .or_else(|| src.extras.get("projected_glass_raw"))
        .or_else(|| src.extras.get("vehicle_glass_windows").and_then(|v| v.get("raw")))
        .and_then(Value::as_bytes)
    {
        let model = frag.drawable.lods.iter().flatten().next().and_then(|l| l.models.first());
        let recovered = src.extras.get("recovered_glass_raw").is_some();
        let glass = super::window_collision::remap_glass_with(raw, &po.child_remap, |child, source| {
            let bone = ph.groups[ph.children.get(child).ok_or(())?.group as usize].bone as i64;
            let authored = (!recovered).then_some(source);
            let geos = &model.ok_or(())?.geometries;
            match pane_draw_status(geos, &frag.drawable.shaders, bone, authored) {
                PaneDraw::Unique(index) => Ok(Some(index)),
                // A duplicate/shadowed window bone folded into its parent door leaves no glass draw on that bone.
                PaneDraw::Missing if recovered => Ok(None),
                PaneDraw::Missing | PaneDraw::Ambiguous => Err(()),
            }
        });
        if let Some(bytes) = glass {
            frag.extras.set("vehicle_glass_raw", Value::Bytes(bytes));
        } else {
            if src.extras.get("recovered_glass_raw").is_some() {
                let has_glass = model
                    .as_ref()
                    .is_some_and(|m| has_exterior_glass_draw(&m.geometries, &frag.drawable.shaders));
                if has_glass {
                    return Err("Recovered pane has no unique final glass draw".into());
                }
                report.add(
                    "unsupported",
                    SUB,
                    "vehicle glass omitted: the exported LOD has no exterior glass draw",
                );
            } else {
                report.add("unsupported", SUB, "vehicle glass omitted: invalid block or ambiguous pane geometry");
            }
        }
    }
    report.add(
        "approximation",
        SUB,
        "bound material ids: representative native 16-bit id per bound kind with the GTA V flag byte (VI material \
         table unavailable; runtime risk: surface type)",
    );
    Ok(())
}

// A handful of half-weight seams can switch the whole draw to weighted
// skinning. Only collapse exact two-way ties rounded toward rigid bodywork.
fn rigid_body_seams(g: &mut Geometry, bones: &[crate::ir::Bone]) -> usize {
    let (Some(palette), Some(ids), Some(weights)) = (
        &g.bone_palette, &g.vertices.blend_indices, &mut g.vertices.blend_weights,
    ) else { return 0 };
    if weights.dtype != DType::U8 || weights.shape != ids.shape || weights.shape.len() != 2
        || weights.shape[1] != 4
    {
        return 0;
    }
    let mut count = 0;
    for (i, row) in weights.data.chunks_exact_mut(4).enumerate() {
        let Some(slot) = row.iter().position(|&w| w == 128) else { continue };
        if !row.contains(&127) || row.iter().filter(|&&w| w != 0).count() != 2 {
            continue;
        }
        let bone = palette.get(ids.get_int(i * 4 + slot) as usize)
            .and_then(|&b| bones.get(b as usize));
        if bone.is_some_and(|b| matches!(b.name.as_str(), "bodyshell" | "chassis")) {
            row.fill(0);
            row[slot] = 255;
            count += 1;
        }
    }
    count
}

#[test]
fn body_atlas_seams_keep_moving_parts_and_true_blends() {
    let bones = ["bodyshell", "headlight_l", "handlebars"].map(|name| crate::ir::Bone {
        name: name.into(), ..Default::default()
    });
    let mut g = Geometry {
        bone_palette: Some(vec![2, 1, 0]),
        vertices: VertexData {
            blend_indices: Some(NdArray::from_u8(vec![4, 4], &[
                0,1,2,0, 0,1,0,0, 0,1,2,0, 0,0,0,0,
            ])),
            blend_weights: Some(NdArray::from_u8(vec![4, 4], &[
                0,127,128,0, 0,127,128,0, 0,100,155,0, 0,0,255,0,
            ])),
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(rigid_body_seams(&mut g, &bones), 1);
    assert_eq!(g.vertices.blend_weights.unwrap().data,
        [0,0,255,0, 0,127,128,0, 0,100,155,0, 0,0,255,0]);
}

/// Binds every vertex of a draw with a folding roof to its strongest joint.
///
/// Soft tops share vertices between their joints. The game does not show such a draw, and none of the native files behind
/// `vertex_requirements.json` has one. Converted roofs do not fold, so the shape stays the same.
fn rigid_soft_top(g: &mut Geometry, bones: &[crate::ir::Bone]) -> usize {
    let (Some(palette), Some(ids), Some(weights)) = (
        &g.bone_palette, &g.vertices.blend_indices, &g.vertices.blend_weights,
    ) else { return 0 };
    if weights.shape != ids.shape || weights.shape.len() != 2 || weights.shape[1] == 0 {
        return 0;
    }
    let (n, columns) = (weights.shape[0], weights.shape[1]);
    let weight = |v: usize, c: usize| weights.get_int(v * columns + c);
    let shared = |v: usize| (0..columns).filter(|&c| weight(v, c) != 0).count() > 1;
    let joints: Vec<u16> = (0..n).map(|v| {
        let strongest = (0..columns).rev().max_by_key(|&c| weight(v, c)).unwrap_or(0);
        ids.get_int(v * columns + strongest) as u16
    }).collect();
    let on_roof = |v: usize| palette.get(joints[v] as usize).and_then(|&b| bones.get(b as usize)).is_some_and(|b| {
        let name = b.name.to_ascii_lowercase();
        name.starts_with("soft") || name.starts_with("roof")
    });
    if !(0..n).any(|v| shared(v) && on_roof(v)) {
        return 0;
    }
    let count = (0..n).filter(|&v| shared(v)).count();
    g.vertices.blend_indices = Some(NdArray::from_u16(vec![n, 1], &joints));
    g.vertices.blend_weights = Some(NdArray::from_u8(vec![n, 1], &vec![255; n]));
    count
}

#[test]
fn a_soft_top_follows_its_strongest_joints_and_other_blends_stay() {
    let bones = ["soft_2", "chassis", "forks_u"].map(|name| crate::ir::Bone { name: name.into(), ..Default::default() });
    let weights = [100, 155, 0, 0, 255, 0, 0, 0, 128, 127, 0, 0];
    // Source files keep the joints in 16 bits.
    let draw = |ids: &[u16]| Geometry {
        bone_palette: Some(vec![2, 1, 0]),
        vertices: VertexData {
            blend_indices: Some(NdArray::from_u16(vec![3, 4], ids)),
            blend_weights: Some(NdArray::from_u8(vec![3, 4], &weights)),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut roof = draw(&[1, 2, 0, 0, 1, 0, 0, 0, 2, 1, 0, 0]);
    assert_eq!(rigid_soft_top(&mut roof, &bones), 2);
    assert_eq!(roof.vertices.blend_indices.unwrap().as_f64_vec(), [2., 1., 2.]);
    assert_eq!(roof.vertices.blend_weights.unwrap().data, [255; 3]);

    let mut forks = draw(&[1, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0]);
    assert_eq!(rigid_soft_top(&mut forks, &bones), 0);
    assert_eq!(forks.vertices.blend_weights.unwrap().data, weights);
}

/// Shader extra of glass with a picture that is not see-through.
const SOLID_PICTURE: &str = "solid_picture";

/// Adds a raw record for every material that did not come with the file of the body, so that one index fits both lists.
/// These are copies made by the conversion and the materials of attached `shells`, in any order.
fn add_records(
    records: &mut Vec<ShaderRecord>,
    shells: &[ShaderRecord],
    shaders: &[Shader],
    names: &HashMap<u32, String>,
) -> Result<(), String> {
    let mut shells = shells.iter();
    for shader in shaders.iter().skip(records.len()) {
        let record = if let Some(original) = plates::source(shader) {
            records[original].clone()
        } else if let Some(original) = glowing::source(shader) {
            ShaderRecord { name_hash: shader.name_hash, ..records[original].clone() }
        } else if let Some(original) = lenses::source(shader) {
            let mut record = records[original].clone();
            material_colour::clear_textures(&mut record, shader, names);
            record
        } else if let Some(original) = shader
            .extras
            .get("light_override_source")
            .and_then(Value::as_int)
            .and_then(|i| usize::try_from(i).ok())
        {
            records[original].clone()
        } else {
            shells.next().ok_or("an attached part has more materials than records")?.clone()
        };
        records.push(record);
    }
    if shells.next().is_some() {
        return Err("an attached part has more records than materials".into());
    }
    records.iter_mut().zip(shaders).for_each(|(record, shader)| material_colour::bind_copy(record, shader, names));
    Ok(())
}

/// Materials and geometry of `prepare_from_gta5` (between the skeleton and physics stages).
pub fn materials_and_geometry(
    g5: &crate::gta5::Gta5Fragment,
    src_drawable: &Drawable,
    skel: &SkeletonStage,
    reg: &ShaderRegistry,
    o: &PrepareOptions,
    report: &mut ConversionReport,
    finishes: &mut Vec<Texture>,
) -> Result<(Vec<Shader>, Vec<Option<Lod>>, Vec<usize>), String> {
    translate_drawable(&g5.rsc, g5.fragment.name.as_deref(), src_drawable, skel, reg, o, report, finishes)
}

// GTA V can attach a rigid model by index alone. VI body models are emitted
// at the root, so carry this attachment through the same palette path as a
// skinned wheel. Explicit vertex assignments always take precedence.
fn bind_rigid_steering(
    source: i64, panels: &mut [Geometry], bones: &[crate::ir::Bone], remap: &[i64],
) -> Result<bool, String> {
    let Some(wheel) = remap.get(source as usize).and_then(|&i| bones.get(i as usize)) else {
        return Ok(false);
    };
    if !wheel.name.eq_ignore_ascii_case("steeringwheel") || panels.iter().any(|g| {
        g.vertices.blend_indices.is_some() || g.vertices.blend_weights.is_some()
    }) {
        return Ok(false);
    }
    // Undo the exact inverse bind that the target skin will apply. Some
    // source files store mesh offsets relative to a different rest frame.
    let inverse = wheel.inverse_bind.as_ref().ok_or("missing steering wheel inverse bind")?;
    let bind = crate::skeleton::la::try_inv4(&crate::skeleton::vi_skeleton::m4_of_nd(inverse))?;
    for g in panels {
        crate::convert::mods::place_geometry(g, &bind, Some(source));
    }
    Ok(true)
}

fn translate_drawable(
    rsc: &crate::container::rsc7::Rsc7,
    src_name: Option<&str>,
    d5: &Drawable,
    skel: &SkeletonStage,
    reg: &ShaderRegistry,
    o: &PrepareOptions,
    report: &mut ConversionReport,
    finishes: &mut Vec<Texture>,
) -> Result<(Vec<Shader>, Vec<Option<Lod>>, Vec<usize>), String> {
    let bones = &skel.bones;
    let remap = &skel.remap;
    let nb = bones.len() as i64;
    // ---- materials
    let names = crate::materials::database::load_names()?;
    let mut sg = crate::materials::shadergroup::gta5_fragment_shader_group(
        &rsc.r#virtual,
        &rsc.physical,
    )
    .map_err(|e| format!("{e:?}"))?;
    if let Some(Value::List(extra)) = d5.extras.get("mod_shader_records") {
        for v in extra {
            sg.shaders.push(
                <crate::materials::shadergroup::ShaderRecord as crate::pyobj::FromValue>::from_value(v)?,
            );
        }
    }
    add_records(&mut sg.shaders, &o.extra_shader_records, &d5.shaders, &names)?;
    let mut shaders: Vec<Shader> = vec![];
    let mut primary_panels: HashSet<i64> = HashSet::new();
    let mut livery_uv = HashSet::new();
    let mut mirror_candidates = HashSet::new();
    let mut mirror_variants = HashMap::new();
    let mut chrome_candidates: HashSet<i64> = HashSet::new();
    let mut chrome_variants: Vec<(i64, i64)> = vec![];
    let mut white_modulation: HashSet<i64> = HashSet::new();
    let assets = o.texture_assets.as_ref();
    if !o.livery_bindings.is_empty() || o.livery.is_some() || d5.extras.get("kit_livery").is_some() {
        for (index, rec) in sg.shaders.iter_mut().enumerate() {
            let Some(livery_choice) = d5.shaders.get(index)
                .and_then(|s| crate::convert::mods::kit_layer(d5, s))
                .or_else(|| o.livery_bindings.get(&index).map(String::as_str))
                .or(o.livery.as_deref()) else { continue };
            let low_choice = livery_choice.to_ascii_lowercase();
            let vname = names
                .get(&(rec.name_hash as u32))
                .cloned()
                .or_else(|| crate::materials::legacy_names::name(rec.name_hash as u32));
            let is_paint = vname
                .as_deref()
                .is_some_and(|n| n.starts_with("vehicle_paint"));
            if !is_paint {
                continue;
            }
            for p in &rec.descriptor.params {
                if p.kind() == 0 && p.hash == mapping::SECOND_DIFFUSE {
                    if livery_choice.is_empty() {
                        rec.textures[p.index()] = None;
                    } else if let Some(tex) = assets.and_then(|a| a.get(&low_choice)) {
                        rec.textures[p.index()] = Some(crate::materials::shadergroup::TextureSlot {
                            slot: 0,
                            ptr: 0,
                            key64: tex.key64,
                            name_hash: tex.name_hash.map(|h| h as u32),
                            inline_name: None,
                            name: tex.name.clone(),
                            width: Some(tex.width),
                            height: Some(tex.height),
                            embedded: false,
                            raw: vec![],
                        });
                    }
                }
            }
        }
    }
    let skins = mapping::opaque_liveries(&sg.shaders, assets, &decode_rgba_bytes);
    // A prepared native decal owns a separate coverage map. On compatible
    // panels it can supply colour exactly like a full skin. Keep the ordinary
    // alpha compositing path for every other surface, including Fixed.
    let authored = o.native_livery.as_ref().is_some_and(NativeLivery::uses_source_artwork);
    let decal = o.livery.as_deref().filter(|_| authored && !o.motorcycle)
        .map(str::to_ascii_lowercase).filter(|s| !skins.contains(s));
    let streams = crate::gta6::vertex_requirements::stream_masks(d5, o.lods.as_deref());
    for (index, rec) in sg.shaders.iter().enumerate() {
        let custom = d5.shaders.get(index).is_some_and(|s| crate::convert::plates::source(s).is_some());
        let masked = d5.shaders.get(index).is_some_and(|shader| {
            mapping::masked_overlay(shader, assets, &decode_rgba_bytes)
                || (o.alpha_badges && shader.name.as_deref() == Some("vehicle_badges"))
        });
        let body_atlas = assets.is_some_and(|a| mapping::emissive_body_atlas(d5, index, a));
        let source = d5.shaders.get(index);
        let mesh_finish = source.zip(assets)
            .and_then(|(s, a)| mapping::mesh_trim_finish(s, |name| a.get(name)));
        let plate = source.is_some_and(|s| s.name.as_deref() == Some("vehicle_licenseplate"));
        let panel = source.and_then(|s| o.factory.panel(s, |n| assets.is_some_and(|a| a.contains_key(n)))).filter(|_| !plate && !custom && !masked && !body_atlas);
        let factory_chrome = panel.zip(source).is_some_and(|(p, s)| p.native_chrome(s, o.paint_layers.contains_key(&index)));
        let trim = source.filter(|_| !factory_chrome).and_then(|s| {
            let paint = crate::preview_style::mesh_tint(s, o.secondary_trim, o.dashboard)?;
            o.finish_namespace.as_ref()?;
            let diffuse = s.params.iter().find(|p| p.name.as_deref() == Some("DiffuseSampler"))?
                .value.get("name")?.as_str()?.to_lowercase();
            let assets = assets?;
            // A secondary panel can use a shared placeholder for colour
            // while supplying a real gloss map. Keep both on one material.
            if diffuse == "vehicle_generic_smallspecmap" && !assets.contains_key(&diffuse)
                && crate::preview_style::secondary_mesh(s)
                && s.params.iter().any(|p| p.name.as_deref() == Some("SpecSampler")
                    && p.value.get("name").and_then(Value::as_str)
                        .is_some_and(|n| assets.contains_key(&n.to_lowercase())))
            {
                return Some((None, paint));
            }
            let tex = assets.get(&diffuse)?;
            (!tex.mips.is_empty() && tex.depth <= 1).then_some((Some(diffuse), paint))
        });
        let mat_ov = o.material_overrides.as_ref().and_then(|ov| {
            let v_name = source.and_then(|s| s.name.as_deref()).unwrap_or("");
            if crate::convert::material_overrides::is_emissive_shader(v_name) {
                return None;
            }
            let diff = source.and_then(|s| crate::convert::material_overrides::shader_tex_name(s, "DiffuseSampler"));
            let spec = source.and_then(|s| crate::convert::material_overrides::shader_tex_name(s, "SpecSampler"));
            ov.find_for_shader(index, v_name, diff.as_deref(), spec.as_deref())
        });
        let ov_chrome = mat_ov.is_some_and(|m| m.chrome == Some(true) || m.preset.as_deref() == Some("chrome"));
        let finish = if factory_chrome || ov_chrome {
            Some(mapping::TrimFinish::Chrome)
        } else if trim.is_some() || plate || o.matte_trim.contains(&index) {
            Some(mapping::TrimFinish::Textured)
        } else {
            mesh_finish
        };
        let chrome = finish == Some(mapping::TrimFinish::Chrome);
        let tinted = trim.is_some();
        let translate = |skins: &HashSet<String>| mapping::translate_with_streams(
            rec,
            &names,
            reg,
            o.lowest_detail,
            o.available_textures.as_ref(),
            skins,
            o.tank,
            masked,
            streams.get(index).copied().unwrap_or_default(),
            assets,
            o.paint_layers.contains_key(&index) || d5.shaders.get(index).is_some_and(|s|
                mapping::primary_paint_skin(s, assets, &decode_rgba_bytes).is_some()),
            body_atlas,
            finish,
        );
        let mut decal_skins;
        let mut plan = translate(&skins)?;
        let mut panel_skins = &skins;
        if let Some(sign) = decal.as_ref().filter(|s| {
            !o.matte_trim.contains(&index)
                && secondary_diffuse(rec).is_some_and(|t| t.eq_ignore_ascii_case(s))
                && has_wrap_uv(d5, o.lods.as_deref(), index)
        }) {
            decal_skins = skins.clone();
            decal_skins.insert(sign.clone());
            let candidate = translate(&decal_skins)?;
            if wrap_candidate(rec, &candidate, true) {
                panel_skins = &decal_skins;
                plan = candidate;
            }
        }
        let skins = panel_skins;
        let here = shaders.len() as i64;
        if chrome_candidate(&plan, assets)? {
            chrome_candidates.insert(here);
        }
        let mut mat = plan.material.clone();
        if plate && plan.target.as_deref() == Some("standard_vehicle") {
            let background = plan.actions.iter().any(|a| a.source.eq_ignore_ascii_case("PlateBgTex") && a.action == "texture");
            if let Some(tx) = o.plate.as_ref().filter(|_|custom) {
                let name = tx.name.as_deref().ok_or("Missing plate texture name")?;
                let key = tx.key64.ok_or("Missing plate key")?;
                if assets.is_some_and(|map| map.values().any(|t| t.key64 == tx.key64 || t.name_hash == tx.name_hash)) {
                    return Err("Plate texture name already in use".into());
                }
                if !finishes.iter().any(|t| t.key64 == tx.key64) {
                    finishes.push(tx.clone());
                }
                let m = mat.as_mut().ok_or("Missing plate material")?;
                m.set_texture("DiffuseTex", Some(&format!("{key:016X}")), "Workshop plate", tx.name_hash)?;
                let slot = m.schema.param("DiffuseTex")?.slot.ok_or("Missing plate slot")? as usize;
                m.textures[slot].as_mut().ok_or("Missing plate binding")?.set("source_texture", name);
                m.set_texture("BumpTex", Some("AD54F974B44DD962"), "flat normal", Some(0x89AE2DD8))?;
            } else if !background {
                mat.as_mut().ok_or("Missing plate material")?.set_texture(
                    "DiffuseTex", Some("5D7A3A87CC19967D"), "blank plate", Some(0x5C74C225))?;
                plan.approximations.push("Shared plate background unavailable, using blank plate".into());
            }
            white_modulation.insert(here);
        }
        let shared_dark_trim = mesh_finish == Some(mapping::TrimFinish::Textured)
            || (!custom
                && plan.v_shader == "vehicle_mesh"
                && plan.target.as_deref() == Some("standard_vehicle")
                && plan.actions.iter().any(|a| {
                    a.source.eq_ignore_ascii_case("DiffuseTex")
                        && a.action == "native"
                        && a.source_value.as_str().is_some_and(|n| {
                            matches!(
                                n.to_ascii_lowercase().as_str(),
                                "black" | "dinghyblack" | "vehicle_generic_black_plastic"
                            )
                        })
                }));
        if !custom && shared_dark_trim && plan.target.as_deref() == Some("standard_vehicle") {
            let m = mat.as_mut().ok_or("Missing trim material")?;
            if let (Some(namespace), Some(assets)) = (&o.finish_namespace, assets) {
                crate::materials::finish::bind_black_trim(m, namespace, assets, finishes)?;
                plan.approximations.push("Shared black trim baked with source specular map".into());
            } else {
                m.set_texture("DiffuseTex", Some("5D7A3A87CC19967D"), "native white", Some(0x5C74C225))?;
                let mut tint = srgb_linear(mapping::TRIM_BLACK);
                tint.push(0.);
                m.set_value("TintOverride", &tint, "shared black trim")?;
                plan.approximations.push("Shared black trim tinted over white with source specular map".into());
            }
            white_modulation.insert(here);
        }
        let two_lyr = matches!(
            plan.target.as_deref(),
            Some("standard_vehicle_2lyr") | Some("standard_vehicle_2lyr_lod")
        );
        let mut full_livery_applied = false;
        // The game ignores a tint on its layered paint, so a picked colour is always baked.
        let picked = o.primary_color.filter(|_| {
            o.picked_paint
                && (has_list_prefix(&plan, [2.0, 1.0, 1.0])
                    || (has_list_prefix(&plan, [2.0, 2.0, 2.0]) && o.secondary_swatch == o.paint_swatch))
        });
        if !custom && !chrome && two_lyr && plan.v_shader.starts_with("vehicle_paint") {
            if let (Some(namespace), Some(assets)) = (&o.finish_namespace, assets) {
                if let Some(n) = secondary_diffuse(rec) {
                    let low = n.to_ascii_lowercase();
                    if !skins.contains(&low) {
                        if let Some(tex) = assets.get(&low).filter(|t| !t.mips.is_empty()) {
                            if let Ok(mut rgba) = decode_rgba_bytes(&tex.mips[0], tex.width, tex.height, tex.dxgi_format) {
                                let artwork = o.livery_bindings.contains_key(&index)
                                    || mapping::sign_name(&low).is_some()
                                    || source.is_some_and(|s| mapping::unnumbered_artwork(s, &low, &rgba));
                                if artwork && rgba.chunks_exact(4).any(|px| px[3] > 0) {
                                    let kit_paint = source.and_then(|s| crate::convert::mods::kit_layer(d5, s))
                                        .and(o.primary_color.or(o.livery_bg));
                                    let full_livery = bake_livery(&rgba, o.livery_paintable,
                                        kit_paint.is_some() || picked.is_some());
                                    let [bg_r, bg_g, bg_b] = if full_livery {
                                        kit_paint.or(o.livery_bg).or(picked).unwrap_or([255, 255, 255])
                                    } else {
                                        [255, 255, 255]
                                    };
                                    let paint = [bg_r, bg_g, bg_b];
                                    let panel = crate::materials::livery::compose_panel(d5, index, assets,
                                        (tex.width as usize, tex.height as usize, &rgba), paint);
                                    let (width, height, tex_name) = if let Some((w, h, pixels)) = panel {
                                        // Two panels can share the decal but have different base maps or UVs.
                                        rgba = pixels;
                                        let id = crate::hashes::murmur3_x64_128(&rgba, 0, false).0;
                                        plan.approximations.push(format!("Projected '{n}' onto {w}x{h} body diffuse on UV0"));
                                        (w as i64, h as i64, format!("{namespace}/livery_{low}_{w}x{h}_{id:016x}"))
                                    } else {
                                        livery_uv.insert(here);
                                        for px in rgba.chunks_exact_mut(4) {
                                            let a = px[3] as u16;
                                            for (v, bg) in px.iter_mut().zip(paint) {
                                                *v = ((bg as u16 * (255 - a) + *v as u16 * a) / 255) as u8;
                                            }
                                            px[3] = 255;
                                        }
                                        let name = match picked {
                                            Some(_) => format!("{namespace}/livery_{low}_{bg_r:02x}{bg_g:02x}{bg_b:02x}"),
                                            None => format!("{namespace}/livery_{low}"),
                                        };
                                        (tex.width, tex.height, name)
                                    };
                                    let jh = crate::hashes::joaat(&tex_name);
                                    let mut k = 0xcbf29ce484222325u64;
                                    for b in tex_name.as_bytes() {
                                        k ^= *b as u64;
                                        k = k.wrapping_mul(0x100000001b3);
                                    }
                                    if !finishes.iter().any(|t| t.key64 == Some(k)) {
                                        finishes.push(Texture {
                                            name: Some(tex_name.clone()),
                                            name_hash: Some(jh as i64),
                                            key64: Some(k),
                                            width,
                                            height,
                                            depth: 1,
                                            dimension: 2,
                                            mip_count: 1,
                                            dxgi_format: 29,
                                            mips: vec![rgba].into(),
                                            ..Default::default()
                                        });
                                    }
                                    if full_livery && reg.contains("standard_vehicle") {
                                        let mut fixed = reg.instantiate("standard_vehicle", Some(3))?;
                                        fixed.set_texture("BumpTex", Some("AD54F974B44DD962"), "flat normal", Some(0x89AE2DD8))?;
                                        fixed.set_texture("SpecularTex", Some("C519947BDA597C29"), "native specular", Some(0xF16081FC))?;
                                        fixed.set_texture("DiffuseTex", Some(&format!("{k:016X}")), "full-body livery", Some(jh as i64))?;
                                        let slot = fixed.schema.param("DiffuseTex")?.slot.ok_or("Missing diffuse slot")? as usize;
                                        if let Some(b) = fixed.textures[slot].as_mut() {
                                            b.set("source_texture", tex_name.as_str());
                                        }
                                        mat = Some(fixed);
                                        white_modulation.insert(here);
                                        full_livery_applied = true;
                                        plan.approximations.push(format!("Applied full-body livery '{n}' as non-paintable standard_vehicle"));
                                    } else if let Some(m) = mat.as_mut() {
                                        m.set_texture("DiffuseTex", Some(&format!("{k:016X}")), "livery overlay over paint", Some(jh as i64))?;
                                        let slot = m.schema.param("DiffuseTex")?.slot.ok_or("Missing diffuse slot")? as usize;
                                        if let Some(b) = m.textures[slot].as_mut() {
                                            b.set("source_texture", tex_name.as_str());
                                        }
                                        plan.approximations.push(format!("Composited transparent livery '{n}' over paintable 2-layer base"));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let layered_secondary =
            o.secondary_color.is_some() && plan.v_shader.starts_with("vehicle_paint") && two_lyr;
        if (plan.target.as_deref() == Some("standard_vehicle") || layered_secondary)
            && !custom && trim.is_none() && has_list_prefix(&plan, [2.0, 2.0, 2.0])
        {
            match o.secondary_color {
                None => report.add(
                    "unsupported",
                    "materials",
                    format!(
                        "shader {here}: secondary trim colour missing from the texture. Supply --secondary-color \
                         RRGGBB to tint this material"
                    ),
                ),
                Some(c) => {
                    let mut lin = srgb_linear(c);
                    lin.push(0.0);
                    mat.as_mut().ok_or("'NoneType' object has no attribute 'set_value'")?.set_value(
                        "TintOverride",
                        &lin,
                        "secondary trim colour",
                    )?;
                    if layered_secondary {
                        white_modulation.insert(here);
                    }
                    report.add(
                        "approximation",
                        "materials",
                        format!(
                            "shader {here}: V (2,2,2) mapped to TintOverride using secondary sRGB ({}, {}, {})",
                            c[0], c[1], c[2]
                        ),
                    );
                }
            }
        }
        if o.available_textures
            .as_ref()
            .map(|a| !a.is_empty())
            .unwrap_or(false)
            && matches!(
                plan.target.as_deref(),
                Some("standard_vehicle")
                    | Some("standard_vehicle_emissive_layer")
                    | Some("standard_vehicle_alpha")
            )
        {
            let m = mat
                .as_mut()
                .ok_or("'NoneType' object has no attribute 'textures'")?;
            let slot = m.schema.param("DiffuseTex")?.slot.unwrap() as usize;
            if let Some(d) = &m.textures[slot] {
                let st = d
                    .get("source_texture")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_lowercase();
                if o.available_textures.as_ref().unwrap().contains(&st) {
                    white_modulation.insert(here);
                    if skins.contains(&st)
                        && secondary_diffuse(rec).is_some_and(|name| name.eq_ignore_ascii_case(&st))
                    {
                        livery_uv.insert(here);
                        if let Some(name) = o.bike_livery_colour
                            .filter(|_| plan.v_shader == "vehicle_paint3" && has_list_prefix(&plan, [2., 1., 1.]))
                            .and_then(|rgb| mapping::bike_livery(&st, assets?, rgb))
                        {
                            let hash = crate::hashes::joaat(name) as i64;
                            let binding = m.textures[slot].as_mut().ok_or("Missing livery slot")?;
                            binding.set("source_texture", name);
                            binding.set("name_hash", Value::Int(hash as i128));
                            binding.set("source", "factory-colour livery");
                            report.add("approximation", "materials", format!("Matched {name} to factory bike paint in place of {st}"));
                        }
                    }
                }
            }
        }
        let mut extras = Dict::new();
        let primary_trim = o.paint_swatch.is_some() && source.is_some_and(|s| {
            crate::preview_style::plain_primary_trim(s, |n| assets.is_some_and(|a| a.contains_key(n)))
        });
        if (plan.v_shader.starts_with("vehicle_paint") || primary_trim) && two_lyr && !chrome && !full_livery_applied {
            let primary = primary_trim || has_list_prefix(&plan, [2.0, 1.0, 1.0]);
            let swatch = if primary {
                o.paint_swatch.as_ref()
            } else if has_list_prefix(&plan, [2.0, 2.0, 2.0]) {
                o.secondary_swatch.as_ref()
            } else {
                None
            };
            let swatch = swatch.filter(|_| {
                reg.contains("standard_vehicle")
                    && (primary_trim || picked.is_some()
                        || (panel.is_some() && matches!(plan.v_shader.as_str(), "vehicle_paint1" | "vehicle_paint2")
                            && o.livery.is_none() && !o.paint_layers.contains_key(&index))
                        || (o.livery.is_none() && fixed_paint_eligible(&plan, d5.shaders.get(index), assets)))
            });
            if let Some((name, key, hash)) = swatch {
                let mut fixed = reg.instantiate("standard_vehicle", Some(3))?;
                fixed.set_texture("BumpTex", Some("AD54F974B44DD962"), "flat normal", Some(0x89AE2DD8))?;
                fixed.set_texture("SpecularTex", Some("C519947BDA597C29"), "native specular", Some(0xF16081FC))?;
                fixed.set_texture("DiffuseTex", Some(&format!("{key:016X}")), "selected vehicle paint", Some(*hash))?;
                let slot = fixed.schema.param("DiffuseTex")?.slot.ok_or("Missing diffuse slot")? as usize;
                fixed.textures[slot].as_mut().ok_or("Missing paint texture")?.set("source_texture", name.as_str());
                if let (Some(colour), Some(namespace), Some(assets)) = (panel.map(|p| p.rgb).or(picked), &o.finish_namespace, assets) {
                    if let Some(base) = source.and_then(|s| patterned_base(s, assets)) {
                        crate::materials::finish::bind_colour_texture(&mut fixed, namespace, assets, finishes, &base, colour,
                            crate::materials::finish::ColourOp::Panel)?;
                    }
                }
                if primary && !o.paint_layers.contains_key(&index) && !o.matte_trim.contains(&index) {
                    if let (Some(base), Some(pearl), Some(namespace), Some(assets)) = (
                        o.primary_color, source.and_then(|s| crate::preview_style::pearl_finish(s, o.pearl)),
                        &o.finish_namespace, assets,
                    ) {
                        crate::materials::finish::bind_pearl(&mut fixed, &mut plan, namespace, assets, finishes, base, pearl, &mut extras)?;
                    }
                }
                mat = Some(fixed);
                white_modulation.insert(here);
                let slot = if primary { "primary" } else { "secondary" };
                report.add("approximation", "materials", format!("Fixed {slot} paint baked as {name}"));
            } else if primary {
                primary_panels.insert(here);
            }
            if let Some(c) = o.primary_color.filter(|_| primary && swatch.is_none()) {
                let mut lin = srgb_linear(c);
                lin.push(0.0);
                mat.as_mut()
                    .ok_or("'NoneType' object has no attribute 'set_value'")?
                    .set_value("TintOverride", &lin, "selected vehicle paint")?;
                report.add(
                    "approximation",
                    "materials",
                    format!(
                        "Single car variation tinted primary paint ({}, {}, {})",
                        c[0], c[1], c[2]
                    ),
                );
            }
            if primary && swatch.is_none() { report.add(
                "approximation",
                "materials",
                format!(
                    "shader {here}: V (2,1,1) treated as primary paint, vertex color 0 adapted to native exterior \
                     panel values"
                ),
            ); }
        }
        if let Some(ov) = mat_ov.filter(|m| m.has_edits() && !chrome) {
            let is_2lyr = mat.as_ref().and_then(|m| m.schema.name.as_deref())
                .is_some_and(|n| matches!(n, "standard_vehicle_2lyr" | "standard_vehicle_2lyr_lod"));
            let needs_single = ov.color.is_some()
                || ov.metalness.is_some()
                || ov.roughness.is_some()
                || ov.specular_intensity.is_some()
                || ov.fresnel.is_some()
                || ov.bumpiness.is_some()
                || ov.preset.as_deref().is_some_and(|p| p != "auto");
            if is_2lyr && needs_single && reg.contains("standard_vehicle") {
                let mut fixed = reg.instantiate("standard_vehicle", Some(3))?;
                fixed.set_texture("BumpTex", Some("AD54F974B44DD962"), "flat normal", Some(0x89AE2DD8))?;
                fixed.set_texture("SpecularTex", Some("C519947BDA597C29"), "native specular", Some(0xF16081FC))?;
                fixed.set_texture("DiffuseTex", Some("5D7A3A87CC19967D"), "native white", Some(0x5C74C225))?;
                if ov.color.is_none() {
                    if let (Some(rgb), Some(namespace), Some(assets)) = (
                        o.primary_color.filter(|_| has_list_prefix(&plan, [2.0, 1.0, 1.0])),
                        &o.finish_namespace,
                        assets,
                    ) {
                        crate::materials::finish::bind_colour(&mut fixed, namespace, assets, finishes, rgb, "custom_mat")?;
                    }
                }
                mat = Some(fixed);
                white_modulation.insert(here);
            }
        }
        let mut mat = mat.ok_or_else(|| format!(
            "shader {} has no compatible native material: {}", plan.v_shader, plan.evidence
        ))?;
        // Resolve the finish on the final shader, including fixed paint replacements.
        if body_atlas && plan.target.as_deref() == Some("standard_vehicle") {
            extras.set("body_atlas", true);
        }
        if o.matte_trim.contains(&index) {
            extras.set("matte_trim", true);
        }
        if let (Some(namespace), Some(assets)) = (&o.finish_namespace, assets.filter(|_| !custom && !chrome)) {
            if let Some((diffuse, paint)) = trim.filter(|_| plan.target.as_deref() == Some("standard_vehicle")) {
                if let Some(diffuse) = diffuse {
                    crate::materials::finish::bind_colour_texture(&mut mat, namespace, assets, finishes, &diffuse, paint,
                        crate::materials::finish::ColourOp::Tint)?;
                    plan.approximations.push(format!("Tinted {diffuse} with factory colour {paint:?}"));
                } else {
                    crate::materials::finish::bind_colour(&mut mat, namespace, assets, finishes, paint, "secondary")?;
                    extras.set("secondary_panel", true);
                    plan.approximations.push(format!("Factory secondary {paint:?} with supplied gloss"));
                }
                white_modulation.insert(here);
            }
            if let Some(power) = source.and_then(|s| crate::preview_style::wheel_reflection(s, &d5.shaders)) {
                extras.set("wheel_reflection", power as f64);
            }
            let target = if o.lowest_detail { "standard_vehicle_2lyr_lod" } else { "standard_vehicle_2lyr" };
            // A native item supplies all RGB channels directly. The neutral-body
            // restriction is specific to the fallback's coloured detail pass.
            let wrap = !o.motorcycle && !o.matte_trim.contains(&index)
                && livery_uv.contains(&here) && wrap_candidate(rec, &plan, authored)
                && reg.contains(target) && reg.contains("standard_vehicle_alpha")
                && has_wrap_uv(d5, o.lods.as_deref(), index)
                && mat.texture("DiffuseTex")?.is_some_and(|t| {
                    t.get("source_texture").and_then(|s| s.as_str())
                        .is_some_and(|name| {
                            let name = name.to_ascii_lowercase();
                            skins.contains(&name) && if authored {
                                o.livery.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(&name))
                            } else {
                                assets.get(&name).is_some_and(wrap::neutral_body)
                            }
                        })
                });
            // A resolved opaque skin already supplies all of the colour. Do
            // not blend it with the underlying paint a second time.
            if let (Some(layer), Some(mut paint)) = (o.paint_layers.get(&index).filter(|_| !wrap), o.primary_color) {
                if plan.target.as_deref() == Some("standard_vehicle") {
                    if matches!(plan.v_shader.as_str(), "vehicle_paint3" | "vehicle_paint4") {
                        if let Some(pearl) = source.and_then(|s| crate::preview_style::pearl_finish(s, o.pearl)) {
                            paint = crate::materials::finish::pearl_base(&mut plan, assets, paint, pearl, &mut extras);
                        }
                    }
                    use crate::materials::finish::ColourOp;
                    let op = if plan.v_shader == "vehicle_paint4" { ColourOp::OverlayPaint4 } else { ColourOp::Overlay };
                    crate::materials::finish::bind_colour_texture(&mut mat, namespace, assets, finishes, layer, paint, op)?;
                    white_modulation.insert(here);
                    let uv = if matches!(plan.v_shader.as_str(), "vehicle_paint3" | "vehicle_paint4") {
                        livery_uv.insert(here);
                        1
                    } else {
                        0
                    };
                    plan.approximations.push(format!("Blended {layer} over factory paint on UV{uv}"));
                }
            }
            if let Some(mapping::TrimFinish::Calibrated(swatch)) = finish {
                crate::materials::finish::bind_calibrated(
                    &mut mat, &mut plan, namespace, assets, finishes, swatch, &mut extras,
                )?;
                extras.set("source_shading", true);
            } else {
                if let Some(source) = source {
                    if plan.target.as_deref() == Some("standard_vehicle_alpha") && mapping::flake_lens(source, assets) {
                        mat.set_texture("BumpTex", Some("AD54F974B44DD962"), "flat lens normal", Some(0x89AE2DD8))?;
                        plan.approximations.push("Flattened flake normal on translucent lens".into());
                    }
                    crate::materials::finish::bind_opaque_trim(source, &mut mat, namespace, assets, finishes)?;
                }
                if let Some(layout) = o.native_livery.filter(|_| wrap) {
                    mat = reg.instantiate(target, Some(0))?;
                    mapping::_panel_defaults(&mut mat)?;
                    plan.approximations.retain(|s| *s != plan.evidence);
                    plan.target = Some(target.into());
                    plan.evidence = if layout.uses_source_artwork() {
                        NativeLivery::SOURCE_RULE
                    } else {
                        "native paint and game livery items on donor UV2"
                    }.into();
                    plan.approximations.push(plan.evidence.clone());
                    plan.actions.retain(|a| !matches!(a.source.as_str(), "DiffuseTex" | "SpecularTex"));
                    extras.set("native_livery", true);
                    white_modulation.remove(&here);
                    primary_panels.remove(&here);
                    livery_uv.remove(&here);
                } else if wrap {
                    mat = wrap_panel(reg, &mat, target)?;
                    record_wrap(&mut plan, target);
                    crate::materials::finish::bind_wrap(
                        &mut mat, &plan, namespace, assets, finishes, panel, &mut extras,
                    )?;
                    extras.set("exterior_wrap", true);
                    white_modulation.remove(&here);
                } else if let Some(paint) = panel.filter(|_| mat.schema.name.as_deref() == Some("standard_vehicle")
                    && !o.matte_trim.contains(&index) && extras.get("fixed_pearl").is_none()) {
                    crate::materials::finish::bind_factory_finish(&mut mat, namespace, assets, finishes, paint, &mut extras)?;
                } else {
                    crate::materials::finish::apply(&mut plan, &mut mat, namespace, assets, finishes, &mut extras)?;
                }
            }
        }
        if let Some(ov) = mat_ov.filter(|m| m.has_edits()) {
            let schema_name = mat.schema.name.clone().unwrap_or_default();
            let schema_name = schema_name.as_str();
            if let Some(rgb) = ov.color {
                if schema_name == "standard_vehicle_glass" || schema_name == "standard_vehicle_alpha" {
                    let mut lin = srgb_linear(rgb);
                    lin.push(ov.opacity.unwrap_or(if schema_name == "standard_vehicle_glass" { 0.28 } else { 1.0 }) as f64);
                    mat.set_value("TintOverride", &lin, "user material color")?;
                } else if schema_name == "standard_vehicle" {
                    let replace = ov.color_mode.as_deref() == Some("replace");
                    if let (Some(namespace), Some(assets)) = (&o.finish_namespace, assets) {
                        let existing_tex = mat.texture("DiffuseTex").ok().flatten()
                            .and_then(|t| t.get("source_texture"))
                            .and_then(Value::as_str)
                            .map(str::to_lowercase)
                            .filter(|n| assets.contains_key(n));
                        if !replace {
                            if let Some(src_tex) = existing_tex {
                                crate::materials::finish::bind_colour_texture(
                                    &mut mat, namespace, assets, finishes, &src_tex, rgb,
                                    crate::materials::finish::ColourOp::Tint,
                                )?;
                            } else {
                                crate::materials::finish::bind_colour(&mut mat, namespace, assets, finishes, rgb, "custom_mat")?;
                            }
                        } else {
                            crate::materials::finish::bind_colour(&mut mat, namespace, assets, finishes, rgb, "custom_mat")?;
                        }
                    } else {
                        let mut lin = srgb_linear(rgb);
                        lin.push(ov.opacity.unwrap_or(0.0) as f64);
                        mat.set_value("TintOverride", &lin, "user material color")?;
                    }
                } else if mat.schema.param_by_label("TintOverride").is_some() {
                    let mut lin = srgb_linear(rgb);
                    lin.push(ov.opacity.unwrap_or(0.0) as f64);
                    mat.set_value("TintOverride", &lin, "user material color")?;
                }
            } else if let Some(opacity) = ov.opacity {
                if mat.schema.param_by_label("TintOverride").is_some() {
                    mat.set_value("TintOverride", &[1.0, 1.0, 1.0, opacity as f64], "user material opacity")?;
                }
            }
            let preset_resp = ov.preset.as_deref().and_then(crate::convert::material_overrides::preset_response);
            if schema_name == "standard_vehicle" && (ov.metalness.is_some() || ov.roughness.is_some() || preset_resp.is_some()) {
                if let (Some(namespace), Some(assets)) = (&o.finish_namespace, assets) {
                    let [pm, pr] = preset_resp.unwrap_or([36, 60]);
                    let metal = ov.metalness.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).unwrap_or(pm);
                    let rough = ov.roughness.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).unwrap_or(pr);
                    crate::materials::finish::bind_custom_finish(
                        &mut mat, namespace, assets, finishes, metal, rough, "user material finish", &mut extras,
                    )?;
                }
            }
            if let Some(spec) = ov.specular_intensity {
                if mat.schema.param_by_label("specMapIntMask").is_some() {
                    let s = spec.clamp(0.0, 2.0) as f64;
                    mat.set_value("specMapIntMask", &[s, s, s], "user material specular")?;
                }
            }
            if let Some(fres) = ov.fresnel {
                if mat.schema.param_by_label("fresnel").is_some() {
                    mat.set_value("fresnel", &[fres.clamp(0.0, 5.0) as f64], "user material fresnel")?;
                }
            }
            if let Some(bump) = ov.bumpiness {
                if mat.schema.param_by_label("bumpiness").is_some() {
                    mat.set_value("bumpiness", &[bump.clamp(0.0, 3.0) as f64], "user material bumpiness")?;
                }
            }
            if let Some(dirt) = ov.dirt_intensity {
                let d = dirt.clamp(0.0, 2.0) as f64;
                if mat.schema.param_by_label("maxdirtintensity").is_some() {
                    mat.set_value("maxdirtintensity", &[d], "user material dirt")?;
                }
                if mat.schema.param_by_label("maxmudintensity").is_some() {
                    mat.set_value("maxmudintensity", &[d], "user material mud")?;
                }
            }
            plan.approximations.push("Applied user material override".into());
        }
        for t in mat.textures.iter_mut().flatten() {
            let key_none = t.get("key64").map(|v| v.is_none()).unwrap_or(true);
            let src = match t.get("source_texture") {
                Some(Value::Str(s)) if !s.is_empty() => Some(s.clone()),
                _ => None,
            };
            if let (true, Some(s)) = (key_none, src) {
                t.set("key64", Value::Int(name_hash(&s) as i128));
                t.set(
                    "source",
                    "V texture; key = RPF9 name hash (texture must be registered in the TTDB)",
                );
            }
        }
        for note in &plan.approximations {
            report.add(
                "approximation",
                "materials",
                format!("shader {}: {note}", plan.v_shader),
            );
        }
        for action in &plan.actions {
            if action.action != "native" {
                continue;
            }
            if let Some(name) = action.source_value.as_str().filter(|n| {
                assets.is_some_and(|map| map.contains_key(&n.to_lowercase()))
            }) {
                report.add("approximation", "materials", format!(
                    "source shader {here} {} {}: supplied texture '{name}' replaced by native template",
                    plan.v_shader, action.source
                ));
            }
        }
        for u in &plan.unsupported {
            report.add(
                "unsupported",
                "materials",
                format!("shader {}: {u}", plan.v_shader),
            );
        }
        extras.set("v_shader", plan.v_shader.as_str());
        if let Some(source) = d5.shaders.get(index) {
            lamp_lenses::record_lamp_inputs(source, &mat, o.available_textures.as_ref(), &mut extras)?;
            if source.extras.get(DOOR_LIGHT).is_some() && extras.get("supplied_lamp_atlas").is_some() {
                // The transparent layer attenuates the light through the source mask.
                let gain = crate::convert::glowing::strength(source);
                mat.set_value("emissivemultiplier", &[(gain * 8.).min(30.)], "door backlight")?;
                extras.set(DOOR_LIGHT, true);
            }
            if source.extras.get(crate::convert::ground::PUDDLE_LIGHT).is_some()
                && extras.get("supplied_lamp_atlas").is_some() {
                mat.set_value("emissivemultiplier", &[30.], "door puddle light")?;
            }
            if plan.target.as_deref() == Some("standard_vehicle_emissive_layer")
                && plan.v_shader == "vehicle_lightsemissive"
                && mat.draw_bucket == 3
            {
                let gain = crate::convert::glowing::strength(source);
                let boosted = (gain * 8.).clamp(20., 30.);
                mat.set_value("emissivemultiplier", &[boosted], "unattached emissive sign")?;
            }
            if let Some(scale) = source.extras.get("emissive_scale").and_then(Value::as_f64) {
                extras.set("emissive_scale", scale);
                if let Ok(cur) = mat.value("emissivemultiplier") {
                    let scaled = (f64::from(cur[0]) * scale).max(0.0);
                    mat.set_value("emissivemultiplier", &[scaled], "user light intensity override")?;
                }
            }
        }
        extras.set("source_material", crate::materials::audit::source(index, rec, &names, &plan, assets));
        if white_modulation.contains(&here) || full_livery_applied || custom || o.matte_trim.contains(&index) {
            extras.set("finish_override", true);
        }
        let diffuse = plan.actions.iter().find(|a| a.source.eq_ignore_ascii_case("DiffuseTex"))
            .and_then(|a| a.source_value.as_str());
        let shared_window = assets.is_some_and(|map| {
            mapping::shared_window_glass(&plan.v_shader, diffuse, |n| map.contains_key(n))
        });
        if plan.v_shader == "vehicle_vehglass" && shared_window
            && !plan.actions.iter().any(|a| a.source.eq_ignore_ascii_case("DiffuseColorTint"))
        {
            extras.set("missing_generic_glass", true);
        }
        // Keep the original shader identity for pane physics and lamp detection.
        // A shared window mapped from another shader still needs the same glass picture.
        if plan.v_shader.starts_with("vehicle_vehglass")
            || (shared_window && mat.schema.name.as_deref() == Some("standard_vehicle_glass"))
        {
            let name = diffuse.unwrap_or(crate::textures::glass_picture::NO_PICTURE);
            match assets.and_then(|map| map.get(&name.to_ascii_lowercase())) {
                Some(shipped) if super::lens_glass::is_solid(shipped) => extras.set(SOLID_PICTURE, true),
                Some(_) => {}
                None => extras.set(crate::textures::glass_picture::MISSING_PICTURE, name),
            }
        }
        let chrome_base = plan.v_shader == "vehicle_mesh" && plan.actions.iter().any(|a| {
            a.action == "native" && a.source.eq_ignore_ascii_case("DiffuseTex") && a.source_value.as_str()
                .is_some_and(|n| n.eq_ignore_ascii_case("vehicle_generic_chrome_colour"))
        });
        // The split makes its own material, so the shader chosen for the swatch does not matter.
        if !custom && !tinted && !o.matte_trim.contains(&index)
            && d5.shaders.get(index).zip(assets).is_some_and(|(s, textures)| {
                crate::materials::mirror_glass::candidate(s, textures)
            })
        {
            mirror_candidates.insert(here);
        }
        if two_lyr && (chrome || chrome_base) {
            mapping::_panel_defaults(&mut mat)?;
            extras.set("explicit_chrome", true);
            let mut finish = Dict::new();
            finish.set("method", "native chrome preset");
            finish.set("preset", 11);
            extras.set("finish", Value::Dict(finish));
            let reason = if chrome { "reflective trim" } else { "shared chrome swatch" };
            report.add("approximation", "materials", format!("shader {here}: {reason} mapped to preset 11"));
        }
        if let Some(id) = panel.and_then(|p| p.id) {
            if let Some(Value::Dict(mut finish)) = extras.get("finish").cloned() {
                finish.set("paint_id", id as i64);
                extras.set("finish", Value::Dict(finish));
            }
        }
        shaders.push(Shader {
            name: mat.schema.name.clone(),
            name_hash: mat.schema.hash,
            draw_bucket: mat.draw_bucket,
            material: Some(Box::new(mat)),
            extras,
            ..Default::default()
        });
    }
    let artwork = match (&o.finish_namespace, assets) {
        (Some(namespace), Some(map)) => wrap::artwork(
            &mut shaders, map, finishes, namespace, reg, &mut white_modulation,
        )?,
        _ => HashMap::new(),
    };
    // ---- geometry
    let all: Vec<usize> = (0..d5.lods.len()).collect();
    let sel: Vec<usize> = o.lods.clone().unwrap_or(all);
    let lab = ["high", "med", "low", "vlow"];
    if o.lods.is_some() {
        for &k in &sel {
            if k >= d5.lods.len() || d5.lods[k].is_none() {
                return Err(format!(
                    "GTA V LOD {k} is not present in {}",
                    src_name.unwrap_or("None")
                ));
            }
        }
        report.add(
            "info",
            SUB,
            format!(
                "LOD slots: {}",
                sel.iter()
                    .enumerate()
                    .map(|(i, &k)| format!("VI slot {i} <- GTA V {} (LOD {k})", lab[k]))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
        let unused: Vec<usize> = (0..d5.lods.len())
            .filter(|&k| d5.lods[k].is_some() && !sel.contains(&k))
            .collect();
        if !unused.is_empty() {
            report.add(
                "info",
                SUB,
                format!(
                    "GTA V LOD(s) {} not placed in this resource (assigned to another GTA VI detail-level resource or \
                     unmapped; see the level plan)",
                    unused.iter().map(|&k| lab[k]).collect::<Vec<_>>().join(", ")
                ),
            );
        }
    }
    let mut lens_variants: Variants = vec![];
    let shared_lights = crate::convert::lamps::shared_lights(d5);
    let lights: Vec<_> = shared_lights.iter().map(|&(lamp, light)| (remap[lamp], remap[light])).collect();
    let strengths = d5.shaders.iter().map(crate::convert::glowing::strength).collect();
    let mut emitters = lamp_lenses::RearEmitters::new(o.texture_assets.as_ref(), shared_lights, strengths);
    emitters.headlights = o.beams != Beams::None;
    let mut lamp_emitter_variants: Vec<((i64, Option<i64>), i64)> = Vec::new();
    let mut unclaimed_lens_variants: HashMap<i64, i64> = HashMap::new();
    let cabin = match o.cabin_light {
        Some(crate::skeleton::derive::CabinLight::Emitter(p)) => bones.iter()
            .position(|b| b.name.eq_ignore_ascii_case("interiorlight"))
            .map(|i| (p, i as i64)),
        _ => None,
    };
    let mut cabin_variants = std::collections::HashMap::new();
    let mut emergency_variant = None;
    let low = |b: &crate::ir::Bone| b.name.to_lowercase();
    let stream_bones: Vec<i64> = bones
        .iter()
        .enumerate()
        .filter(|(_, b)| {
            let n = low(b);
            ["bumper_", "door_", "taillight_", "brakelight_", "hub_", "caliper_"]
                .iter()
                .any(|p| n.starts_with(p))
                || n.starts_with("wiper_")
                || lamp_lenses::is_lamp_joint(&n)
                || crate::convert::emergency::light_type(&n).is_some()
                || n == "steeringwheel"
                || n == "bonnet"
                || n == "boot"
        })
        .map(|(i, _)| i as i64)
        .collect();
    let controls = ["aileron", "flap", "elevator", "rudder"];
    let mut isolate: Vec<i64> = vec![];
    if bones
        .iter()
        .any(|b| controls.iter().any(|c| low(b).starts_with(c)))
    {
        let pre = [
            "aileron",
            "flap",
            "elevator",
            "rudder",
            "door_",
            "gear_door",
            "cargodoor",
            "boot",
        ];
        isolate = bones
            .iter()
            .enumerate()
            .filter(|(_, b)| pre.iter().any(|c| low(b).starts_with(c)))
            .map(|(i, _)| i as i64)
            .collect();
    }
    // A meshlet shared by a moving pane or bonnet and fixed trim cannot
    // be culled independently when the panel moves or the glass breaks.
    for (i, bone) in bones.iter().enumerate() {
        if low(bone).starts_with("caliper_") || matches!(low(bone).as_str(), "bonnet" | "steeringwheel" | "hub_lf" | "hub_rf"
            | "window_lf" | "window_rf" | "window_lr" | "window_rr"
            | "windscreen" | "windscreen_r") || (o.recover_physics &&
            (low(bone) == "boot" || low(bone).starts_with("window_quarter_"))) {
            isolate.push(i as i64);
        }
    }
    let v5_bones = &skel.source_bones;
    let glass = lamp_lenses::GlassUse::selected(d5, &sel, &shaders, v5_bones);
    let mut rear_lenses = if glass.rear && o.derived_bones == "native" {
        let glass = super::lens_glass::LensGlass::new(assets, o.finish_namespace.as_deref());
        lamp_lenses::RearLenses::new(d5, v5_bones, bones, glass)
    } else {
        Default::default()
    };
    let windows = if glass.windows {
        super::window_glass::WindowGlass::new(d5, v5_bones)?
    } else {
        Default::default()
    };
    let mut front_lenses = if glass.front && o.derived_bones == "native" {
        super::front_lenses::FrontLenses::new(d5, v5_bones, assets, &windows,
            o.finish_namespace.as_deref(), |piece, bone| rear_lenses.covers(piece, v5_bones, bone))?
    } else {
        Default::default()
    };
    let sources = d5.lods.iter().flatten().flat_map(|l| &l.models).flat_map(|m| &m.geometries);
    emitters.measure(sources, v5_bones, &shaders, reg)?;
    let mut lods: Vec<Option<Lod>> = vec![];
    for (out_slot, &li5) in sel.iter().enumerate() {
        let Some(l) = &d5.lods[li5] else {
            lods.push(None);
            continue;
        };
        let distance = o.lod_distances.as_ref()
            .and_then(|distances| distances.get(out_slot))
            .copied()
            .unwrap_or(l.distance);
        // A fallback slot uses exactly the same converted geometry and shaders.
        // Give it its own LOD so the writer emits its mask and streaming entries.
        if let Some(previous) = sel[..out_slot].iter().position(|&source| source == li5) {
            let mut repeated = lods[previous].clone().unwrap();
            repeated.distance = distance;
            lods.push(Some(repeated));
            continue;
        }
        let mut models = vec![];
        for m in &l.models {
            let mut geos = vec![];
            let mut panels: Vec<Geometry> = m.geometries.clone();
            let skinned = m.skinned || bind_rigid_steering(m.bone_index, &mut panels, bones, remap)?;
            panels.extend(door_returns(&m.geometries, d5, report)?);
            panels.extend(dash_backs(&m.geometries, d5, report)?);
            let lenses = SplitLenses::new(&panels, v5_bones, &shaders)?;
            let mut gi = 0usize;
            for (source_geometry, mut g0) in panels.into_iter().enumerate() {
                let body_atlas = shaders[g0.shader_index as usize].extras.get("body_atlas").is_some();
                if body_atlas {
                    let count = rigid_body_seams(&mut g0, v5_bones);
                    if count > 0 {
                        report.add("approximation", SUB, format!(
                            "Bound {count} half-weight body seams to their dominant body joint"
                        ));
                    }
                }
                let count = rigid_soft_top(&mut g0, v5_bones);
                if count > 0 {
                    report.add("approximation", SUB, format!("Bound {count} soft top vertices to their strongest joint"));
                }
                for (pre1, g1) in staged(report, |r| {
                    lenses.apply(g0, v5_bones, &mut shaders, reg, &mut lens_variants, r)
                })? {
                    report.items.extend(pre1);
                    for (pre2, g2) in staged(report, |r| {
                        emitters.split(
                            g1,
                            v5_bones,
                            &mut shaders,
                            reg,
                            r,
                        )
                    })? {
                        report.items.extend(pre2);
                        for (pre3, mut g3) in staged(report, |r| {
                            let si = g2.shader_index;
                            if mirror_candidates.contains(&si) {
                                if let Some((rest, mut pair)) = crate::materials::mirror_glass::split_pair(&g2) {
                                    if let std::collections::hash_map::Entry::Vacant(e) = mirror_variants.entry(si) {
                                        let mut sh = shaders[si as usize].clone();
                                        let name = if o.lowest_detail { "standard_vehicle_2lyr_lod" } else { "standard_vehicle_2lyr" };
                                        let mut mat = reg.instantiate(name, Some(0))?;
                                        mapping::_panel_defaults(&mut mat)?;
                                        sh.name = mat.schema.name.clone();
                                        sh.name_hash = mat.schema.hash;
                                        sh.draw_bucket = mat.draw_bucket;
                                        sh.material = Some(Box::new(mat));
                                        let mut finish = Dict::new();
                                        finish.set("method", "native side mirror preset");
                                        finish.set("preset", 34);
                                        sh.extras.set("finish", Value::Dict(finish));
                                        sh.extras.set("mirror_glass", true);
                                        e.insert(shaders.len() as i64);
                                        shaders.push(sh);
                                        r.add("approximation", "materials", format!(
                                            "shader {si}: paired side mirror faces mapped to preset 34"
                                        ));
                                    }
                                    pair.shader_index = mirror_variants[&si];
                                    return Ok(rest.into_iter().chain([pair]).collect());
                                }
                            }
                            split_emblem(
                                g2,
                                d5,
                                &chrome_candidates,
                                &mut chrome_variants,
                                &mut shaders,
                                reg,
                                r,
                            )
                        })? {
                            report.items.extend(pre3);
                            // Stock cars bind the reflector to interiorlight, the transparent
                            // cover to its glass child. Only rebind the identified emitter.
                            let mount = cabin.and_then(|(p, target)| {
                                let q = crate::skeleton::derive::cabin_emitter(d5, &g3)?;
                                (0..3).all(|k| (q[k]-p[k]).abs() < 0.005).then_some(target)
                            });
                            if g3.extras.get("emergency_reflector").is_some() {
                                let si = match emergency_variant {
                                    Some(index) => index,
                                    None => {
                                        let index = shaders.len() as i64;
                                        shaders.push(lamp_lenses::emergency_lamp(reg)?);
                                        emergency_variant = Some(index);
                                        index
                                    }
                                };
                                g3.shader_index = si;
                                let roof = g3.bone_palette.as_deref().and_then(|p| p.first())
                                    .and_then(|&b| v5_bones.get(b as usize))
                                    .is_some_and(|b| b.name.starts_with("roof_siren"));
                                super::lamp_reflector::siren_pattern(&mut g3, roof);
                            } else if mount.is_some() {
                                let si = g3.shader_index;
                                if let std::collections::hash_map::Entry::Vacant(e) = cabin_variants.entry(si) {
                                    let variant = lamp_lenses::reflector(&shaders[si as usize], reg)?;
                                    e.insert(shaders.len() as i64);
                                    shaders.push(variant);
                                }
                                g3.shader_index = cabin_variants[&si];
                                g3.vertices.colors.clear();
                                report.add("info", SUB, "Bound ceiling reflector to interiorlight");
                            } else if o.motorcycle
                                && shaders[g3.shader_index as usize].draw_bucket != 0
                                && (shaders[g3.shader_index as usize].extras.get("supplied_lamp_atlas").is_some()
                                    || (shaders[g3.shader_index as usize].name.as_deref()
                                        == Some("standard_vehicle_emissive_layer")
                                        && shaders[g3.shader_index as usize]
                                            .extras
                                            .get("v_shader")
                                            .and_then(Value::as_str)
                                            == Some("vehicle_lightsemissive")))
                            {
                                let si = g3.shader_index;
                                let supplied = shaders[si as usize].extras.get("supplied_lamp_atlas").is_some();
                                let mult = if supplied {
                                    let tex = shaders[si as usize]
                                        .material
                                        .as_deref()
                                        .and_then(|m| lamp_lenses::source_texture(m.texture("DiffuseTex").ok().flatten()));
                                    let faces = lamp_lenses::tris(&g3.indices);
                                    let uv = g3.vertices.uvs.first().and_then(Option::as_ref);
                                    emitters.strength(uv, &faces, tex).map(|peak| {
                                        let v = peak as f64 / 255.0;
                                        let linear = if v <= 0.04045 {
                                            v / 12.92
                                        } else {
                                            ((v + 0.055) / 1.055).powf(2.4)
                                        };
                                        let target_output = lamp_lenses::TAIL_OUTPUT * 15.0;
                                        (target_output / linear.max(1e-3)).round() as i64
                                    })
                                } else {
                                    Some(15)
                                };
                                let key = (si, mult);
                                let vi = match lamp_emitter_variants.iter().find(|(k, _)| *k == key) {
                                    Some(&(_, v)) => v,
                                    None => {
                                        let mut variant = lamp_lenses::textured_rear_material(&shaders[si as usize], None)?;
                                        if let Some(m) = mult {
                                            if let Some(mat) = variant.material.as_deref_mut() {
                                                mat.set_value("emissivemultiplier", &[m as f64], "strength of a dark lamp texture")?;
                                            }
                                        }
                                        let v = shaders.len() as i64;
                                        lamp_emitter_variants.push((key, v));
                                        shaders.push(variant);
                                        v
                                    }
                                };
                                g3.shader_index = vi;
                                g3.vertices.colors.clear();
                                if let Some(mat) = shaders[vi as usize].material.as_deref() {
                                    lamp_lenses::repair_shared_atlas_uv(&mut g3.vertices, mat)?;
                                }
                                report.add(
                                    "approximation",
                                    "materials",
                                    format!("Promoted vehicle_lightsemissive shader {si} to bucket 0 native lamp emitter"),
                                );
                            }
                            let mut parts = vec![];
                            for (part, glass) in rear_lenses.bind(g3, v5_bones, &mut shaders, reg, report)? {
                                if glass.is_some() {
                                    parts.push((part, glass));
                                } else {
                                    let front = front_lenses.bind(part, v5_bones, &windows, &mut shaders, reg, report)?;
                                    for mut fp in front {
                                        let fsi = fp.shader_index;
                                        let is_unclaimed_lamp_cover = shaders[fsi as usize].name.as_deref() == Some("standard_vehicle_glass")
                                            && shaders[fsi as usize].extras.get("v_shader").and_then(Value::as_str) == Some("vehicle_vehglass")
                                            && reg.contains("standard_vehicle_alpha")
                                            && shaders[fsi as usize]
                                                .material
                                                .as_deref()
                                                .and_then(|m| lamp_lenses::source_texture(m.texture("DiffuseTex").ok().flatten()))
                                                .is_some()
                                            && fp.bone_palette.as_deref().unwrap_or(&[]).iter().all(|&b| {
                                                v5_bones
                                                    .get(b as usize)
                                                    .is_some_and(|bn| !super::lens_glass::is_window(&bn.name))
                                            })
                                            && fp.vertices.colors.first().and_then(|c| c.as_ref()).is_some_and(|c| {
                                                c.dtype == DType::U8
                                                    && c.shape.get(1) == Some(&4)
                                                    && c.data.chunks_exact(4).any(|px| px[3] == 0)
                                            });
                                        if is_unclaimed_lamp_cover {
                                            let lsi = match unclaimed_lens_variants.get(&fsi) {
                                                Some(&v) => v,
                                                None => {
                                                    let lens = lamp_lenses::lens_material(&shaders[fsi as usize], reg, true)?;
                                                    let v = shaders.len() as i64;
                                                    unclaimed_lens_variants.insert(fsi, v);
                                                    shaders.push(lens);
                                                    v
                                                }
                                            };
                                            fp.shader_index = lsi;
                                            let n = fp.vertices.count();
                                            fp.vertices.colors = [
                                                [63u8, 255, 255, 255],
                                                [2, 0, 0, 0],
                                                [32, 128, 128, 0],
                                            ]
                                            .iter()
                                            .map(|c| Some(NdArray::from_u8(vec![n, 4], &c.repeat(n))))
                                            .collect();
                                        }
                                        parts.push((fp, None));
                                    }
                                }
                            }
                            if !artwork.is_empty() {
                                let overlays: Vec<_> = parts.iter().filter_map(|(part, _)| {
                                    let decal = artwork.get(&part.shader_index)?.geometry(part)?;
                                    Some((decal, None))
                                }).collect();
                                parts.extend(overlays);
                            }
                            for (mut part, glass) in parts {
                                if let Some(layout) = &o.native_livery {
                                    if shaders.get(part.shader_index as usize)
                                        .is_some_and(|s| s.extras.get("native_livery").is_some()) {
                                        layout.apply(&mut part, v5_bones);
                                    }
                                }
                                for mut ng in geometry_body(
                                    part,
                                    gi,
                                    (&windows, v5_bones),
                                    &shaders,
                                    &primary_panels,
                                    &livery_uv,
                                    &white_modulation,
                                    &chrome_variants,
                                    remap,
                                    &lights,
                                    glass.or(mount),
                                    nb,
                                    &stream_bones,
                                    &isolate,
                                    o.preserve_skin && skinned,
                                    o.available_textures.as_ref(),
                                    report,
                                )? {
                                    ng.extras.set("source_geometry", source_geometry as i64);
                                    geos.push(ng);
                                    gi += 1;
                                }
                            }
                        }
                    }
                }
            }
            // Do this before physics_stage resolves the final glass indices.
            if o.group_draw_buckets {
                group_draw_buckets(&mut geos, &shaders);
            }
            let mut g6 = Dict::new();
            g6.set("palette_count", nb);
            g6.set("skin_flag", if skinned { 0x39i64 } else { 0x31 });
            let mut extras = Dict::new();
            extras.set("gta6", Value::Dict(g6));
            models.push(Model {
                geometries: geos,
                bone_index: 0,
                skinned,
                render_mask: if m.render_mask != 0 {
                    m.render_mask
                } else {
                    0xFF
                },
                extras,
            });
        }
        if !o.lowest_detail && v5_bones.iter().any(|b| b.name == "wiper_arm_lf_mover" && b.extras.get("derived").is_some()) {
            super::wipers::add_mask(d5, l, &mut models, &mut shaders, skel, reg, report)?;
        }
        lods.push(Some(Lod {
            models,
            distance,
            render_bucket_mask: 0,
        }));
    }
    finishes.extend(rear_lenses.into_textures());
    for made in front_lenses.into_textures() {
        // Both can need the same colour.
        if !finishes.iter().any(|t| t.key64 == made.key64) {
            finishes.push(made);
        }
    }
    Ok((shaders, lods, sel))
}

// Observed native order: opaque first, then descending nonzero buckets.
// Preserve order within a pass, including the original source_geometry IDs.
fn group_draw_buckets(geos: &mut [Geometry], shaders: &[Shader]) {
    geos.sort_by_key(|g| {
        let b = shaders[g.shader_index as usize].draw_bucket;
        (b != 0, std::cmp::Reverse(b))
    });
}

#[test]
fn grouping_keeps_equal_bucket_order() {
    let shaders = [3, 1, 0, 2, 3, 0].map(|draw_bucket| Shader { draw_bucket, ..Default::default() });
    let mut geos = [0, 1, 2, 3, 4, 5].map(|shader_index| Geometry { shader_index, ..Default::default() });
    group_draw_buckets(&mut geos, &shaders);
    assert_eq!(geos.map(|g| g.shader_index), [2, 5, 0, 4, 3, 1]);
}

#[allow(clippy::too_many_arguments)]
fn geometry_body(
    g: Geometry,
    gi: usize,
    (windows, bones): (&super::window_glass::WindowGlass, &[crate::ir::Bone]),
    shaders: &[Shader],
    primary_panels: &HashSet<i64>,
    livery_uv: &HashSet<i64>,
    white_modulation: &HashSet<i64>,
    chrome_variants: &[(i64, i64)],
    remap: &[i64],
    lights: &[(i64, i64)],
    mount: Option<i64>,
    nb: i64,
    stream_bones: &[i64],
    isolate: &[i64],
    preserve: bool,
    available: Option<&HashSet<String>>,
    report: &mut ConversionReport,
) -> Result<Vec<Geometry>, String> {
    let mut g = g;
    let where_ = format!("geometry {gi}");
    let si = g.shader_index;
    let sh_hash = if (si as usize) < shaders.len() {
        Some(shaders[si as usize].name_hash as u32)
    } else {
        None
    };
    if let Some(h) = sh_hash {
        let wrap = shaders[si as usize].extras.get("exterior_wrap").is_some();
        if wrap {
            wrap_vertices(&mut g.vertices);
        } else if livery_uv.contains(&si) && crate::convert::geometry::use_livery_uv(&mut g.vertices) {
            report.add("approximation", "geometry", format!("{where_}: mapped livery UV1 to diffuse UV0"));
        }
        repair_surface(&mut g, report, &where_);
        if shaders[si as usize].name.as_deref() == Some("standard_vehicle_glass") {
            let solid = shaders[si as usize].extras.get(SOLID_PICTURE).is_some();
            let count = windows.apply(&mut g, bones, solid);
            if count > 0 {
                report.add("approximation", "materials", format!("{where_}: made {count} glass vertices visible"));
            }
        }
        if shaders[si as usize].extras.get("mirror_glass").is_some() {
            let count = g.vertices.count();
            g.vertices.colors = vec![Some(NdArray::from_u8(
                vec![count, 4], &[0u8, 0, 0, 34].repeat(count),
            ))];
        } else if primary_panels.contains(&si) && !wrap {
            g.vertices = primary_panel_colors(&g.vertices);
        } else if shaders[si as usize].extras.get("explicit_chrome").is_some() {
            let count = g.vertices.count();
            g.vertices.colors = vec![Some(NdArray::from_u8(
                vec![count, 4], &[216u8, 0, 0, 11].repeat(count),
            ))];
        } else if shaders[si as usize].extras.get("source_shading").is_some() {
            g.vertices.colors = trim_shading(&g.vertices);
        } else if white_modulation.contains(&si) {
            g.vertices.colors = vec![];
        }
        g.vertices = fill_missing(&g.vertices, &g.indices, h, report, &where_, None);
        if shaders[si as usize].name.as_deref() == Some("standard_vehicle_emissive_layer") {
            // Both maps use the source picture. UV1 in V is for dirt.
            if shaders[si as usize].extras.get(DOOR_LIGHT).is_some() {
                if let [Some(base), second, ..] = g.vertices.uvs.as_mut_slice() {
                    *second = Some(base.clone());
                }
            }
            if let Some(mat) = shaders[si as usize].material.as_deref() {
                if lamp_lenses::shared_atlas_uv_repair(&mut g.vertices, mat, |src| {
                    available.is_some_and(|a| a.contains(src))
                })? {
                    report.add(
                        "approximation",
                        "materials",
                        format!("{where_}: filled blank UV1 from shared emissive atlas"),
                    );
                }
            }
        }
    }
    let bmap: Option<Vec<i64>> = match &g.bone_palette {
        Some(p) if !p.is_empty() => Some(p.iter().map(|&b| mount.unwrap_or_else(|| remap[b as usize])).collect()),
        _ => None,
    };
    let need8 = sh_hash
        .map(|h| required_slots(h, None).unwrap_or_default().contains(&8))
        .unwrap_or(false);
    let mut streams: Vec<i64> = if bmap.is_none() {
        vec![]
    } else if preserve || chrome_variants.iter().any(|&(_, v)| v == si) {
        bmap.clone().unwrap_or_default()
    } else {
        stream_bones.to_vec()
    };
    let shines = lamp_lenses::shines_with_joint(shaders[si as usize].name.as_deref());
    let lights = if shines { lights } else { &[] };
    let mut encode = |g: &Geometry| {
        let t = translate_geometry(g, nb, report, &where_, bmap.as_deref(), need8, &streams, isolate, lights)?;
        // Pieces keep joints per vertex when the whole does, or trim lying on the panel could flicker.
        if t.enc.joint_stream() {
            streams.clone_from(&t.used_bones);
        }
        Ok(t)
    };
    let pieces = crate::geometry::encode::encode_in_pieces(g, &mut encode, |t| &t.enc)?;
    if pieces.len() > 1 {
        report.add("info", "geometry", format!("{where_}: written as {} pieces, one is too large", pieces.len()));
    }
    Ok(pieces.into_iter().map(|(g, t)| encoded_piece(g, t, shaders, remap, bmap.as_deref(), lights)).collect())
}

fn encoded_piece(
    g: Geometry,
    t: crate::convert::geometry::Translated,
    shaders: &[Shader],
    remap: &[i64],
    bmap: Option<&[i64]>,
    lights: &[(i64, i64)],
) -> Geometry {
    let si = g.shader_index;
    let pal: Vec<i64> = if bmap.is_some() {
        t.used_bones
    } else {
        let mut s: Vec<i64> = std::iter::once(0)
            .chain(g.bone_palette.iter().flatten().map(|&p| remap[p as usize]))
            .collect();
        s.sort();
        s.dedup();
        s
    };
    let mut extras = Dict::new();
    extras.set("metrics", Value::Dict(t.metrics));
    let lamps = lamp_lenses::glowing_faces(&g, &shaders[si as usize], bmap.unwrap_or_default(), lights);
    if !lamps.is_none() {
        extras.set(crate::convert::lamps::GLOW_FACES, lamps);
        let bones = bmap.unwrap_or_default().iter().map(|&b| Value::Int(b.into())).collect();
        extras.set(crate::convert::lamps::GLOW_BONES, Value::List(bones));
    }
    Geometry {
        vertices: g.vertices,
        indices: g.indices,
        shader_index: si,
        bone_palette: Some(pal),
        aabb_min: None,
        aabb_max: None,
        encoded: Some(Box::new(t.enc)),
        extras,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rigid_steering_model_keeps_its_local_space_and_source_index_until_palette_remap() {
        use crate::skeleton::{derive::m4_nd, la, vi_skeleton::local_affine_parts};

        let bind = local_affine_parts([-0.6, 0., 0., 0.8], [-0.3, 0.2, 0.5], [1.; 3]);
        let bones = [
            crate::ir::Bone::default(),
            crate::ir::Bone {
                name: "steeringwheel".into(),
                inverse_bind: Some(m4_nd(&la::inv4(&bind))),
                ..Default::default()
            },
        ];
        let remap = [0, 0, 1];
        let mut panels = [Geometry { shader_index: 4, ..Default::default() }];
        let v = &mut panels[0].vertices;
        v.positions = NdArray::from_f32(vec![1, 3], &[0.1, 0., 0.]);
        v.normals = Some(NdArray::from_f32(vec![1, 3], &[0., 1., 0.]));
        v.uvs.push(Some(NdArray::from_f32(vec![1, 2], &[0.25, 0.75])));
        assert!(!bind_rigid_steering(0, &mut panels, &bones, &remap).unwrap());
        assert!(bind_rigid_steering(2, &mut panels, &bones, &remap).unwrap());
        // A second pass over already weighted geometry must not bake the transform again.
        assert!(!bind_rigid_steering(2, &mut panels, &bones, &remap).unwrap());
        let g = &panels[0];
        assert_eq!(g.shader_index, 4);
        assert_eq!(g.bone_palette.as_deref(), Some(&[2i64][..]));
        assert_eq!(g.vertices.positions.to_f32(), [-0.2, 0.2, 0.5]);
        assert_eq!(g.vertices.normals.as_ref().unwrap().to_f32(), [0., 0.28, -0.96]);
        assert_eq!(g.vertices.uvs[0].as_ref().unwrap().to_f32(), [0.25, 0.75]);
        assert_eq!(g.vertices.blend_indices.as_ref().unwrap().get_int(0), 0);
        assert_eq!(g.vertices.blend_weights.as_ref().unwrap().get_int(0), 255);
    }

    fn record(name_hash: i64, offset: i64) -> ShaderRecord {
        ShaderRecord { name_hash, offset, ..Default::default() }
    }

    fn material(name_hash: i64, source: Option<(&str, i64)>) -> Shader {
        let mut shader = Shader { name_hash, ..Default::default() };
        if let Some((kind, index)) = source {
            shader.extras.set(kind, index);
        }
        shader
    }

    #[test]
    fn every_material_gets_the_record_it_was_made_from() {
        let body = [record(10, 1), record(11, 2)];
        let shells = [record(20, 3), record(21, 4)];
        // Glowing pieces and lenses are copied before a body kit is attached, lens colours and plates after that.
        let shaders = [
            material(10, None),
            material(11, None),
            material(99, Some(("workshop_glowing_source", 0))),
            material(11, Some(("workshop_lens_source", 1))),
            material(20, None),
            material(21, None),
            material(11, Some(("workshop_lens_source", 1))),
            material(20, Some(("workshop_plate_source", 4))),
        ];
        let mut records = body.to_vec();
        add_records(&mut records, &shells, &shaders, &HashMap::new()).unwrap();
        let found: Vec<_> = records.iter().map(|r| (r.name_hash, r.offset)).collect();
        assert_eq!(found, [(10, 1), (11, 2), (99, 1), (11, 2), (20, 3), (21, 4), (11, 2), (20, 3)]);
    }

    #[test]
    fn a_missing_or_spare_record_is_an_error() {
        let shaders = [material(10, None), material(20, None)];
        let add = |shells: &[ShaderRecord]| add_records(&mut vec![record(10, 1)], shells, &shaders, &HashMap::new());
        assert!(add(&[]).is_err());
        assert!(add(&[record(20, 2)]).is_ok());
        assert!(add(&[record(20, 2), record(21, 3)]).is_err());
    }
}
