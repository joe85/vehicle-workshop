//! Port of the schema part of rageconv/gta6/reader.py (the schemas and builders the synthesizer, the writer and
//! `from_v` use). The structured native reader (`_Walker`) is not part of the conversion path.
use super::graph::Graph;
use super::layout::{Schema, Struct};
use super::schemas as S;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

fn s(name: &str, size: usize, fields: &[(usize, &str, &str)]) -> Schema {
    Arc::new(Struct::new(name, size, fields, 16))
}

fn cached(cache: &Mutex<HashMap<i64, Schema>>, key: i64, make: impl FnOnce() -> Schema) -> Schema {
    let mut c = cache.lock().unwrap();
    c.entry(key).or_insert_with(make).clone()
}

static DESC_CACHE: LazyLock<Mutex<HashMap<i64, Schema>>> = LazyLock::new(Default::default);
static PAGEMAP_CACHE: LazyLock<Mutex<HashMap<i64, Schema>>> = LazyLock::new(Default::default);
static BOUND_CACHE: LazyLock<Mutex<HashMap<i64, Schema>>> = LazyLock::new(Default::default);
static MSET_CACHE: LazyLock<Mutex<HashMap<i64, Schema>>> = LazyLock::new(Default::default);

pub fn descriptor_schema(n: usize) -> Schema {
    cached(&DESC_CACHE, n as i64, || {
        let t = format!("u32x{}", 2 * n);
        let mut f: Vec<(usize, &str, &str)> = vec![
            (0, "cbuffer_count", "u8"), (1, "texture_count", "u8"), (2, "unk_02", "u16"),
            (4, "entry_count", "u16"), (6, "version", "u16"),
        ];
        if n > 0 {
            f.push((8, "entries", &t));
        }
        s("ShaderDescriptor", 8 + 8 * n, &f)
    })
}

pub fn page_map_schema(npages: usize) -> Schema {
    cached(&PAGEMAP_CACHE, npages as i64, || {
        let t = format!("u64x{npages}");
        s("PageMap", 0x10 + 8 * npages, &[
            (0, "vtable", "u64"), (8, "cpu_pages", "u8"), (9, "gpu_pages", "u8"), (10, "unk_0a", "raw:6"),
            (0x10, "page_slots", &t),
        ])
    })
}

pub fn bound_size(t: i64) -> Option<usize> {
    Some(match t {
        0 => 0x70,
        1 => 0x80,
        2 => 0x90,
        3 => 0x70,
        4 => 0x130,
        5 => 0x150,
        6 => 0xB0,
        8 => 0x80,
        9 => 0x80,
        13 => 0x100,
        14 => 0x90,
        _ => return None,
    })
}

pub fn bound_name(t: i64) -> String {
    match t {
        0 => "sphere",
        1 => "capsule",
        2 => "tapered_capsule",
        3 => "box",
        4 => "geometry",
        5 => "bvh",
        6 => "composite",
        8 => "type8",
        9 => "cylinder",
        13 => "box_corners",
        14 => "cylinder_variant",
        _ => return t.to_string(),
    }
    .into()
}

pub static COLLISION_TREE: LazyLock<Schema> = LazyLock::new(|| {
    s("CollisionTree", 0x70, &[
        (0, "minimum", "f32x3"), (0x0C, "kind", "u32"), (0x10, "maximum", "f32x4"), (0x20, "center", "f32x4"),
        (0x30, "scale", "f32x4"), (0x40, "quantum", "f32x4"), (0x50, "nodes", "ptr"), (0x58, "count", "u32"),
        (0x5C, "capacity", "u32"),
    ])
});

