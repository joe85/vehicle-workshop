//! Port of rageconv/gta5/fragment.py: GTA V fragment (.yft, fragType) reader -> ir::Fragment.
use super::bounds::read_bound;
use super::drawable::{
    read_drawable, read_vertex_decl, update_drawable_cache, vertex_decl_g9_spec,
    vertex_decl_legacy_spec, Ctx,
};
use super::reader::{
    check_count, m4, reshape, reshape_rows, row, tolist, Fields, RResult, Res, Spec,
};
use super::texture::{claim_pages_info, spec};
use crate::ir::{Bound, Drawable, Fragment, FragmentChild, FragmentGroup};
use crate::pyobj::ToValue;
use crate::value::{DType, Dict, NdArray, Value};
use std::sync::OnceLock;

spec!(
    frag_type_spec,
    "FragType",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("pages_info_ptr", "ptr"),
        ("unk_10", "u64"),
        ("unk_18", "u64"),
        ("bs_center", "v3"),
        ("bs_radius", "f32"),
        ("drawable_ptr", "ptr"),
        ("drawable_array_ptr", "ptr"),
        ("drawable_array_names_ptr", "ptr"),
        ("drawable_array_count", "u32"),
        ("drawable_array_flag", "i32"),
        ("unk_50", "u64"),
        ("name_ptr", "ptr"),
        ("cloths_ptr", "ptr"),
        ("cloths_count", "u16"),
        ("cloths_capacity", "u16"),
        ("unk_6C", "u32"),
        ("unk_70", "u64"),
        ("unk_78", "u64"),
        ("unk_80", "u64"),
        ("unk_88", "u64"),
        ("unk_90", "u64"),
        ("unk_98", "u64"),
        ("unk_A0", "u64"),
        ("bone_transforms_ptr", "ptr"),
        ("unk_B0", "i32"),
        ("unk_B4", "i32"),
        ("unk_B8", "i32"),
        ("unk_BC", "i32"),
        ("unk_C0", "i32"),
        ("unk_C4", "i32"),
        ("unk_C8", "i32"),
        ("unk_CC", "f32"),
        ("gravity_factor", "f32"),
        ("buoyancy_factor", "f32"),
        ("unk_D8", "u8"),
        ("glass_windows_count", "u8"),
        ("unk_DA", "u16"),
        ("unk_DC", "u32"),
        ("glass_windows_ptr", "ptr"),
        ("unk_E8", "u64"),
        ("physics_lod_group_ptr", "ptr"),
        ("drawable_cloth_ptr", "ptr"),
        ("unk_100", "u64"),
        ("unk_108", "u64"),
        ("light_attributes_ptr", "ptr"),
        ("light_attributes_count", "u16"),
        ("light_attributes_capacity", "u16"),
        ("unk_11C", "u32"),
        ("vehicle_glass_windows_ptr", "ptr"),
        ("unk_128", "u64"),
    ]
);
spec!(
    bone_transforms_spec,
    "FragBoneTransforms",
    [
        ("unk_00", "u64"),
        ("unk_08", "u64"),
        ("count1", "u8"),
        ("count2", "u8"),
        ("unk_12", "u16"),
        ("unk_14", "u32"),
        ("unk_18", "u64")
    ]
);
spec!(
    phys_lod_group_spec,
    "FragPhysicsLODGroup",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("unk_08", "u64"),
        ("lod1_ptr", "ptr"),
        ("lod2_ptr", "ptr"),
        ("lod3_ptr", "ptr"),
        ("unk_28", "u64")
    ]
);
spec!(
    phys_lod_spec,
    "FragPhysicsLOD",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("unk_08", "u64"),
        ("unk_10", "u32"),
        ("unk_14", "f32"),
        ("unk_18", "f32"),
        ("unk_1C", "f32"),
        ("articulated_body_type_ptr", "ptr"),
        ("children_unk_floats_ptr", "ptr"),
        ("position_offset", "v3"),
        ("unk_3C", "u32"),
        ("unk_40", "v3"),
        ("unk_4C", "u32"),
        ("unk_50", "v3"),
        ("unk_5C", "u32"),
        ("damping_linear_c", "v3"),
        ("unk_6C", "u32"),
        ("damping_linear_v", "v3"),
        ("unk_7C", "u32"),
        ("damping_linear_v2", "v3"),
        ("unk_8C", "u32"),
        ("damping_angular_c", "v3"),
        ("unk_9C", "u32"),
        ("damping_angular_v", "v3"),
        ("unk_AC", "u32"),
        ("damping_angular_v2", "v3"),
        ("unk_BC", "u32"),
        ("group_names_ptr", "ptr"),
        ("groups_ptr", "ptr"),
        ("children_ptr", "ptr"),
        ("archetype1_ptr", "ptr"),
        ("archetype2_ptr", "ptr"),
        ("bound_ptr", "ptr"),
        ("children_inertia_tensors_ptr", "ptr"),
        ("children_unk_vecs_ptr", "ptr"),
        ("frag_transforms_ptr", "ptr"),
        ("unknown_data1_ptr", "ptr"),
        ("unknown_data2_ptr", "ptr"),
        ("unknown_data1_count", "u8"),
        ("unknown_data2_count", "u8"),
        ("groups_count", "u8"),
        ("root_groups_count", "u8"),
        ("unk_11C", "u8"),
        ("children_count", "u8"),
        ("children_count2", "u8"),
        ("unk_11F", "u8"),
        ("unk_120", "u64"),
        ("unk_128", "u64"),
    ]
);
spec!(
    art_body_spec,
    "FragPhysArticulatedBodyType",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("unk_08", "u64"),
        ("item_indices", "u32[22]"),
        ("unk_68", "u32"),
        ("unk_6C", "f32"),
        ("unk_70", "u64"),
        ("joints_ptr", "ptr"),
        ("unknown_vectors_ptr", "ptr"),
        ("unknown_vectors_count", "u8"),
        ("joints_count", "u8"),
        ("item_flags", "bytes22"),
        ("unk_A0", "u64"),
        ("unk_A8", "u64"),
    ]
);
spec!(
    joint_base_spec,
    "FragPhysJointType",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("unk_08", "u64"),
        ("unk_10", "f32"),
        ("unk_14", "u8"),
        ("type", "u8"),
        ("frag_index1", "u8"),
        ("frag_index2", "u8"),
        ("unk_18", "u64")
    ]
);
spec!(
    phys_transforms_spec,
    "FragPhysTransforms",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("unk_08", "u64"),
        ("matrices_count", "u32"),
        ("unk_14", "u32"),
        ("unk_18", "u64")
    ]
);
spec!(
    archetype_spec,
    "FragPhysArchetype",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("unk_08", "u64"),
        ("unk_10", "u64"),
        ("name_ptr", "ptr"),
        ("bound_ptr", "ptr"),
        ("unk_28", "u32"),
        ("unk_2C", "u32"),
        ("unk_30", "u32"),
        ("unk_34", "u32"),
        ("unk_38", "u64"),
        ("mass", "f32"),
        ("mass_inv", "f32"),
        ("unk_48", "f32"),
        ("unk_4C", "f32"),
        ("unk_50", "f32"),
        ("unk_54", "f32"),
        ("unk_58", "u64"),
        ("inertia_tensor", "v3"),
        ("unk_6C", "u32"),
        ("inertia_tensor_inv", "v3"),
        ("unk_7C", "u32"),
        ("unk_80", "v3"),
        ("unk_8C", "u32"),
        ("unk_90", "v3"),
        ("unk_9C", "u32"),
        ("unk_A0", "v3"),
        ("unk_AC", "u32"),
        ("unk_B0", "v3"),
        ("unk_BC", "u32"),
        ("unk_C0", "v3"),
        ("unk_CC", "u32"),
        ("unk_D0", "v3"),
        ("unk_DC", "u32"),
    ]
);
pub fn child_spec() -> &'static Spec {
    static S: OnceLock<Spec> = OnceLock::new();
    S.get_or_init(|| {
        let mut f: Vec<(String, String)> = [
            ("vft", "u32"),
            ("unk_04", "u32"),
            ("pristine_mass", "f32"),
            ("damaged_mass", "f32"),
            ("group_index", "u16"),
            ("bone_tag", "u16"),
            ("unk_14", "u32"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        for o in (0x18..0xA0).step_by(8) {
            f.push((format!("unk_{o:02X}"), "u64".into()));
        }
        for n in ["drawable1_ptr", "drawable2_ptr", "evt_set_ptr"] {
            f.push((n.into(), "ptr".into()));
        }
        for o in (0xB8..0x100).step_by(8) {
            f.push((format!("unk_{o:02X}"), "u64".into()));
        }
        Spec::from_owned("FragPhysTypeChild", f)
    })
}
spec!(
    evt_set_spec,
    "FragPhysEvtSet",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("unk_08", "u64"),
        ("unk_10", "u64"),
        ("unk_18", "u64"),
        ("unk_20", "u64"),
        ("unk_28", "u64")
    ]
);
spec!(
    group_spec,
    "FragPhysTypeGroup",
    [
        ("unk_00", "f32"),
        ("unk_04", "f32"),
        ("unk_08", "f32"),
        ("unk_0C", "f32"),
        ("strength", "f32"),
        ("force_transmission_scale_up", "f32"),
        ("force_transmission_scale_down", "f32"),
        ("joint_stiffness", "f32"),
        ("min_soft_angle1", "f32"),
        ("max_soft_angle1", "f32"),
        ("max_soft_angle2", "f32"),
        ("max_soft_angle3", "f32"),
        ("rotation_speed", "f32"),
        ("rotation_strength", "f32"),
        ("restoring_strength", "f32"),
        ("restoring_max_torque", "f32"),
        ("latch_strength", "f32"),
        ("mass", "f32"),
        ("unk_48", "f32"),
        ("child_group_index", "u8"),
        ("parent_index", "u8"),
        ("child_index", "u8"),
        ("child_count", "u8"),
        ("child_group_count", "u8"),
        ("unk_51", "u8"),
        ("glass_window_index", "u8"),
        ("glass_flags", "u8"),
        ("min_damage_force", "f32"),
        ("damage_health", "f32"),
        ("unk_5C", "f32"),
        ("unk_60", "f32"),
        ("unk_64", "f32"),
        ("unk_68", "f32"),
        ("unk_6C", "f32"),
        ("unk_70", "f32"),
        ("unk_74", "f32"),
        ("unk_78", "f32"),
        ("unk_7C", "f32"),
        ("name", "bytes40"),
        ("unk_A8", "f32"),
        ("unk_AC", "f32"),
    ]
);
spec!(
    glass_window_head_spec,
    "FragGlassWindowHead",
    [
        ("projection_row1", "v3"),
        ("unk_0C", "u32"),
        ("projection_row2", "v3"),
        ("unk_1C", "u32"),
        ("projection_row3", "v3"),
        ("unk_2C", "u32"),
        ("unk_float13", "f32"),
        ("unk_float14", "f32"),
        ("unk_float15", "f32"),
        ("unk_float16", "f32")
    ]
);
spec!(
    glass_window_tail_spec,
    "FragGlassWindowTail",
    [
        ("thickness", "f32"),
        ("unk_ushort1", "u16"),
        ("flags", "u16"),
        ("unk_float18", "f32"),
        ("unk_float19", "f32"),
        ("tangent", "v3"),
        ("unk_uint4", "u32")
    ]
);

