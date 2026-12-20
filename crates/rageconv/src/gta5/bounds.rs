//! Port of rageconv/gta5/bounds.py: GTA V phBound reader -> ir::Bound.
use super::drawable::Ctx;
use super::reader::{check_count, f32_array, reshape, reshape_rows, Fields, RResult};
use super::texture::{claim_pages_info, spec};
use crate::ir::Bound;
use crate::value::{DType, Dict, NdArray, Value};

pub fn bound_type_name(t: i128) -> Option<&'static str> {
    Some(match t {
        0 => "sphere",
        1 => "capsule",
        3 => "box",
        4 => "geometry",
        8 => "bvh",
        10 => "composite",
        12 => "disc",
        13 => "cylinder",
        15 => "cloth",
        _ => return None,
    })
}

spec!(
    bound_base_spec,
    "Bound",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("pages_info_ptr", "ptr"),
        ("type", "u8"),
        ("unk_11", "u8"),
        ("unk_12", "u16"),
        ("sphere_radius", "f32"),
        ("unk_18", "u32"),
        ("unk_1C", "u32"),
        ("box_max", "v3"),
        ("margin", "f32"),
        ("box_min", "v3"),
        ("unk_3C", "u32"),
        ("box_center", "v3"),
        ("material_index", "u8"),
        ("procedural_id", "u8"),
        ("room_ped_density", "u8"),
        ("unk_flags", "u8"),
        ("sphere_center", "v3"),
        ("poly_flags", "u8"),
        ("material_color_index", "u8"),
        ("unk_5E", "u16"),
        ("unk_60", "v3"),
        ("volume", "f32"),
    ]
);
spec!(
    extra16_spec,
    "BoundPrimitiveTail",
    [
        ("unk_70", "u32"),
        ("unk_74", "u32"),
        ("unk_78", "u32"),
        ("unk_7C", "u32")
    ]
);
spec!(
    geom_tail_spec,
    "BoundGeometryTail",
    [
        ("unk_70", "u32"),
        ("unk_74", "u32"),
        ("vertices_shrunk_ptr", "ptr"),
        ("unk_80", "u16"),
        ("unk_82", "u16"),
        ("vertices_shrunk_count", "u32"),
        ("polygons_ptr", "ptr"),
        ("quantum", "v3"),
        ("unk_9C", "f32"),
        ("center_geom", "v3"),
        ("unk_AC", "f32"),
        ("vertices_ptr", "ptr"),
        ("vertex_colours_ptr", "ptr"),
        ("octants_ptr", "ptr"),
        ("octant_items_ptr", "ptr"),
        ("vertices_count", "u32"),
        ("polygons_count", "u32"),
        ("unk_D8", "u32"),
        ("unk_DC", "u32"),
        ("unk_E0", "u32"),
        ("unk_E4", "u32"),
        ("unk_E8", "u32"),
        ("unk_EC", "u32"),
        ("materials_ptr", "ptr"),
        ("material_colours_ptr", "ptr"),
        ("unk_100", "u32"),
        ("unk_104", "u32"),
        ("unk_108", "u32"),
        ("unk_10C", "u32"),
        ("unk_110", "u32"),
        ("unk_114", "u32"),
        ("poly_material_indices_ptr", "ptr"),
        ("materials_count", "u8"),
        ("material_colours_count", "u8"),
        ("unk_122", "u16"),
        ("unk_124", "u32"),
        ("unk_128", "u32"),
        ("unk_12C", "u32"),
    ]
);
spec!(
    bvh_tail_spec,
    "BoundBVHTail",
    [
        ("bvh_ptr", "ptr"),
        ("unk_138", "u32"),
        ("unk_13C", "u32"),
        ("unk_140", "u16"),
        ("unk_142", "u16"),
        ("unk_144", "u32"),
        ("unk_148", "u32"),
        ("unk_14C", "u32"),
    ]
);
spec!(
    composite_tail_spec,
    "BoundCompositeTail",
    [
        ("children_ptr", "ptr"),
        ("transforms1_ptr", "ptr"),
        ("transforms2_ptr", "ptr"),
        ("aabbs_ptr", "ptr"),
        ("flags1_ptr", "ptr"),
        ("flags2_ptr", "ptr"),
        ("children_count1", "u16"),
        ("children_count2", "u16"),
        ("unk_A4", "u32"),
        ("bvh_ptr", "ptr"),
    ]
);
spec!(
    bvh_spec,
    "BVH",
    [
        ("nodes_ptr", "ptr"),
        ("nodes_count", "u32"),
        ("nodes_capacity", "u32"),
        ("unk_10", "u32"),
        ("unk_14", "u32"),
        ("unk_18", "u32"),
        ("unk_1C", "u32"),
        ("bb_min", "v4"),
        ("bb_max", "v4"),
        ("bb_center", "v4"),
        ("quantum_inverse", "v4"),
        ("quantum", "v4"),
        ("trees_ptr", "ptr"),
        ("trees_count", "u16"),
        ("trees_capacity", "u16"),
        ("unk_7C", "u32"),
    ]
);