pub fn bound_schema(t: i64) -> Result<Schema, String> {
    let size = bound_size(t).ok_or_else(|| format!("{t}"))?; // Python: KeyError
    Ok(cached(&BOUND_CACHE, t, || {
        let mut f: Vec<(usize, &str, &str)> = vec![
            (0x00, "vtable", "u64"), (0x08, "unk_08", "u64"), (0x10, "type", "u8"), (0x11, "flags", "u8"),
            (0x12, "part_index", "u16"), (0x14, "radius", "f32"), (0x18, "unk_18", "u64"),
            (0x20, "box_max_margin", "f32x4"), (0x30, "box_min", "f32x3"), (0x3C, "ref_count", "u32"),
            (0x40, "centroid", "f32x3"), (0x4C, "material", "u8x4"), (0x50, "cg", "f32x3"), (0x5C, "unk_5c", "u32"),
            (0x60, "inertia_volume", "f32x4"),
        ];
        if t == 6 {
            f.extend_from_slice(&[
                (0x70, "children", "ptr"), (0x78, "transforms", "ptr"), (0x80, "transforms2", "ptr"),
                (0x88, "child_flags", "ptr"), (0x90, "unk_90", "optr"), (0x98, "child_count", "u16"),
                (0x9A, "child_capacity", "u16"), (0x9C, "unk_9c", "u32"), (0xA0, "unk_a0", "optr"),
                (0xA8, "unk_a8", "optr"),
            ]);
        } else if t == 4 || t == 5 {
            f.extend_from_slice(&[
                (0x70, "unk_70", "optr"), (0x78, "shrunk_vertices", "ptr"), (0x80, "unk_80", "u32"),
                (0x84, "shrunk_count", "u32"), (0x88, "polygons", "ptr"), (0x90, "quantum", "f32x4"),
                (0xA0, "centre", "f32x4"), (0xB0, "vertices", "ptr"), (0xB8, "unk_b8", "optr"),
                (0xC0, "octants", "ptr"), (0xC8, "octant_items", "ptr"), (0xD0, "vertex_count", "u32"),
                (0xD4, "polygon_count", "u32"), (0xD8, "unk_d8", "u8x8"), (0xE0, "unk_e0", "optr"),
                (0xE8, "unk_e8", "optr"), (0xF0, "materials", "ptr"), (0xF8, "unk_f8", "optr"),
                (0x100, "unk_100", "optr"), (0x108, "unk_108", "optr"), (0x110, "unk_110", "optr"),
                (0x118, "polygon_materials", "ptr"), (0x120, "material_count", "u8"),
            ]);
            if t == 5 {
                f.extend_from_slice(&[
                    (0x130, "bvh", "ptr"), (0x138, "group_hashes", "ptr"), (0x140, "group_count", "u16"),
                    (0x142, "group_flags", "u16"), (0x144, "run_count", "u32"), (0x148, "runs", "ptr"),
                ]);
            }
        }
        s(&format!("Bound.{}", bound_name(t)), size, &f)
    }))
}

pub static FRAG_GROUP: LazyLock<Schema> = LazyLock::new(|| {
    s("FragGroup", 0x70, &[
        (0x00, "unk_00", "u64"), (0x08, "bone_hash", "u32"), (0x0C, "unk_0c", "u32"), (0x10, "bone", "u16"),
        (0x12, "unk_12", "u16"), (0x14, "first_child_group", "u16"), (0x16, "parent", "u16"),
        (0x18, "child_group_count", "u16"), (0x1A, "child_ends", "u16x4"), (0x22, "unk_22", "u16"),
        (0x24, "unk_24", "u32"),
    ])
});

pub static FRAG_CHILD: LazyLock<Schema> = LazyLock::new(|| {
    s("FragChild", 0x50, &[
        (0x00, "rotation", "f32x4"), (0x10, "translation", "f32x3"), (0x1C, "unk_1c", "u32"),
        (0x20, "angular_inertia", "f32x3"), (0x2C, "mass", "f32"), (0x30, "bound", "ptr"),
        (0x38, "type_flags", "u64"), (0x40, "include_flags", "u64"), (0x48, "group", "u16"),
        (0x4A, "composite_index", "u16"), (0x4C, "unk_4c", "u32"),
    ])
});

pub static BONE_BOUND_LIST: LazyLock<Schema> = LazyLock::new(|| {
    s("BoneBoundList", 0x18, &[
        (0x00, "entries", "ptr"), (0x08, "unk_08", "u32"), (0x0C, "unk_0c", "u32"), (0x10, "count", "u32"),
        (0x14, "unk_14", "u32"),
    ])
});

pub static BONE_BOUND: LazyLock<Schema> = LazyLock::new(|| {
    s("BoneBound", 0x40, &[
        (0x00, "rotation", "f32x4"), (0x10, "translation", "f32x3"), (0x1C, "unk_1c", "u32"), (0x20, "bound", "ptr"),
        (0x28, "unk_28", "u32"), (0x2C, "unk_2c", "u32"), (0x30, "unk_30", "u32"), (0x34, "unk_34", "u32"),
        (0x38, "bone_hash", "u32"), (0x3C, "unk_3c", "u32"),
    ])
});

fn slots(offsets: &[usize]) -> Vec<(usize, String, &'static str)> {
    let mut out = vec![];
    for &o in offsets {
        out.push((o, format!("slot_{o:02x}"), "ptr"));
        out.push((o + 8, format!("slot_{o:02x}_count"), "u16"));
        out.push((o + 10, format!("slot_{o:02x}_capacity"), "u16"));
        out.push((o + 12, format!("slot_{o:02x}_pad"), "u32"));
    }
    out
}