/// LIGHT_ATTR record fields: (name, dtype, count); packed sequentially (168 bytes).
const LIGHT_ATTR: [(&str, DType, usize); 48] = [
    ("unk_00", DType::U32, 1),
    ("unk_04", DType::U32, 1),
    ("position", DType::F32, 3),
    ("unk_14", DType::U32, 1),
    ("color", DType::U8, 3),
    ("flashiness", DType::U8, 1),
    ("intensity", DType::F32, 1),
    ("flags", DType::U32, 1),
    ("bone_id", DType::U16, 1),
    ("type", DType::U8, 1),
    ("group_id", DType::U8, 1),
    ("time_flags", DType::U32, 1),
    ("falloff", DType::F32, 1),
    ("falloff_exponent", DType::F32, 1),
    ("culling_plane_normal", DType::F32, 3),
    ("culling_plane_offset", DType::F32, 1),
    ("shadow_blur", DType::U8, 1),
    ("unk_45", DType::U8, 1),
    ("unk_46", DType::U16, 1),
    ("unk_48", DType::U32, 1),
    ("volume_intensity", DType::F32, 1),
    ("volume_size_scale", DType::F32, 1),
    ("volume_outer_color", DType::U8, 3),
    ("light_hash", DType::U8, 1),
    ("volume_outer_intensity", DType::F32, 1),
    ("corona_size", DType::F32, 1),
    ("volume_outer_exponent", DType::F32, 1),
    ("light_fade_distance", DType::U8, 1),
    ("shadow_fade_distance", DType::U8, 1),
    ("specular_fade_distance", DType::U8, 1),
    ("volumetric_fade_distance", DType::U8, 1),
    ("shadow_near_clip", DType::F32, 1),
    ("corona_intensity", DType::F32, 1),
    ("corona_z_bias", DType::F32, 1),
    ("direction", DType::F32, 3),
    ("tangent", DType::F32, 3),
    ("cone_inner_angle", DType::F32, 1),
    ("cone_outer_angle", DType::F32, 1),
    ("extent", DType::F32, 3),
    ("projected_texture_hash", DType::U32, 1),
    ("unk_A4", DType::U32, 1),
    // padding entries never used (array length fixed)
    ("", DType::U8, 0),
    ("", DType::U8, 0),
    ("", DType::U8, 0),
    ("", DType::U8, 0),
    ("", DType::U8, 0),
    ("", DType::U8, 0),
    ("", DType::U8, 0),
];
pub const LIGHT_ATTR_SIZE: usize = 168;