/// numpy structured dtype descr as the tracer encodes it: [[name, field dtype.str, offset], ...]
fn struct_descr(fields: &[(&str, &str, usize)]) -> String {
    let v: Vec<serde_json::Value> = fields
        .iter()
        .map(|(n, t, o)| serde_json::json!([n, t, o]))
        .collect();
    serde_json::Value::Array(v).to_string()
}

fn bvh_node_descr() -> String {
    struct_descr(&[
        ("min", "|V6", 0),
        ("max", "|V6", 6),
        ("item_id", "<i2", 12),
        ("item_count", "<i2", 14),
    ])
}
fn bvh_tree_descr() -> String {
    struct_descr(&[
        ("min", "|V6", 0),
        ("max", "|V6", 6),
        ("node_index1", "<i2", 12),
        ("node_index2", "<i2", 14),
    ])
}

/// Matrix4F_s (4 columns of xyz + u32 flag) -> 4x4 column-vector matrix and the 4 flag words.
pub fn m4f(arr16: &[f32]) -> (NdArray, Vec<Value>) {
    let flags = (0..4)
        .map(|r| Value::Int(arr16[r * 4 + 3].to_bits() as i128))
        .collect();
    let mut m = [0f32; 16];
    m[15] = 1.0;
    for r in 0..3 {
        for c in 0..4 {
            m[r * 4 + c] = arr16[c * 4 + r];
        }
    }
    (NdArray::from_f32(vec![4, 4], &m), flags)
}

pub fn read_bvh(ctx: &mut Ctx, ptr: u64) -> RResult<Value> {
    if let Some(v) = ctx.cache.bvh.get(&ptr) {
        return Ok(v.clone());
    }
    let b = ctx.res.fields(ptr, bvh_spec(), None)?;
    let cap = check_count(b.int("nodes_capacity"), 1 << 20, "BVH node")?;
    let mut nodes = if b.u("nodes_ptr") != 0 && cap > 0 {
        ctx.res
            .array(b.u("nodes_ptr"), DType::Void(16), cap, Some("BVH nodes"))?
    } else {
        NdArray {
            dtype: DType::Void(16),
            shape: vec![0],
            data: vec![],
            descr: None,
        }
    };
    nodes.descr = Some(bvh_node_descr());
    let mut trees = if b.u("trees_ptr") != 0 {
        ctx.res.array(
            b.u("trees_ptr"),
            DType::Void(16),
            b.int("trees_count") as usize,
            Some("BVH trees"),
        )?
    } else {
        NdArray {
            dtype: DType::Void(16),
            shape: vec![0],
            data: vec![],
            descr: None,
        }
    };
    trees.descr = Some(bvh_tree_descr());
    let mut d = Dict::new();
    d.set("raw", Value::Dict(b));
    d.set("nodes", Value::Nd(nodes));
    d.set("trees", Value::Nd(trees));
    let v = Value::Dict(d);
    ctx.cache.bvh.insert(ptr, v.clone());
    Ok(v)
}

