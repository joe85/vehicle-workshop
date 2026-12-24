//! Port of rageconv/gta6/schemas.py: struct schemas of GTA VI fragment / drawable resources.
use super::layout::{Schema, Struct};
use std::sync::{Arc, LazyLock};

fn s(name: &str, size: usize, fields: &[(usize, &str, &str)]) -> Schema {
    Arc::new(Struct::new(name, size, fields, 16))
}

pub static FRAG_ROOT: LazyLock<Schema> = LazyLock::new(|| {
    s("FragRoot", 0x100, &[
        (0x00, "vtable", "u64"), (0x08, "page_map", "ptr"), (0x10, "archetype", "ptr"), (0x18, "drawable", "ptr"),
        (0x20, "groups", "ptr"), (0x28, "children", "ptr"), (0x30, "child_set_count", "u16"),
        (0x32, "root_group_count", "u16"), (0x34, "group_count", "u16"), (0x36, "child_count", "u16"),
        (0x38, "bone_bounds", "ptr"), (0x40, "unk_40", "optr"), (0x48, "unk_48", "optr"),
        (0x50, "group_links", "ptr"), (0x58, "self_collision", "ptr"), (0x60, "bbox_min", "f32x4"),
        (0x70, "unk_70", "f32x4"), (0x80, "bbox_max", "f32x4"), (0x90, "matrix_set", "ptr"),
        (0x98, "glass_panes", "ptr"), (0xA0, "lattice", "ptr"), (0xA8, "name", "ptr"), (0xB0, "unk_b0", "u64"),
        (0xB8, "flags_b8", "u32"), (0xBC, "unk_bc", "f32x4"), (0xCC, "unk_cc", "u32"), (0xD0, "unk_d0", "f32"),
        (0xD4, "unk_d4", "u32"), (0xD8, "unk_d8", "u16"), (0xDA, "glass_pane_count", "u8"), (0xDB, "unk_db", "u8"),
        (0xDC, "unk_dc", "u32"), (0xE0, "unk_e0", "optr"), (0xE8, "vehicle_record", "ptr"),
        (0xF0, "vehicle_glass", "ptr"), (0xF8, "unk_f8", "optr"),
    ])
});

pub static ARCHETYPE: LazyLock<Schema> = LazyLock::new(|| {
    s("phArchetypeDamp", 0xD0, &[
        (0x00, "vtable", "u64"), (0x08, "unk_08", "u64"), (0x10, "type", "u32"), (0x14, "unk_14", "u32"),
        (0x18, "name", "ptr"), (0x20, "bound", "ptr"), (0x28, "type_flags", "u32"), (0x2C, "include_flags", "u32"),
        (0x30, "unk_30", "u32x4"), (0x40, "angular_inertia_mass", "f32x4"),
        (0x50, "inv_angular_inertia_mass", "f32x4"), (0x60, "gravity_maxspeed_maxang_buoyancy", "f32x4"),
        (0x70, "damping", "f32x24"),
    ])
});

const FRAG_DRAWABLE_FIELDS: &[(usize, &str, &str)] = &[
    (0x00, "vtable", "u64"), (0x08, "unk_08", "optr"), (0x10, "shader_group", "ptr"), (0x18, "skeleton", "ptr"),
    (0x20, "bsphere", "f32x4"), (0x30, "bbox_min", "f32x4"), (0x40, "bbox_max", "f32x4"), (0x50, "lod_high", "ptr"),
    (0x58, "lod_med", "ptr"), (0x60, "lod_low", "ptr"), (0x68, "lod_vlow", "ptr"), (0x70, "lod_dist", "f32x4"),
    (0x80, "render_mask", "u32x4"), (0x90, "unk_90", "optr"), (0x98, "unk_98", "u32"),
    (0x9C, "extra_skeleton_count", "u32"), (0xA0, "extra_skeletons", "ptr"), (0xA8, "name", "ptr"),
    (0xB0, "geometry_table", "ptr"), (0xB8, "level_word", "u32"), (0xBC, "unk_bc", "u32"), (0xC0, "unk_c0", "optr"),
    (0xC8, "unk_c8", "optr"), (0xD0, "unk_d0", "optr"), (0xD8, "unk_d8", "optr"), (0xE0, "unk_e0", "optr"),
    (0xE8, "unk_e8", "optr"), (0xF0, "unk_f0", "optr"), (0xF8, "unk_f8", "optr"), (0x100, "unk_100", "u32"),
];