fn scalar_at(b: &[u8], dt: DType) -> Value {
    match dt {
        DType::U8 => Value::Int(b[0] as i128),
        DType::U16 => Value::Int(u16::from_le_bytes([b[0], b[1]]) as i128),
        DType::U32 => Value::Int(u32::from_le_bytes(b[..4].try_into().unwrap()) as i128),
        DType::F32 => Value::Float(f32::from_le_bytes(b[..4].try_into().unwrap()) as f64),
        _ => unreachable!(),
    }
}

/// `_struct_to_dict(LIGHT_ATTR record)`.
fn light_to_dict(rec: &[u8]) -> Dict {
    let mut d = Dict::new();
    let mut off = 0;
    for (name, dt, n) in LIGHT_ATTR.iter() {
        if name.is_empty() {
            continue;
        }
        let s = dt.size();
        let v = if *n == 1 {
            scalar_at(&rec[off..], *dt)
        } else {
            Value::List(
                (0..*n)
                    .map(|i| scalar_at(&rec[off + i * s..], *dt))
                    .collect(),
            )
        };
        d.set(*name, v);
        off += s * n;
    }
    debug_assert_eq!(off, LIGHT_ATTR_SIZE);
    d
}

fn fixed_str(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    // decode("ascii", "replace"): non-ASCII bytes become U+FFFD
    b[..end]
        .iter()
        .map(|&c| if c < 0x80 { c as char } else { '\u{FFFD}' })
        .collect()
}