/// Decode the 16-byte polygon records.
pub fn polygons(raw: &NdArray) -> Dict {
    let n = raw.shape[0];
    let r = &raw.data;
    let mut masked = r.clone();
    for i in 0..n {
        masked[i * 16] &= 0xF8;
    }
    let u16_at = |i: usize, k: usize| {
        u16::from_le_bytes([masked[i * 16 + 2 * k], masked[i * 16 + 2 * k + 1]])
    };
    let f32_at = |i: usize, k: usize| {
        f32::from_le_bytes(
            masked[i * 16 + 4 * k..i * 16 + 4 * k + 4]
                .try_into()
                .unwrap(),
        )
    };
    let t: Vec<u8> = (0..n).map(|i| r[i * 16] & 7).collect();
    let tri: Vec<bool> = t.iter().map(|&x| x == 0).collect();
    let mut out = Dict::new();
    out.set("types", Value::Nd(NdArray::from_u8(vec![n], &t)));
    out.set("raw", Value::Nd(raw.clone()));
    out.set("tri_mask", Value::Nd(NdArray::from_bool(vec![n], &tri)));
    let area: Vec<f32> = (0..n)
        .map(|i| if tri[i] { f32_at(i, 0) } else { 0.0 })
        .collect();
    out.set("tri_area", Value::Nd(NdArray::from_f32(vec![n], &area)));
    let mut tv = vec![];
    let mut tf = vec![];
    let mut te = vec![];
    for i in 0..n {
        for k in 2..5 {
            let v = u16_at(i, k);
            tv.push(v & 0x7FFF);
            tf.push(((v >> 15) & 1) as u8);
        }
        for k in 5..8 {
            te.push(u16_at(i, k));
        }
    }
    out.set(
        "tri_vertices",
        Value::Nd(NdArray::from_u16(vec![n, 3], &tv)),
    );
    out.set(
        "tri_vertex_flags",
        Value::Nd(NdArray::from_u8(vec![n, 3], &tf)),
    );
    out.set("tri_edges", Value::Nd(NdArray::from_u16(vec![n, 3], &te)));
    let mut prims = vec![];
    for i in 0..n {
        if tri[i] {
            continue;
        }
        let ty = t[i];
        let mut p = Dict::new();
        p.set("index", i);
        match ty {
            1 => {
                p.set("type", "sphere");
                p.set("vertex", u16_at(i, 1));
                p.set("radius", f32_at(i, 1) as f64);
            }
            2 | 4 => {
                p.set("type", if ty == 2 { "capsule" } else { "cylinder" });
                p.set("vertex1", u16_at(i, 1));
                p.set("radius", f32_at(i, 1) as f64);
                p.set("vertex2", u16_at(i, 4));
            }
            3 => {
                p.set("type", "box");
                p.set(
                    "vertices",
                    Value::List(
                        (2..6)
                            .map(|k| Value::Int(u16_at(i, k) as i16 as i128))
                            .collect(),
                    ),
                );
            }
            _ => {
                p.set("type", format!("unknown{ty}"));
            }
        }
        prims.push(Value::Dict(p));
    }
    out.set("primitives", Value::List(prims));
    out
}

pub fn read_bound(ctx: &mut Ctx, ptr: u64) -> RResult<Option<Bound>> {
    if ptr == 0 {
        return Ok(None);
    }
    if let Some(b) = ctx.cache.bound.get(&ptr) {
        return Ok(Some(b.clone()));
    }
    let b = read_bound_inner(ctx, ptr)?;
    ctx.cache.bound.insert(ptr, b.clone());
    Ok(Some(b))
}

fn nd(a: NdArray) -> Value {
    Value::Nd(a)
}