pub static FRAG_DRAWABLE: LazyLock<Schema> = LazyLock::new(|| s("fragDrawable", 0x110, FRAG_DRAWABLE_FIELDS));

/// Size of the root drawable of a standalone wheel resource (`rim_*.zdr` / `tyre_*.zdr`).
///
/// The 1.0.2.1 title places this object with a constructor that fixes up pointer members at +0xC0, +0xC8,
/// +0xD0 and +0xD8, and every stock wheel drawable (references/1.0.2.1/wheels/*.zdr) is 0xF0 bytes, with
/// +0xC0..+0xD8 null, 0xF at +0xE0 and the next block at +0xF0. At 0xD0 bytes the page map landed at +0xD0,
/// so the title read its page counts (1 CPU, 2 GPU = 0x201) as the pointer at +0xD8 and stopped on the
/// pointer-fixup assertion when the wheel streamed in.
pub const WHEEL_DRAWABLE_SIZE: usize = 0xF0;
/// Value of the u32 at +0xE0 in every stock 1.0.2.1 wheel drawable.
pub const WHEEL_DRAWABLE_E0: i128 = 0xF;

pub static WHEEL_DRAWABLE: LazyLock<Schema> = LazyLock::new(|| {
    let mut f: Vec<(usize, &str, &str)> = FRAG_DRAWABLE_FIELDS
        .iter()
        .filter(|(o, _, _)| *o < 0xd0)
        .map(|&(o, n, t)| if o == 8 { (o, "page_map", "ptr") } else { (o, n, t) })
        .collect();
    f.extend_from_slice(&[
        (0xD0, "unk_d0", "optr"), (0xD8, "unk_d8", "optr"), (0xE0, "unk_e0", "u32"), (0xE4, "unk_e4", "u32"),
        (0xE8, "unk_e8", "u64"),
    ]);
    s("WheelDrawable", WHEEL_DRAWABLE_SIZE, &f)
});

#[cfg(test)]
mod wheel_drawable_tests {
    use super::*;

    #[test]
    fn wheel_drawable_covers_the_title_pointer_members() {
        assert_eq!(WHEEL_DRAWABLE.size, WHEEL_DRAWABLE_SIZE);
        for name in ["unk_c0", "unk_c8", "unk_d0", "unk_d8"] {
            assert!(WHEEL_DRAWABLE.idx(name).is_some(), "WheelDrawable lacks {name}");
        }
        assert!(WHEEL_DRAWABLE.idx("unk_e0").is_some());
    }
}

pub static SHADER_GROUP: LazyLock<Schema> = LazyLock::new(|| {
    s("ShaderGroup", 0x40, &[
        (0x00, "vtable", "u64"), (0x08, "texture_dict", "ptr"), (0x10, "shaders", "ptr"),
        (0x18, "shader_count", "u16"), (0x1A, "shader_capacity", "u16"), (0x20, "unk_20", "optr"),
        (0x28, "unk_28", "optr"), (0x30, "unk_30", "optr"), (0x38, "unk_38", "optr"),
    ])
});

pub static SHADER: LazyLock<Schema> = LazyLock::new(|| {
    s("Shader", 0x40, &[
        (0x00, "name_hash", "u32"), (0x04, "magic", "u32"), (0x08, "cbuffers", "ptr"), (0x10, "textures", "ptr"),
        (0x18, "unk_18", "optr"), (0x20, "descriptor", "ptr"), (0x28, "unk_28", "optr"), (0x30, "unk_30", "optr"),
        (0x38, "unk_38", "u8"), (0x39, "draw_bucket", "u8"), (0x3A, "cbuffer_size", "u16"),
        (0x3C, "bucket_mask", "u32"),
    ])
});
pub const SHADER_MAGIC: i128 = 0x6D657461;