pub fn read_glass_window(ctx: &mut Ctx, ptr: u64) -> RResult<Dict> {
    let h = ctx.res.fields(ptr, glass_window_head_spec(), None)?;
    let dsz = if ctx.gen9 {
        vertex_decl_g9_spec().size
    } else {
        vertex_decl_legacy_spec().size
    };
    let hs = glass_window_head_spec().size;
    let decl = read_vertex_decl(ctx, ptr + hs as u64)?;
    let t = ctx
        .res
        .fields(ptr + (hs + dsz) as u64, glass_window_tail_spec(), None)?;
    let mut d = Dict::new();
    d.set("head", Value::Dict(h));
    d.set("vertex_decl", Value::Dict(decl));
    d.set("tail", Value::Dict(t));
    d.set("size", hs + dsz + glass_window_tail_spec().size);
    Ok(d)
}

fn get(raw: &[u8], p: i128) -> RResult<i128> {
    if p < 0 || p as usize >= raw.len() {
        return Err("index out of range".into());
    }
    Ok(raw[p as usize] as i128)
}

/// Python slice `raw[a:b]` (clamped).
fn pslice(raw: &[u8], a: i128, b: i128) -> Vec<u8> {
    let n = raw.len() as i128;
    let a = a.clamp(0, n) as usize;
    let b = b.clamp(0, n) as usize;
    if b <= a {
        vec![]
    } else {
        raw[a..b].to_vec()
    }
}

pub fn read_vehicle_glass_windows(res: &mut Res, ptr: u64) -> RResult<Dict> {
    let hdr = res.bytes_at(ptr, 12, None)?;
    let magic = hdr[0..4].to_vec();
    let hdr_len = u16::from_le_bytes([hdr[4], hdr[5]]);
    let count = u16::from_le_bytes([hdr[6], hdr[7]]) as usize;
    let total = u32::from_le_bytes(hdr[8..12].try_into().unwrap()) as usize;
    let raw = res.bytes_at(ptr, total, Some("FragVehicleGlassWindows"))?;
    let ncnt = count + (count & 1);
    if 12 + 8 * ncnt > raw.len() {
        return Err("buffer is smaller than requested size".into());
    }
    let u32_at = |o: usize| u32::from_le_bytes(raw[o..o + 4].try_into().unwrap());
    let u16_at = |o: usize| u16::from_le_bytes(raw[o..o + 2].try_into().unwrap());
    let f32_at = |o: usize| f32::from_le_bytes(raw[o..o + 4].try_into().unwrap()) as f64;
    let offs: Vec<Value> = (0..ncnt)
        .map(|i| {
            Value::List(vec![
                Value::Int(u32_at(12 + 8 * i) as i128),
                Value::Int(u32_at(16 + 8 * i) as i128),
            ])
        })
        .collect();
    let mut pos: i128 = (12 + 8 * ncnt + 4) as i128;
    let mut windows = vec![];
    for _ in 0..count {
        let mut w = Dict::new();
        w.set("offset_in_block", pos);
        let ps = pos as usize;
        if ps + 112 > raw.len() {
            return Err("buffer is smaller than requested size".into());
        }
        w.set(
            "projection",
            Value::List((0..16).map(|i| Value::Float(f32_at(ps + 4 * i))).collect()),
        );
        let v = ps + 64;
        w.set("magic", Value::Bytes(raw[v..v + 4].to_vec()));
        w.set("item_id", u16_at(v + 4));
        w.set("unk_ushort1", u16_at(v + 6));
        w.set("shatter_map_width", u16_at(v + 8));
        w.set("item_data_count", u16_at(v + 10));
        w.set("item_data_byte_length", u16_at(v + 12));
        w.set("unk_ushort3", u16_at(v + 14));
        w.set("unk_uint2", u32_at(v + 16));
        w.set("unk_uint3", u32_at(v + 20));
        w.set("unk_float17", f32_at(v + 24));
        w.set("unk_float18", f32_at(v + 28));
        w.set("unk_ushort4", u16_at(v + 32));
        w.set("unk_ushort5", u16_at(v + 34));
        w.set("cracks_texture_tiling", f32_at(v + 36));
        w.set("unk_uint4", u32_at(v + 40));
        w.set("unk_uint5", u32_at(v + 44));
        let mut p: i128 = pos + 112;
        let mut rows = vec![];
        if u16_at(v + 12) != 0 {
            let n = u16_at(v + 10) as usize;
            let pu = p as usize;
            if pu + 2 * n > raw.len() {
                return Err("buffer is smaller than requested size".into());
            }
            w.set(
                "row_offsets",
                Value::List(
                    (0..n)
                        .map(|i| Value::Int(u16_at(pu + 2 * i) as i128))
                        .collect(),
                ),
            );
            p += 2 * n as i128;
            for _ in 0..n {
                let s1 = get(&raw, p)?;
                let e1 = get(&raw, p + 1)?;
                p += 2;
                let mut row = Dict::new();
                row.set("start1", s1);
                row.set("end1", e1);
                let k = e1 - s1 + 1;
                if k > 0 {
                    row.set("data1", Value::Bytes(pslice(&raw, p, p + k)));
                    p += k;
                    let s2 = get(&raw, p)?;
                    p += 1;
                    row.set("start2", s2);
                    if s2 != 255 {
                        let e2 = get(&raw, p)?;
                        p += 1;
                        row.set("end2", e2);
                        let k2 = e2 - s2 + 1;
                        if k2 > 0 {
                            row.set("data2", Value::Bytes(pslice(&raw, p, p + k2)));
                            p += k2;
                        }
                    }
                }
                rows.push(Value::Dict(row));
            }
        }
        w.set("shatter_map", Value::List(rows));
        p += (16 - p.rem_euclid(16)).rem_euclid(16);
        w.set("end", p);
        windows.push(Value::Dict(w));
        pos = p;
    }
    let mut d = Dict::new();
    d.set("magic", Value::Bytes(magic));
    d.set("header_length", hdr_len);
    d.set("count", count);
    d.set("total_length", total);
    d.set("offsets", Value::List(offs));
    d.set("windows", Value::List(windows));
    d.set("raw", Value::Bytes(raw));
    Ok(d)
}