fn with_slots(name: &str, size: usize, head: &[(usize, &str, &str)], sl: &[usize], tail: &[(usize, &str, &str)],
              sl2: &[usize], tail2: &[(usize, &str, &str)]) -> Schema {
    let a = slots(sl);
    let b = slots(sl2);
    let mut f: Vec<(usize, &str, &str)> = head.to_vec();
    f.extend(a.iter().map(|(o, n, t)| (*o, n.as_str(), *t)));
    f.extend_from_slice(tail);
    f.extend(b.iter().map(|(o, n, t)| (*o, n.as_str(), *t)));
    f.extend_from_slice(tail2);
    s(name, size, &f)
}

pub static LATTICE: LazyLock<Schema> = LazyLock::new(|| {
    let sl: Vec<usize> = (0x20..0x100).step_by(0x10).collect();
    with_slots("Lattice", 0x140, &[
        (0x00, "magic", "u16"), (0x02, "form", "u16"), (0x04, "bone_count", "u32"), (0x08, "count_08", "u32"),
        (0x0C, "count_0c", "u32"), (0x10, "count_10", "u32"), (0x14, "hash_14", "u32"), (0x18, "unk_18", "u64"),
    ], &sl, &[
        (0x100, "unk_100", "optr"), (0x108, "unk_108", "optr"), (0x110, "unk_110", "optr"),
        (0x118, "unk_118", "optr"), (0x120, "unk_120", "optr"),
    ], &[0x128], &[(0x138, "unk_138", "optr")])
});

pub static GEOMETRY_TABLE: LazyLock<Schema> = LazyLock::new(|| {
    with_slots("GeometryTable", 0x70, &[], &[0, 0x10, 0x20, 0x30, 0x40], &[(0x50, "unk_50", "raw:32")], &[], &[])
});

pub static VEHICLE_RECORD: LazyLock<Schema> = LazyLock::new(|| {
    with_slots("VehicleRecord", 0xD0, &[(0x00, "magic", "u32"), (0x04, "unk_04", "u32"), (0x08, "unk_08", "u64")],
               &[0x10, 0x20, 0x30], &[], &[], &[])
});

pub static ROW_TABLE_ROW: LazyLock<Schema> = LazyLock::new(|| {
    s("TableRow", 0x10, &[(0x00, "data", "ptr"), (0x08, "count", "u16"), (0x0A, "capacity", "u16"),
                          (0x0C, "unk_0c", "u32")])
});

pub fn matrix_set_schema(n: usize) -> Schema {
    cached(&MSET_CACHE, n as i64, || {
        let t = format!("f32x{}", 12 * n);
        let mut f: Vec<(usize, &str, &str)> =
            vec![(0x00, "unk_00", "raw:16"), (0x10, "count", "u16"), (0x12, "capacity", "u16"), (0x14, "unk_14", "raw:12")];
        if n > 0 {
            f.push((0x20, "matrices", &t));
        }
        s("MatrixSet", 0x20 + 0x30 * n, &f)
    })
}

pub static BVH_ROOT: LazyLock<Schema> = LazyLock::new(|| {
    s("BvhRoot", 0x50, &[
        (0x00, "vtable", "u64"), (0x08, "page_map", "ptr"), (0x10, "count", "u64"), (0x18, "elements", "ptr"),
        (0x20, "gpu_data", "ptr"), (0x28, "runtime_a", "ptr"), (0x30, "runtime_b", "ptr"), (0x38, "matrices", "ptr"),
        (0x40, "id", "u64"), (0x48, "unk_48", "u64"),
    ])
});

pub static GENERIC_ROOT: LazyLock<Schema> =
    LazyLock::new(|| s("GenericRoot", 0x10, &[(0x00, "vtable", "u64"), (0x08, "page_map", "ptr")]));

pub static VERTEX_BUFFER: LazyLock<Schema> = LazyLock::new(|| {
    let mut f: Vec<(usize, &str, &str)> =
        S::BUFFER_FIELDS.iter().copied().filter(|(_, n, _)| !n.starts_with('_')).collect();
    f.push((0x40, "declaration", "ptr"));
    f.push((0x48, "unk_48", "optr"));
    s("VertexBufferObject", 0x50, &f)
});

/// reader.Gta6Resource (the synthesizer's view: graph only).
pub struct Gta6Resource<'a> {
    pub kind: String,
    pub graph: &'a Graph,
    pub cpu: Vec<u8>,
    pub gpu: Vec<u8>,
    pub pages: (Vec<usize>, Vec<usize>),
}