pub static TEXTURE_REF: LazyLock<Schema> = LazyLock::new(|| {
    s("TextureRef", 0x50, &[
        (0x00, "vtable", "u64"), (0x08, "unk_08", "u32"), (0x0C, "unk_0c", "u32"), (0x10, "marker", "u16"),
        (0x12, "unk_12", "raw:14"), (0x20, "unk_20", "optr"), (0x28, "unk_28", "optr"), (0x30, "props", "ptr"),
        (0x38, "unk_38", "u32"), (0x3C, "unk_3c", "u16x2"), (0x40, "unk_40", "raw:16"),
    ])
});

pub static PROP_NODE: LazyLock<Schema> =
    LazyLock::new(|| s("TexPropNode", 0x10, &[(0x00, "next", "tptr"), (0x08, "payload", "u64")]));

pub static TEXTURE_DICT: LazyLock<Schema> = LazyLock::new(|| {
    s("TextureDictionary", 0x40, &[
        (0x00, "vtable", "u64"), (0x08, "page_map", "optr"), (0x10, "unk_10", "u64"), (0x18, "unk_18", "u32"),
        (0x1C, "unk_1c", "u32"), (0x20, "hashes", "ptr"), (0x28, "hash_count", "u16"),
        (0x2A, "hash_capacity", "u16"), (0x2C, "unk_2c", "u32"), (0x30, "textures", "ptr"),
        (0x38, "texture_count", "u16"), (0x3A, "texture_capacity", "u16"), (0x3C, "unk_3c", "u32"),
    ])
});

pub static TEXTURE_OBJECT: LazyLock<Schema> = LazyLock::new(|| {
    s("TextureObject", 0x70, &[
        (0x00, "vtable", "u64"), (0x08, "element_count", "u32"), (0x0C, "element_bytes", "u16"),
        (0x0E, "unk_0e", "u16"), (0x10, "marker", "u32"), (0x14, "unk_14", "u32"), (0x18, "data", "ptr"),
        (0x20, "unk_20", "u64"), (0x28, "view", "ptr"), (0x30, "name", "ptr"), (0x38, "width", "u16"),
        (0x3A, "height", "u16"), (0x3C, "depth", "u16"), (0x3E, "dimension", "u8"), (0x3F, "dxgi", "u8"),
        (0x40, "tile_mode", "u8"), (0x41, "unk_41", "u8"), (0x42, "mips", "u8"), (0x43, "flags", "u8"),
        (0x44, "unk_44", "u16"), (0x46, "ref_count", "u16"), (0x48, "unk_48", "u32"), (0x4C, "unk_4c", "u32"),
        (0x50, "view_data", "raw:16"), (0x60, "view_dim", "u64"), (0x68, "unk_68", "u64"),
    ])
});
pub const TEXTURE_OBJECT_VIEW_DIM: u64 = 0xFFFFFFFFFFFF0241;
pub const TEXTURE_TILE_4K_STANDARD: i128 = 5;

pub static LOD: LazyLock<Schema> = LazyLock::new(|| {
    s("Lod", 0x10, &[
        (0x00, "models", "ptr"), (0x08, "model_count", "u16"), (0x0A, "model_capacity", "u16"),
        (0x0C, "unk_0c", "u32"),
    ])
});

pub static MODEL: LazyLock<Schema> = LazyLock::new(|| {
    s("Model", 0x40, &[
        (0x00, "vtable", "u64"), (0x08, "geometries", "ptr"), (0x10, "geometry_count", "u16"),
        (0x12, "geometry_capacity", "u16"), (0x14, "palette_count", "u16"), (0x16, "unk_16", "u16"),
        (0x18, "geometry_boxes", "ptr"), (0x20, "shader_indices", "ptr"), (0x28, "bone_palette", "ptr"),
        (0x30, "palette_byte", "u8"), (0x31, "skin_flag", "u8"), (0x32, "unk_32", "u8"),
        (0x33, "matrix_index", "u8"), (0x34, "render_mask", "u8"), (0x35, "unk_35", "u8"),
        (0x36, "geometry_count2", "u16"),
    ])
});