/// Physics LOD child as read (drawables typed for the IR, everything else Python data).
#[derive(Clone, Debug)]
pub struct PhysChild {
    pub raw: Dict,
    pub drawable: Option<Drawable>,
    pub damaged_drawable: Option<Drawable>,
    pub evt_set: Option<Dict>,
}

/// `read_phys_lod` result: the Python dict (with "children" left out) plus the typed children / bound.
#[derive(Clone, Debug)]
pub struct PhysLod {
    pub out: Dict,
    pub children: Vec<PhysChild>,
    pub children_unk_floats: Option<NdArray>,
    pub children_inertia_tensors: Option<NdArray>,
    pub children_unk_vecs: Option<NdArray>,
    pub groups: Vec<Dict>,
    pub bound: Option<Bound>,
}

impl PhysLod {
    /// The Python dict, keys in insertion order.
    pub fn to_value(&self) -> Value {
        let mut d = Dict::new();
        for (k, v) in self.out.iter() {
            if k.as_str() == Some("children") {
                let ch = self
                    .children
                    .iter()
                    .map(|c| {
                        let mut cd = Dict::new();
                        cd.set("raw", Value::Dict(c.raw.clone()));
                        cd.set(
                            "drawable",
                            c.drawable
                                .as_ref()
                                .map(|d| d.to_value())
                                .unwrap_or(Value::None),
                        );
                        cd.set(
                            "damaged_drawable",
                            c.damaged_drawable
                                .as_ref()
                                .map(|d| d.to_value())
                                .unwrap_or(Value::None),
                        );
                        cd.set(
                            "evt_set",
                            c.evt_set.clone().map(Value::Dict).unwrap_or(Value::None),
                        );
                        Value::Dict(cd)
                    })
                    .collect();
                d.set("children", Value::List(ch));
            } else {
                d.set(k.clone(), v.clone());
            }
        }
        Value::Dict(d)
    }
}

fn opt_nd(a: &Option<NdArray>) -> Value {
    a.clone().map(Value::Nd).unwrap_or(Value::None)
}