/// `vq.astype(np.float32) * q + c` (float32 per operation).
fn dequant(vq: &[i16], q: &[f32; 3], c: &[f32; 3]) -> Vec<f32> {
    vq.iter()
        .enumerate()
        .map(|(i, &v)| (v as f32 * q[i % 3]) + c[i % 3])
        .collect()
}

fn read_bound_inner(ctx: &mut Ctx, ptr: u64) -> RResult<Bound> {
    let base = ctx.res.fields(ptr, bound_base_spec(), None)?;
    claim_pages_info(&mut ctx.res, base.u("pages_info_ptr"))?;
    let ty = base.int("type");
    let kind =
        bound_type_name(ty).ok_or_else(|| format!("unknown bound type {ty} at 0x{ptr:X}"))?;
    let mut ex = Dict::new();
    ex.set("raw", Value::Dict(base.clone()));
    ex.set("type_code", ty);
    ex.set("margin", base.f("margin"));
    ex.set("box_min", nd(f32_array(&base.list_f("box_min"))));
    ex.set("box_max", nd(f32_array(&base.list_f("box_max"))));
    ex.set("box_center", nd(f32_array(&base.list_f("box_center"))));
    ex.set(
        "sphere_center",
        nd(f32_array(&base.list_f("sphere_center"))),
    );
    ex.set("sphere_radius", base.f("sphere_radius"));
    ex.set("material_index", base.int("material_index"));
    ex.set("procedural_id", base.int("procedural_id"));
    ex.set("room_id", base.int("room_ped_density") & 0x1F);
    ex.set("ped_density", base.int("room_ped_density") >> 5);
    ex.set("poly_flags", base.int("poly_flags"));
    ex.set("material_color_index", base.int("material_color_index"));
    ex.set("volume", base.f("volume"));
    ex.set("unk_60", nd(f32_array(&base.list_f("unk_60"))));
    let mut b = Bound {
        kind: kind.into(),
        extras: Dict::new(),
        children: vec![],
        transforms: vec![],
    };
    match kind {
        "capsule" | "disc" | "cylinder" => {
            let t = ctx.res.fields(ptr + 0x70, extra16_spec(), None)?;
            ex.set("tail", Value::Dict(t));
        }
        "geometry" | "bvh" => {
            let g = ctx.res.fields(ptr + 0x70, geom_tail_spec(), None)?;
            ex.set("geom_raw", Value::Dict(g.clone()));
            let qv: Vec<f32> = g.list_f("quantum").iter().map(|&x| x as f32).collect();
            let cv: Vec<f32> = g.list_f("center_geom").iter().map(|&x| x as f32).collect();
            let q = [qv[0], qv[1], qv[2]];
            let c = [cv[0], cv[1], cv[2]];
            let nv = check_count(g.int("vertices_count"), 1 << 20, "bound vertex")?;
            let npoly = check_count(g.int("polygons_count"), 1 << 21, "bound polygon")?;
            let vq = if g.u("vertices_ptr") != 0 {
                reshape(
                    ctx.res.array(
                        g.u("vertices_ptr"),
                        DType::I16,
                        3 * nv,
                        Some("bound vertices"),
                    )?,
                    vec![nv, 3],
                )
            } else {
                NdArray::from_i16(vec![0, 3], &[])
            };
            let verts = dequant(&vq.to_i16(), &q, &c);
            let nvq = vq.shape[0];
            ex.set("vertices_quantized", nd(vq));
            ex.set("quantum", nd(NdArray::from_f32(vec![3], &q)));
            ex.set("center_geom", nd(NdArray::from_f32(vec![3], &c)));
            ex.set("vertices", nd(NdArray::from_f32(vec![nvq, 3], &verts)));
            if g.u("vertices_shrunk_ptr") != 0 {
                let vs = reshape_rows(
                    ctx.res.array(
                        g.u("vertices_shrunk_ptr"),
                        DType::I16,
                        3 * g.int("vertices_shrunk_count") as usize,
                        Some("bound shrunk vertices"),
                    )?,
                    3,
                );
                let d = dequant(&vs.to_i16(), &q, &c);
                let ns = vs.shape[0];
                ex.set("vertices_shrunk_quantized", nd(vs));
                ex.set("vertices_shrunk", nd(NdArray::from_f32(vec![ns, 3], &d)));
            }
            if g.u("vertex_colours_ptr") != 0 {
                let a = ctx.res.array(
                    g.u("vertex_colours_ptr"),
                    DType::U8,
                    4 * nv,
                    Some("bound vertex colours"),
                )?;
                ex.set("vertex_colours", nd(reshape(a, vec![nv, 4])));
            }
            if npoly > 0 {
                let praw = reshape(
                    ctx.res.array(
                        g.u("polygons_ptr"),
                        DType::U8,
                        16 * npoly,
                        Some("bound polygons"),
                    )?,
                    vec![npoly, 16],
                );
                let polys = polygons(&praw);
                let mask = polys.get("tri_mask").unwrap().as_nd().unwrap().data.clone();
                let tv = polys.get("tri_vertices").unwrap().as_nd().unwrap().to_u16();
                let mx = (0..npoly)
                    .filter(|&i| mask[i] != 0)
                    .flat_map(|i| tv[i * 3..i * 3 + 3].to_vec())
                    .max();
                ex.set("polygons", Value::Dict(polys));
                if let Some(m) = mx {
                    if m as usize >= nv {
                        return Err(format!("bound polygon vertex {m} >= {nv}"));
                    }
                }
            }
            let nm = g.int("materials_count") as usize;
            if g.u("materials_ptr") != 0 {
                let mats = ctx
                    .res
                    .array(
                        g.u("materials_ptr"),
                        DType::U32,
                        2 * nm,
                        Some("bound materials"),
                    )?
                    .to_u32();
                let list = (0..nm)
                    .map(|i| {
                        let (a, bb) = (mats[2 * i] as i128, mats[2 * i + 1] as i128);
                        let mut d = Dict::new();
                        d.set("data1", a);
                        d.set("data2", bb);
                        d.set("type", a & 0xFF);
                        d.set("procedural_id", (a >> 8) & 0xFF);
                        d.set("room_id", (a >> 16) & 0x1F);
                        d.set("ped_density", (a >> 21) & 7);
                        d.set("flags", ((a >> 24) & 0xFF) | ((bb & 0xFF) << 8));
                        d.set("material_color_index", (bb >> 8) & 0xFF);
                        d.set("unk_hi", bb >> 16);
                        Value::Dict(d)
                    })
                    .collect();
                ex.set("materials", Value::List(list));
            }
            if g.u("material_colours_ptr") != 0 {
                let a = ctx.res.array(
                    g.u("material_colours_ptr"),
                    DType::U8,
                    4 * g.int("material_colours_count") as usize,
                    Some("bound material colours"),
                )?;
                ex.set("material_colours", nd(reshape_rows(a, 4)));
            }
            if g.u("poly_material_indices_ptr") != 0 {
                let pmi = ctx.res.array(
                    g.u("poly_material_indices_ptr"),
                    DType::U8,
                    npoly,
                    Some("bound polygon material indices"),
                )?;
                if let Some(&mx) = pmi.data.iter().max() {
                    if nm > 0 && mx as usize >= nm {
                        return Err(format!("polygon material index {mx} >= {nm}"));
                    }
                }
                ex.set("polygon_material_indices", nd(pmi));
            }
            if g.u("octants_ptr") != 0 {
                let counts = ctx
                    .res
                    .array(
                        g.u("octants_ptr"),
                        DType::U32,
                        8,
                        Some("bound octant counts"),
                    )?
                    .to_u32();
                let optrs =
                    ctx.res
                        .u64s(g.u("octant_items_ptr"), 8, Some("bound octant pointers"))?;
                let mut octs = vec![];
                for (p, cn) in optrs.into_iter().zip(counts) {
                    octs.push(if p != 0 {
                        nd(ctx
                            .res
                            .array(p, DType::U32, cn as usize, Some("bound octant items"))?)
                    } else {
                        nd(NdArray::from_u32(vec![0], &[]))
                    });
                }
                ex.set("octants", Value::List(octs));
            }
            if kind == "bvh" {
                let t = ctx.res.fields(ptr + 0x130, bvh_tail_spec(), None)?;
                ex.set("bvh_raw", Value::Dict(t.clone()));
                if t.u("bvh_ptr") > 0xFFFF {
                    let v = read_bvh(ctx, t.u("bvh_ptr"))?;
                    ex.set("bvh", v);
                }
            }
        }
        "composite" => {
            let t = ctx.res.fields(ptr + 0x70, composite_tail_spec(), None)?;
            ex.set("composite_raw", Value::Dict(t.clone()));
            let n = check_count(t.int("children_count1"), 4096, "composite child")?;
            let cptrs = if n > 0 {
                ctx.res
                    .u64s(t.u("children_ptr"), n, Some("composite child pointers"))?
            } else {
                vec![]
            };
            let mut arr =
                |key: &str, dt: DType, k: usize, label: &str| -> RResult<Option<NdArray>> {
                    if t.u(key) != 0 {
                        Ok(Some(reshape(
                            ctx.res.array(t.u(key), dt, k * n, Some(label))?,
                            vec![n, k],
                        )))
                    } else {
                        Ok(None)
                    }
                };
            let tf1 = arr("transforms1_ptr", DType::F32, 16, "composite transforms1")?;
            let tf2 = arr("transforms2_ptr", DType::F32, 16, "composite transforms2")?;
            let aabbs = arr("aabbs_ptr", DType::F32, 8, "composite child AABBs")?;
            let f1 = arr("flags1_ptr", DType::U32, 2, "composite type flags")?;
            let f2 = arr("flags2_ptr", DType::U32, 2, "composite include flags")?;
            let tf1v = tf1.as_ref().map(|a| a.to_f32());
            let tf2v = tf2.as_ref().map(|a| a.to_f32());
            for (i, cp) in cptrs.into_iter().enumerate() {
                if cp == 0 {
                    return Err(format!(
                        "composite bound 0x{ptr:X}: null child {i} (Python appends None; not representable)"
                    ));
                }
                let child = read_bound(ctx, cp)?.unwrap();
                b.children.push(child);
                if let Some(v) = &tf1v {
                    b.transforms.push(m4f(&v[i * 16..i * 16 + 16]).0);
                }
            }
            ex.set(
                "transforms1_flags",
                tf1v.as_ref()
                    .map(|v| {
                        Value::List(
                            (0..n)
                                .map(|i| Value::List(m4f(&v[i * 16..i * 16 + 16]).1))
                                .collect(),
                        )
                    })
                    .unwrap_or(Value::None),
            );
            ex.set(
                "transforms2",
                tf2v.as_ref()
                    .map(|v| {
                        Value::List((0..n).map(|i| nd(m4f(&v[i * 16..i * 16 + 16]).0)).collect())
                    })
                    .unwrap_or(Value::None),
            );
            ex.set(
                "transforms2_flags",
                tf2v.as_ref()
                    .map(|v| {
                        Value::List(
                            (0..n)
                                .map(|i| Value::List(m4f(&v[i * 16..i * 16 + 16]).1))
                                .collect(),
                        )
                    })
                    .unwrap_or(Value::None),
            );
            ex.set("child_aabbs", aabbs.map(nd).unwrap_or(Value::None));
            ex.set("child_flags1", f1.map(nd).unwrap_or(Value::None));
            ex.set("child_flags2", f2.map(nd).unwrap_or(Value::None));
            if t.u("bvh_ptr") != 0 {
                let v = read_bvh(ctx, t.u("bvh_ptr"))?;
                ex.set("bvh", v);
            }
        }
        "cloth" => ctx.warn("bound cloth: only base fields parsed".into()),
        _ => {}
    }
    b.extras = ex;
    Ok(b)
}