pub static GEOMETRY: LazyLock<Schema> = LazyLock::new(|| {
    s("Geometry", 0x50, &[
        (0x00, "vtable", "u64"), (0x08, "vertex_buffer", "ptr"), (0x10, "unk_10", "optr"),
        (0x18, "unk_18", "optr"), (0x20, "unk_20", "optr"), (0x28, "unk_28", "u32"),
        (0x2C, "palette_count", "u16"), (0x2E, "unk_2e", "u16"), (0x30, "content_key", "u64"),
        (0x38, "unk_38", "u64"), (0x40, "meshlets", "ptr"), (0x48, "unk_48", "optr"),
    ])
});

pub const BUFFER_FIELDS: &[(usize, &str, &str)] = &[
    (0x00, "vtable", "u64"), (0x08, "size_words", "u32"), (0x0C, "element_size", "u16"), (0x0E, "flags", "u16"),
    (0x10, "type", "u32"), (0x14, "unk_14", "u32"), (0x18, "data", "ptr"), (0x20, "unk_20", "optr"),
    (0x28, "view", "ptr"), (0x30, "unk_30", "optr"), (0x38, "unk_38", "optr"),
];
pub static BUFFER: LazyLock<Schema> = LazyLock::new(|| s("BufferObject", 0x40, BUFFER_FIELDS));
pub const BUFFER_VERTICES: i128 = 0x1601;
pub const BUFFER_MESHLETS: i128 = 0x1380;

pub static VERTEX_BUFFER_EXT: LazyLock<Schema> = LazyLock::new(|| {
    s("VertexBufferExt", 0x10, &[(0x00, "declaration", "ptr"), (0x08, "unk_08", "optr")])
});

pub static BUFFER_VIEW: LazyLock<Schema> = LazyLock::new(|| {
    s("BufferView", 0x20, &[
        (0x00, "unk_00", "u64"), (0x08, "unk_08", "u64"), (0x10, "unk_10", "u64"), (0x18, "unk_18", "u64"),
    ])
});

pub static VERTEX_DECL: LazyLock<Schema> = LazyLock::new(|| {
    s("VertexDeclaration", 0x140, &[
        (0x00, "slot_offsets", "u32x52"), (0xD0, "slot_sizes", "u8x52"), (0x104, "slot_codes", "u8x52"),
        (0x138, "packed", "u64"),
    ])
});

pub static MESHLET_RECORD: LazyLock<Schema> = LazyLock::new(|| {
    s("MeshletRecord", 0x20, &[
        (0x00, "buffer", "ptr"), (0x08, "meshlet_count", "u16"), (0x0A, "triangle_count_lo", "u16"),
        (0x0C, "counts", "u32"), (0x10, "unk_10", "u64"), (0x18, "unk_18", "u64"),
    ])
});

pub static SKELETON: LazyLock<Schema> = LazyLock::new(|| {
    s("Skeleton", 0x80, &[
        (0x00, "vtable", "u64"), (0x08, "unk_08", "u64"), (0x10, "unk_10", "u32"), (0x14, "unk_14", "u32"),
        (0x18, "tag_capacity", "u32"), (0x1C, "tag_count", "u32"), (0x20, "tag_map", "ptr"), (0x28, "bones", "ptr"),
        (0x30, "inverse_binds", "ptr"), (0x38, "local_transforms", "ptr"), (0x40, "parents", "ptr"),
        (0x48, "name_tree", "ptr"), (0x50, "lamp_areas", "optr"), (0x58, "unk_58", "optr"),
        (0x60, "signatures", "u32x3"), (0x6C, "bone_count", "u16"), (0x6E, "bone_count2", "u16"),
        (0x70, "unk_70", "u16x2"), (0x74, "unk_74", "u32"), (0x78, "unk_78", "u64"),
    ])
});

pub static BONE: LazyLock<Schema> = LazyLock::new(|| {
    s("Bone", 0x50, &[
        (0x00, "rotation", "f32x4"), (0x10, "translation", "f32x3"), (0x1C, "name_hash", "u32"),
        (0x20, "scale", "f32x3"), (0x2C, "attach_hash", "u32"), (0x30, "name", "ptr"), (0x38, "unk_38", "optr"),
        (0x40, "flags", "u32"), (0x44, "next_sibling", "i16"), (0x46, "parent", "i16"), (0x48, "index", "u16"),
        (0x4A, "tag", "u16"), (0x4C, "mirror", "u16"), (0x4E, "unk_4e", "u16"),
    ])
});