pub fn read_phys_lod(ctx: &mut Ctx, ptr: u64, frag_drawable: &Drawable) -> RResult<PhysLod> {
    let p = ctx.res.fields(ptr, phys_lod_spec(), None)?;
    let mut out = Dict::new();
    out.set("raw", Value::Dict(p.clone()));
    let nchild = check_count(p.int("children_count"), 255, "fragment child")?;
    let ngroup = check_count(p.int("groups_count"), 255, "fragment group")?;
    if p.u("articulated_body_type_ptr") != 0 {
        let a = ctx
            .res
            .fields(p.u("articulated_body_type_ptr"), art_body_spec(), None)?;
        let mut joints = vec![];
        if a.u("joints_ptr") != 0 {
            let jptrs = ctx.res.u64s(
                a.u("joints_ptr"),
                a.int("joints_count") as usize,
                Some("articulated joint pointers"),
            )?;
            for jp in jptrs {
                let j = ctx.res.fields(jp, joint_base_spec(), None)?;
                let nvec = match j.int("type") {
                    0 => 9,
                    1 => 13,
                    t => return Err(format!("unknown joint type {t}")),
                };
                let vecs = reshape(
                    ctx.res
                        .array(jp + 0x20, DType::F32, 4 * nvec, Some("joint vectors"))?,
                    vec![nvec, 4],
                );
                let mut jd = Dict::new();
                jd.set("type", if j.int("type") == 0 { "1dof" } else { "3dof" });
                let mut jd2 = Dict::new();
                jd2.set("raw", Value::Dict(j));
                jd2.set("type", jd.get("type").unwrap().clone());
                jd2.set("vectors", Value::Nd(vecs));
                joints.push(Value::Dict(jd2));
            }
        }
        let uv = if a.u("unknown_vectors_ptr") != 0 {
            Value::Nd(reshape_rows(
                ctx.res.array(
                    a.u("unknown_vectors_ptr"),
                    DType::F32,
                    4 * a.int("unknown_vectors_count") as usize,
                    Some("articulated unknown vectors"),
                )?,
                4,
            ))
        } else {
            Value::None
        };
        let mut ab = Dict::new();
        ab.set("raw", Value::Dict(a));
        ab.set("joints", Value::List(joints));
        ab.set("unknown_vectors", uv);
        out.set("articulated_body", Value::Dict(ab));
    }
    let cuf = if p.u("children_unk_floats_ptr") != 0 {
        Some(ctx.res.array(
            p.u("children_unk_floats_ptr"),
            DType::F32,
            nchild,
            Some("children unk floats"),
        )?)
    } else {
        None
    };
    let cit = if p.u("children_inertia_tensors_ptr") != 0 {
        Some(reshape_rows(
            ctx.res.array(
                p.u("children_inertia_tensors_ptr"),
                DType::F32,
                4 * nchild,
                Some("children inertia tensors"),
            )?,
            4,
        ))
    } else {
        None
    };
    let cuv = if p.u("children_unk_vecs_ptr") != 0 {
        Some(reshape_rows(
            ctx.res.array(
                p.u("children_unk_vecs_ptr"),
                DType::F32,
                4 * nchild,
                Some("children unk vecs"),
            )?,
            4,
        ))
    } else {
        None
    };
    out.set("children_unk_floats", opt_nd(&cuf));
    out.set("children_inertia_tensors", opt_nd(&cit));
    out.set("children_unk_vecs", opt_nd(&cuv));
    let ud1 = if p.u("unknown_data1_ptr") != 0 {
        Value::Bytes(ctx.res.bytes_at(
            p.u("unknown_data1_ptr"),
            p.int("unknown_data1_count") as usize,
            Some("phys lod unknown data1"),
        )?)
    } else {
        Value::None
    };
    out.set("unknown_data1", ud1);
    let ud2 = if p.u("unknown_data2_ptr") != 0 {
        Value::Bytes(ctx.res.bytes_at(
            p.u("unknown_data2_ptr"),
            p.int("unknown_data2_count") as usize,
            Some("phys lod unknown data2"),
        )?)
    } else {
        Value::None
    };
    out.set("unknown_data2", ud2);
    if p.u("frag_transforms_ptr") != 0 {
        let fp = p.u("frag_transforms_ptr");
        let t = ctx.res.fields(fp, phys_transforms_spec(), None)?;
        let mats = ctx
            .res
            .array(
                fp + 0x20,
                DType::F32,
                16 * t.int("matrices_count") as usize,
                Some("frag transforms"),
            )?
            .to_f32();
        let ms: Vec<Value> = mats.chunks_exact(16).map(|m| Value::Nd(m4(m))).collect();
        let mut ft = Dict::new();
        ft.set("raw", Value::Dict(t));
        ft.set("matrices", Value::List(ms));
        out.set("frag_transforms", Value::Dict(ft));
    }
    let mut groups: Vec<Dict> = vec![];
    if p.u("groups_ptr") != 0 {
        let gptrs = ctx
            .res
            .u64s(p.u("groups_ptr"), ngroup, Some("group pointers"))?;
        for gp in gptrs {
            let mut g = ctx.res.fields(gp, group_spec(), None)?;
            let ns = fixed_str(&g.bytes("name"));
            g.set("name_str", ns);
            groups.push(g);
        }
    }
    if p.u("group_names_ptr") != 0 {
        let gn = p.u("group_names_ptr");
        let nptrs = ctx.res.u64s(gn, ngroup, Some("group name pointers"))?;
        let tail = ctx.res.array(
            gn + 8 * ngroup as u64,
            DType::U32,
            2,
            Some("group names tail"),
        )?;
        out.set(
            "group_name_pointers",
            Value::List(nptrs.iter().map(|&x| Value::Int(x as i128)).collect()),
        );
        out.set("group_names_tail", tolist(&tail));
        for (i, np_) in nptrs.iter().enumerate() {
            if i < groups.len() {
                let exp = groups[i].u("_ptr") + group_spec().offset("name") as u64;
                if *np_ != exp {
                    ctx.warn(format!(
                        "group name pointer {i} does not point into its group struct"
                    ));
                }
            }
        }
    }
    out.set(
        "groups",
        Value::List(groups.iter().cloned().map(Value::Dict).collect()),
    );
    let mut children = vec![];
    if p.u("children_ptr") != 0 {
        let cptrs = ctx
            .res
            .u64s(p.u("children_ptr"), nchild, Some("child pointers"))?;
        for cp in cptrs {
            let c = ctx.res.fields(cp, child_spec(), None)?;
            let d1 = if c.u("drawable1_ptr") != 0 {
                Some(read_drawable(
                    ctx,
                    c.u("drawable1_ptr"),
                    true,
                    Some(frag_drawable),
                )?)
            } else {
                None
            };
            let d2 = if c.u("drawable2_ptr") != 0 {
                Some(read_drawable(
                    ctx,
                    c.u("drawable2_ptr"),
                    true,
                    Some(frag_drawable),
                )?)
            } else {
                None
            };
            let evt = if c.u("evt_set_ptr") != 0 {
                Some(ctx.res.fields(c.u("evt_set_ptr"), evt_set_spec(), None)?)
            } else {
                None
            };
            children.push(PhysChild {
                raw: c,
                drawable: d1,
                damaged_drawable: d2,
                evt_set: evt,
            });
        }
    }
    out.set("children", Value::None); // placeholder keeps key order; filled by to_value
    for key in ["archetype1_ptr", "archetype2_ptr"] {
        if p.u(key) != 0 {
            let mut a = ctx.res.fields(p.u(key), archetype_spec(), None)?;
            let nm = ctx.res.string(a.u("name_ptr"), "archetype name")?;
            a.set("name", nm);
            let b = if a.u("bound_ptr") != 0 {
                read_bound(ctx, a.u("bound_ptr"))?
            } else {
                None
            };
            a.set("bound", b.map(|b| b.to_value()).unwrap_or(Value::None));
            out.set(&key[..key.len() - 4], Value::Dict(a));
        }
    }
    let bound = if p.u("bound_ptr") != 0 {
        read_bound(ctx, p.u("bound_ptr"))?
    } else {
        None
    };
    out.set(
        "bound",
        bound.as_ref().map(|b| b.to_value()).unwrap_or(Value::None),
    );
    Ok(PhysLod {
        out,
        children,
        children_unk_floats: cuf,
        children_inertia_tensors: cit,
        children_unk_vecs: cuv,
        groups,
        bound,
    })
}

// Livery modkits can have a placeholder collision tree with null children.
// The paint lives in the main drawable and needs no physics data.
pub(super) fn main_drawable(res: Res, gen9: bool) -> RResult<Drawable> {
    let mut ctx = Ctx::new(res, gen9);
    let f = ctx.res.fields(0x5000_0000, frag_type_spec(), None)?;
    claim_pages_info(&mut ctx.res, f.u("pages_info_ptr"))?;
    read_drawable(&mut ctx, f.u("drawable_ptr"), true, None)
}

pub fn read_fragment(res: Res, gen9: bool, ptr: u64) -> RResult<(Fragment, Ctx)> {
    let mut ctx = Ctx::new(res, gen9);
    let f = ctx.res.fields(ptr, frag_type_spec(), None)?;
    claim_pages_info(&mut ctx.res, f.u("pages_info_ptr"))?;
    let name = ctx.res.string(f.u("name_ptr"), "fragment name")?;
    if f.u("drawable_ptr") == 0 {
        return Err("fragment without main drawable".into());
    }
    let main = read_drawable(&mut ctx, f.u("drawable_ptr"), true, None)?;
    let mut extras = Dict::new();
    extras.set("raw", Value::Dict(f.clone()));
    extras.set("gen9", gen9);
    extras.set("warnings", Value::List(vec![])); // the live ctx.warnings list; set at the end
    let mut extra_drawables = vec![];
    if f.u("drawable_array_ptr") != 0 && f.int("drawable_array_count") != 0 {
        let n = check_count(f.int("drawable_array_count"), 1024, "drawable array")?;
        let dptrs = ctx.res.u64s(
            f.u("drawable_array_ptr"),
            n,
            Some("drawable array pointers"),
        )?;
        let nptrs = if f.u("drawable_array_names_ptr") != 0 {
            ctx.res.u64s(
                f.u("drawable_array_names_ptr"),
                n,
                Some("drawable array name pointers"),
            )?
        } else {
            vec![0; n]
        };
        for (dp, nmp) in dptrs.into_iter().zip(nptrs) {
            let mut d = read_drawable(&mut ctx, dp, true, Some(&main))?;
            let an = if nmp != 0 {
                ctx.res.string(nmp, "drawable array name")?
            } else {
                None
            };
            d.extras.set("array_name", an);
            d.extras.set("role", "drawable_array");
            update_drawable_cache(&mut ctx, dp, true, &d);
            extra_drawables.push(d);
        }
    }
    if f.u("drawable_cloth_ptr") != 0 {
        let mut d = read_drawable(&mut ctx, f.u("drawable_cloth_ptr"), true, Some(&main))?;
        d.extras.set("role", "cloth");
        update_drawable_cache(&mut ctx, f.u("drawable_cloth_ptr"), true, &d);
        extra_drawables.push(d);
    }
    if f.u("cloths_ptr") != 0 {
        ctx.warn("environment cloth present: not parsed (kept pointer only)".into());
        let mut c = Dict::new();
        c.set("ptr", f.int("cloths_ptr"));
        c.set("count", f.int("cloths_count"));
        extras.set("cloths", Value::Dict(c));
    }
    if f.u("bone_transforms_ptr") != 0 {
        let bp = f.u("bone_transforms_ptr");
        let bt = ctx.res.fields(bp, bone_transforms_spec(), None)?;
        let a = ctx.res.array(
            bp + 0x20,
            DType::F32,
            12 * bt.int("count1") as usize,
            Some("frag bone transforms"),
        )?;
        let n = a.size() / 12;
        let mut d = Dict::new();
        d.set("raw", Value::Dict(bt));
        d.set("matrices3x4", Value::Nd(reshape(a, vec![n, 3, 4])));
        extras.set("bone_transforms", Value::Dict(d));
    }
    if f.u("glass_windows_ptr") != 0 && f.int("glass_windows_count") != 0 {
        let gptrs = ctx.res.u64s(
            f.u("glass_windows_ptr"),
            f.int("glass_windows_count") as usize,
            Some("glass window pointers"),
        )?;
        let mut gw = vec![];
        for g in gptrs {
            gw.push(Value::Dict(read_glass_window(&mut ctx, g)?));
        }
        extras.set("glass_windows", Value::List(gw));
    }
    if f.u("vehicle_glass_windows_ptr") != 0 {
        let v = read_vehicle_glass_windows(&mut ctx.res, f.u("vehicle_glass_windows_ptr"))?;
        extras.set("vehicle_glass_windows", Value::Dict(v));
    }
    if f.u("light_attributes_ptr") != 0 {
        let la = ctx.res.array(
            f.u("light_attributes_ptr"),
            DType::Void(LIGHT_ATTR_SIZE),
            f.int("light_attributes_count") as usize,
            Some("light attributes"),
        )?;
        let lights = la
            .data
            .chunks_exact(LIGHT_ATTR_SIZE)
            .map(|r| Value::Dict(light_to_dict(r)))
            .collect();
        extras.set("lights", Value::List(lights));
    }
    let mut frag = Fragment {
        name,
        drawable: main.clone(),
        extra_drawables,
        ..Default::default()
    };
    if f.u("physics_lod_group_ptr") != 0 {
        let g = ctx
            .res
            .fields(f.u("physics_lod_group_ptr"), phys_lod_group_spec(), None)?;
        let mut lods: Vec<Option<PhysLod>> = vec![];
        for key in ["lod1_ptr", "lod2_ptr", "lod3_ptr"] {
            lods.push(if g.u(key) != 0 {
                Some(read_phys_lod(&mut ctx, g.u(key), &main)?)
            } else {
                None
            });
        }
        extras.set("physics_lod_group", Value::Dict(g));
        extras.set(
            "physics_lods",
            Value::List(
                lods.iter()
                    .map(|l| l.as_ref().map(|l| l.to_value()).unwrap_or(Value::None))
                    .collect(),
            ),
        );
        if let Some(lod) = &lods[0] {
            for (i, c) in lod.children.iter().enumerate() {
                let r = &c.raw;
                let mut ex = Dict::new();
                ex.set("raw", Value::Dict(r.clone()));
                ex.set(
                    "evt_set",
                    c.evt_set.clone().map(Value::Dict).unwrap_or(Value::None),
                );
                if let Some(a) = &lod.children_unk_floats {
                    ex.set("unk_float_from_parent", a.get_f64(i));
                }
                if let Some(a) = &lod.children_inertia_tensors {
                    ex.set("inertia_tensor", Value::Nd(row(a, i)));
                }
                if let Some(a) = &lod.children_unk_vecs {
                    ex.set("unk_vec", Value::Nd(row(a, i)));
                }
                frag.children.push(FragmentChild {
                    bone_tag: r.i("bone_tag"),
                    group_index: r.i("group_index"),
                    mass: r.f("pristine_mass"),
                    damaged_mass: r.f("damaged_mass"),
                    drawable: c.drawable.clone(),
                    damaged_drawable: c.damaged_drawable.clone(),
                    extras: ex,
                });
            }
            for g_ in &lod.groups {
                let mut ex = Dict::new();
                ex.set("raw", Value::Dict(g_.clone()));
                frag.groups.push(FragmentGroup {
                    name: g_
                        .get("name_str")
                        .and_then(|v| v.as_str())
                        .map(String::from),
                    parent_index: g_.i("parent_index"),
                    child_index: g_.i("child_index"),
                    child_count: g_.i("child_count"),
                    extras: ex,
                });
            }
            frag.bound = lod.bound.clone();
            if let Some(Value::Dict(a)) = lod.out.get("archetype1") {
                let raw = lod.out.get("raw").and_then(|v| v.as_dict()).unwrap();
                let mut ar = Dict::new();
                ar.set("name", a.get("name").unwrap().clone());
                ar.set("mass", a.f("mass"));
                ar.set("mass_inv", a.f("mass_inv"));
                ar.set(
                    "inertia_tensor",
                    Value::Nd(super::reader::f32_array(&a.list_f("inertia_tensor"))),
                );
                ar.set(
                    "inertia_tensor_inv",
                    Value::Nd(super::reader::f32_array(&a.list_f("inertia_tensor_inv"))),
                );
                for k in [
                    "damping_linear_c",
                    "damping_linear_v",
                    "damping_linear_v2",
                    "damping_angular_c",
                    "damping_angular_v",
                    "damping_angular_v2",
                ] {
                    ar.set(k, raw.get(k).unwrap().clone());
                }
                ar.set("raw", Value::Dict(a.clone()));
                ar.set(
                    "archetype2",
                    lod.out.get("archetype2").cloned().unwrap_or(Value::None),
                );
                ar.set("same_bound_as_lod", a.u("bound_ptr") == raw.u("bound_ptr"));
                frag.archetype = ar;
            }
        }
    }
    extras.set(
        "warnings",
        Value::List(ctx.warnings.iter().map(|w| Value::Str(w.clone())).collect()),
    );
    frag.extras = extras;
    Ok((frag, ctx))
}
