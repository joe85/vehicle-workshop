//! Port of rageconv/gta5/drawable.py: GTA V drawable reader (gen9 Enhanced, with legacy PC fallbacks).
//!
//! All parsed fields, including unknown ones, are kept in `extras["raw"]` dicts exactly as the Python reader
//! keeps them. `Ctx::cache` reproduces the Python `Res.once` memo (shared structures are parsed and claimed once).
use super::bounds::read_bound;
use super::names;
use super::reader::{
    astype, check_count, cols, f32_array, m4, reshape, tolist, Fields, RResult, Res, Spec,
};
use super::texture::{
    claim_pages_info, read_srv, read_texture, read_texture_dictionary, spec, TexDict,
};
use crate::hashes::{bone_tag as elf_bone_tag, joaat};
use crate::ir::{
    Bone, Bound, Drawable, Geometry, Lod, Model, Shader, ShaderParam, Skeleton, Texture,
    TextureRef, VertexData,
};
use crate::pyobj::ToValue;
use crate::value::{DType, Dict, NdArray, Value};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

fn printable_name(name: String) -> String {
    name.chars()
        .map(|c| if (' '..='~').contains(&c) { c } else { '_' })
        .collect()
}

fn bone_name(name: String, index: usize) -> String {
    let name = printable_name(name);
    if name.is_empty() {
        format!("unnamed_{index}")
    } else {
        name
    }
}

// ------------------------------------------------------------------------------------------------ specs

spec!(
    drawable_base_spec,
    "DrawableBase",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("pages_info_ptr", "ptr"),
        ("shader_group_ptr", "ptr"),
        ("skeleton_ptr", "ptr"),
        ("bs_center", "v3"),
        ("bs_radius", "f32"),
        ("bb_min", "v3"),
        ("unk_3C", "u32"),
        ("bb_max", "v3"),
        ("unk_4C", "u32"),
        ("models_high_ptr", "ptr"),
        ("models_med_ptr", "ptr"),
        ("models_low_ptr", "ptr"),
        ("models_vlow_ptr", "ptr"),
        ("lod_dist", "f32[4]"),
        ("render_mask_flags", "u32[4]"),
        ("joints_ptr", "ptr"),
        ("unk_98", "u16"),
        ("models_blocks_size", "u16"),
        ("unk_9C", "u32"),
        ("models_ptr", "ptr"),
    ]
);
spec!(
    frag_drawable_tail_spec,
    "FragDrawableTail",
    [
        ("unk_A8", "u64"),
        ("frag_matrix", "m4"),
        ("bound_ptr", "ptr"),
        ("frag_matrices_inds_ptr", "ptr"),
        ("frag_matrices_inds_count", "u16"),
        ("frag_matrices_capacity", "u16"),
        ("unk_104", "u32"),
        ("frag_matrices_ptr", "ptr"),
        ("frag_matrices_count", "u16"),
        ("unk_112", "u16"),
        ("unk_114", "u32"),
        ("unk_118", "u64"),
        ("unk_120", "u64"),
        ("unk_128", "u64"),
        ("name_ptr", "ptr"),
        ("unk_138", "u64"),
        ("unk_140", "u64"),
        ("unk_148", "u64"),
    ]
);
spec!(
    shader_group_spec,
    "ShaderGroup",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("texture_dict_ptr", "ptr"),
        ("shaders_ptr", "ptr"),
        ("shaders_count1", "u16"),
        ("shaders_count2", "u16"),
        ("unk_1C", "u32"),
        ("unk_20", "u64"),
        ("unk_28", "u64"),
        ("blocks_size", "u32"),
        ("unk_34", "u32"),
        ("unk_38", "u64"),
    ]
);
spec!(
    shader_fx_g9_spec,
    "ShaderFXG9",
    [
        ("name_hash", "u32"),
        ("preset_hash", "u32"),
        ("params_ptr", "ptr"),
        ("texture_refs_ptr", "ptr"),
        ("unknown_params_ptr", "ptr"),
        ("param_infos_ptr", "ptr"),
        ("unk_28", "u64"),
        ("unk_30", "u64"),
        ("unk_38", "u8"),
        ("render_bucket", "u8"),
        ("param_data_size", "u16"),
        ("render_bucket_mask", "u32"),
    ]
);
spec!(
    shader_fx_legacy_spec,
    "ShaderFXLegacy",
    [
        ("params_ptr", "ptr"),
        ("name_hash", "u32"),
        ("unk_0C", "u32"),
        ("param_count", "u8"),
        ("render_bucket", "u8"),
        ("unk_12", "u16"),
        ("param_size", "u16"),
        ("param_data_size", "u16"),
        ("file_name_hash", "u32"),
        ("unk_1C", "u32"),
        ("render_bucket_mask", "u32"),
        ("unk_24", "u16"),
        ("unk_26", "u8"),
        ("texture_param_count", "u8"),
        ("unk_28", "u64"),
    ]
);
spec!(
    skeleton_spec,
    "Skeleton",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("unk_08", "u64"),
        ("bone_tags_ptr", "ptr"),
        ("bone_tags_capacity", "u16"),
        ("bone_tags_count", "u16"),
        ("unk_1C", "u32"),
        ("bones_ptr", "ptr"),
        ("inv_transforms_ptr", "ptr"),
        ("transforms_ptr", "ptr"),
        ("parent_indices_ptr", "ptr"),
        ("child_indices_ptr", "ptr"),
        ("unk_48", "u64"),
        ("unk_50", "u32"),
        ("unk_54", "u32"),
        ("unk_58", "u32"),
        ("unk_5C", "u16"),
        ("bones_count", "u16"),
        ("child_indices_count", "u16"),
        ("unk_62", "u16"),
        ("unk_64", "u32"),
        ("unk_68", "u64"),
    ]
);
spec!(
    bone_spec,
    "Bone",
    [
        ("rotation", "v4"),
        ("translation", "v3"),
        ("unk_1C", "u32"),
        ("scale", "v3"),
        ("unk_2C", "f32"),
        ("next_sibling", "i16"),
        ("parent", "i16"),
        ("unk_34", "u32"),
        ("name_ptr", "ptr"),
        ("flags", "u16"),
        ("index", "i16"),
        ("tag", "u16"),
        ("index2", "i16"),
        ("unk_48", "u64"),
    ]
);
spec!(
    bone_tag_spec,
    "SkeletonBoneTag",
    [("tag", "u32"), ("index", "u32"), ("next_ptr", "ptr")]
);
spec!(
    joints_spec,
    "Joints",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("unk_08", "u64"),
        ("rot_limits_ptr", "ptr"),
        ("trans_limits_ptr", "ptr"),
        ("unk_20", "u64"),
        ("unk_28", "u64"),
        ("rot_limits_count", "u16"),
        ("trans_limits_count", "u16"),
        ("unk_34", "u16"),
        ("unk_36", "u16"),
        ("unk_38", "u64"),
    ]
);
pub const JOINT_ROT_LIMIT_SIZE: u64 = 0xC0;
pub const JOINT_TRANS_LIMIT_SIZE: u64 = 0x40;
spec!(
    model_spec,
    "DrawableModel",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("geometries_ptr", "ptr"),
        ("geometries_count1", "u16"),
        ("geometries_count2", "u16"),
        ("unk_14", "u32"),
        ("bounds_ptr", "ptr"),
        ("shader_mapping_ptr", "ptr"),
        ("skeleton_binding", "u32"),
        ("render_mask_flags", "u16"),
        ("geometries_count3", "u16"),
    ]
);
spec!(
    geometry_spec,
    "DrawableGeometry",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("unk_08", "u64"),
        ("unk_10", "u64"),
        ("vertex_buffer_ptr", "ptr"),
        ("unk_20", "u64"),
        ("unk_28", "u64"),
        ("unk_30", "u64"),
        ("index_buffer_ptr", "ptr"),
        ("unk_40", "u64"),
        ("unk_48", "u64"),
        ("unk_50", "u64"),
        ("indices_count", "u32"),
        ("triangles_count", "u32"),
        ("vertices_count", "u16"),
        ("indices_per_primitive", "u16"),
        ("unk_64", "u32"),
        ("bone_ids_ptr", "ptr"),
        ("vertex_stride", "u16"),
        ("bone_ids_count", "u16"),
        ("unk_74", "u32"),
        ("vertex_data_ptr", "ptr"),
        ("unk_80", "u64"),
        ("unk_88", "u64"),
        ("unk_90", "u64"),
    ]
);
spec!(
    vertex_buffer_g9_spec,
    "VertexBufferG9",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("vertex_count", "u32"),
        ("vertex_stride", "u16"),
        ("unk_0E", "u16"),
        ("bind_flags", "u32"),
        ("unk_14", "u32"),
        ("data_ptr", "ptr"),
        ("unk_20", "u64"),
        ("unk_28", "u64"),
        ("srv_ptr", "ptr"),
        ("decl_ptr", "ptr"),
    ]
);
spec!(
    vertex_buffer_legacy_spec,
    "VertexBufferLegacy",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("vertex_stride", "u16"),
        ("flags", "u16"),
        ("unk_0C", "u32"),
        ("data_ptr", "ptr"),
        ("vertex_count", "u32"),
        ("unk_1C", "u32"),
        ("data_ptr2", "ptr"),
        ("unk_28", "u64"),
        ("decl_ptr", "ptr"),
        ("unk_38", "u64"),
        ("unk_40", "u64"),
        ("unk_48", "u64"),
        ("unk_50", "u64"),
        ("unk_58", "u64"),
        ("unk_60", "u64"),
        ("unk_68", "u64"),
        ("unk_70", "u64"),
        ("unk_78", "u64"),
    ]
);
pub fn vertex_decl_g9_spec() -> &'static Spec {
    static S: OnceLock<Spec> = OnceLock::new();
    S.get_or_init(|| {
        Spec::sized(
            "VertexDeclarationG9",
            &[
                ("offsets", "u32[52]"),
                ("sizes", "bytes52"),
                ("types", "bytes52"),
                ("data", "u64"),
            ],
            Some(0x140),
        )
    })
}
spec!(
    vertex_decl_legacy_spec,
    "VertexDeclarationLegacy",
    [
        ("flags", "u32"),
        ("stride", "u16"),
        ("unk_06", "u8"),
        ("count", "u8"),
        ("types", "u64")
    ]
);
spec!(
    index_buffer_g9_spec,
    "IndexBufferG9",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("indices_count", "u32"),
        ("index_size", "u16"),
        ("unk_0E", "u16"),
        ("bind_flags", "u32"),
        ("unk_14", "u32"),
        ("indices_ptr", "ptr"),
        ("unk_20", "u64"),
        ("unk_28", "u64"),
        ("srv_ptr", "ptr"),
        ("unk_38", "u64"),
    ]
);
spec!(
    index_buffer_legacy_spec,
    "IndexBufferLegacy",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("indices_count", "u32"),
        ("unk_0C", "u32"),
        ("indices_ptr", "ptr"),
        ("unk_18", "u64"),
        ("unk_20", "u64"),
        ("unk_28", "u64"),
        ("unk_30", "u64"),
        ("unk_38", "u64"),
        ("unk_40", "u64"),
        ("unk_48", "u64"),
        ("unk_50", "u64"),
        ("unk_58", "u64"),
    ]
);
spec!(
    pointer_list_header_spec,
    "ResourcePointerListHeader",
    [
        ("ptr", "ptr"),
        ("count", "u16"),
        ("capacity", "u16"),
        ("unk", "u32")
    ]
);

/// RAGE vertex semantic slots used by the gen9 declaration (index = slot).
pub fn semantic(slot: usize) -> String {
    const S: [&str; 28] = [
        "POSITION",
        "POSITION1",
        "POSITION2",
        "POSITION3",
        "NORMAL",
        "NORMAL1",
        "NORMAL2",
        "NORMAL3",
        "TANGENT",
        "TANGENT1",
        "TANGENT2",
        "TANGENT3",
        "BINORMAL",
        "BINORMAL1",
        "BINORMAL2",
        "BINORMAL3",
        "BLENDWEIGHT",
        "BLENDWEIGHT1",
        "BLENDWEIGHT2",
        "BLENDWEIGHT3",
        "BLENDINDICES",
        "BLENDINDICES1",
        "BLENDINDICES2",
        "BLENDINDICES3",
        "COLOR0",
        "COLOR1",
        "COLOR2",
        "COLOR3",
    ];
    if slot < 28 {
        S[slot].to_string()
    } else {
        format!("TEXCOORD{}", slot - 28)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ElemKind {
    Float,
    R10G10B10A2,
    Unorm8,
    Uint8,
    Snorm8,
    Unorm16,
}

/// (numpy dtype, components, kind)
pub type ElemFmt = (DType, usize, ElemKind);

pub fn g9_format(code: i64) -> Option<ElemFmt> {
    use ElemKind::*;
    Some(match code {
        2 => (DType::F32, 4, Float),
        6 => (DType::F32, 3, Float),
        10 => (DType::F16, 4, Float),
        16 => (DType::F32, 2, Float),
        24 => (DType::U32, 1, R10G10B10A2),
        28 => (DType::U8, 4, Unorm8),
        30 => (DType::U8, 4, Uint8),
        34 => (DType::F16, 2, Float),
        11 => (DType::U16, 4, Unorm16),
        35 => (DType::U16, 2, Unorm16),
        31 => (DType::I8, 4, Snorm8),
        _ => return None,
    })
}

pub fn g9_format_name(code: i64) -> Option<&'static str> {
    Some(match code {
        2 => "R32G32B32A32_FLOAT",
        6 => "R32G32B32_FLOAT",
        10 => "R16G16B16A16_FLOAT",
        16 => "R32G32_FLOAT",
        24 => "R10G10B10A2_UNORM",
        28 => "R8G8B8A8_UNORM",
        30 => "R8G8B8A8_UINT",
        34 => "R16G16_FLOAT",
        11 => "R16G16B16A16_UNORM",
        35 => "R16G16_UNORM",
        31 => "R8G8B8A8_SNORM",
        _ => return None,
    })
}

fn legacy_to_slot(lci: usize) -> usize {
    [0, 16, 20, 4, 24, 25, 28, 29, 30, 31, 32, 33, 34, 35, 8, 12][lci]
}

fn legacy_type(ct: i64) -> Option<ElemFmt> {
    use ElemKind::*;
    Some(match ct {
        1 => (DType::F16, 2, Float),
        2 => (DType::F32, 1, Float),
        3 => (DType::F16, 4, Float),
        5 => (DType::F32, 2, Float),
        6 => (DType::F32, 3, Float),
        7 => (DType::F32, 4, Float),
        8 => (DType::U8, 4, Uint8),
        9 => (DType::U8, 4, Unorm8),
        10 => (DType::I8, 4, Snorm8),
        _ => return None,
    })
}

fn legacy_type_size(ct: i64) -> usize {
    match ct {
        1 | 2 | 8 | 9 | 10 => 4,
        3 | 5 => 8,
        6 => 12,
        7 => 16,
        _ => 0,
    }
}

// ------------------------------------------------------------------------------------------------ context

/// The Python `Res.cache` memo, one map per structure kind.
#[derive(Default)]
pub struct Cache {
    pub srv: HashMap<u64, Dict>,
    pub tex: HashMap<(bool, u64), Texture>,
    pub texdict: HashMap<u64, TexDict>,
    pub shadergroup: HashMap<u64, ShaderGroup>,
    pub skeleton: HashMap<u64, Skeleton>,
    pub bonetag: HashMap<u64, Dict>,
    pub joints: HashMap<u64, Value>,
    pub vdecl: HashMap<u64, Dict>,
    pub vb: HashMap<u64, Dict>,
    pub ib: HashMap<u64, Dict>,
    pub model: HashMap<u64, Model>,
    pub drawable: HashMap<(bool, u64), Drawable>,
    pub bound: HashMap<u64, Bound>,
    pub bvh: HashMap<u64, Value>,
}

pub struct Ctx {
    pub res: Res,
    pub gen9: bool,
    pub warnings: Vec<String>,
    pub cache: Cache,
}

impl Ctx {
    pub fn new(res: Res, gen9: bool) -> Ctx {
        Ctx {
            res,
            gen9,
            warnings: vec![],
            cache: Cache::default(),
        }
    }
    pub fn warn(&mut self, msg: String) {
        if !self.warnings.contains(&msg) {
            self.warnings.push(msg);
        }
    }
}

// ------------------------------------------------------------------------------------------------ shaders

#[derive(Clone, Debug, Default)]
pub struct ShaderGroup {
    pub raw: Dict,
    pub texture_dict: Option<TexDict>,
    pub shaders: Vec<Shader>,
}

pub fn read_shader_group(ctx: &mut Ctx, ptr: u64) -> RResult<ShaderGroup> {
    if let Some(g) = ctx.cache.shadergroup.get(&ptr) {
        return Ok(g.clone());
    }
    let g = ctx.res.fields(ptr, shader_group_spec(), None)?;
    let tdict = if g.u("texture_dict_ptr") != 0 {
        Some(read_texture_dictionary(
            ctx,
            g.u("texture_dict_ptr"),
            ctx.gen9,
        )?)
    } else {
        None
    };
    let n = check_count(g.int("shaders_count1"), 1024, "shader")?;
    let sptrs = if n > 0 {
        ctx.res
            .u64s(g.u("shaders_ptr"), n, Some("shader pointers"))?
    } else {
        vec![]
    };
    let mut embedded = HashSet::new();
    if let Some(td) = &tdict {
        for t in td.textures.iter().flatten() {
            if let Some(nm) = &t.name {
                if !nm.is_empty() {
                    embedded.insert(nm.to_lowercase());
                }
            }
        }
    }
    let mut shaders = vec![];
    for p in sptrs {
        shaders.push(read_shader(ctx, p, &embedded)?);
    }
    let out = ShaderGroup {
        raw: g,
        texture_dict: tdict,
        shaders,
    };
    ctx.cache.shadergroup.insert(ptr, out.clone());
    Ok(out)
}

pub fn read_shader(ctx: &mut Ctx, ptr: u64, embedded: &HashSet<String>) -> RResult<Shader> {
    if ctx.gen9 {
        let h = ctx.res.fields(ptr, shader_fx_g9_spec(), None)?;
        return read_shader_g9(ctx, h, embedded);
    }
    let h = ctx.res.fields(ptr, shader_fx_legacy_spec(), None)?;
    read_shader_legacy(ctx, h, embedded)
}

fn tex_ref(ctx: &mut Ctx, tptr: u64, embedded: &HashSet<String>) -> RResult<Option<TextureRef>> {
    if tptr == 0 {
        return Ok(None);
    }
    let t = read_texture(ctx, tptr, ctx.gen9, false)?.expect("texture");
    let name = t.name.clone();
    let has = matches!(&name, Some(n) if !n.is_empty());
    let emb = has && embedded.contains(&name.as_ref().unwrap().to_lowercase());
    let mut ex = Dict::new();
    ex.set("ptr", tptr);
    ex.set("raw", t.extras.get("raw").cloned().unwrap_or(Value::None));
    ex.set(
        "usage",
        t.extras.get("usage").cloned().unwrap_or(Value::None),
    );
    ex.set("format", t.dxgi_format);
    ex.set("width", t.width);
    ex.set("height", t.height);
    ex.set("levels", t.mip_count);
    Ok(Some(TextureRef {
        name_hash: if has {
            Some(joaat(name.as_ref().unwrap()) as i64)
        } else {
            None
        },
        name,
        key64: None,
        embedded: emb,
        extras: ex,
    }))
}

fn info_dict(hsh: u32, data: u32) -> Dict {
    let mut d = Dict::new();
    d.set("hash", hsh);
    d.set("data", data);
    d.set("type", data & 3);
    d.set("tex_index", (data >> 2) & 0xFF);
    d.set("cbuf_index", (data >> 2) & 0x3F);
    d.set("offset", (data >> 8) & 0xFFF);
    d.set("length", (data >> 20) & 0xFFF);
    d
}

fn read_shader_g9(ctx: &mut Ctx, h: Dict, embedded: &HashSet<String>) -> RResult<Shader> {
    let info_ptr = h.u("param_infos_ptr");
    let ib = ctx.res.bytes_at(info_ptr, 8, None)?;
    let (nbuf, ntex, nunk, nsmp, nparams, u0, u1, mult0) = (
        ib[0] as usize,
        ib[1] as usize,
        ib[2] as usize,
        ib[3] as usize,
        ib[4] as usize,
        ib[5],
        ib[6],
        ib[7] as usize,
    );
    let infos_raw = ctx
        .res
        .array(info_ptr + 8, DType::U32, 2 * nparams, None)?
        .to_u32();
    ctx.res
        .claim(info_ptr, (8 + 8 * nparams) as i128, "ShaderParamInfosG9")?;
    let infos: Vec<Dict> = (0..nparams)
        .map(|i| info_dict(infos_raw[2 * i], infos_raw[2 * i + 1]))
        .collect();
    let name_hash = h.u("name_hash") as u32;
    let sdef = names::shader_db().get(&name_hash);
    let sname = names::lookup(name_hash);
    let mult = mult0.max(1);
    let pptr = h.u("params_ptr");
    let buf_ptrs = if nbuf > 0 {
        ctx.res
            .u64s(pptr, nbuf * mult, Some("shader cbuffer pointers"))?
    } else {
        vec![]
    };
    let mut buffers: Vec<Vec<u8>> = vec![];
    let mut copies_identical = true;
    if nbuf > 0 {
        let p0 = buf_ptrs[0];
        let p1 = if buf_ptrs.len() > nbuf {
            buf_ptrs[nbuf]
        } else {
            0
        };
        let mut sizes: Vec<Option<i128>> = vec![];
        for i in 0..nbuf {
            let nxt = if i + 1 < buf_ptrs.len() {
                buf_ptrs[i + 1]
            } else {
                0
            };
            sizes.push(if nxt != 0 {
                Some(nxt as i128 - buf_ptrs[i] as i128)
            } else {
                None
            });
        }
        let ref_sizes = sdef
            .filter(|s| !s.buffer_sizes.is_empty() && s.buffer_sizes.len() == nbuf)
            .map(|s| s.buffer_sizes.clone());
        for i in 0..nbuf {
            let sz = match sizes[i] {
                Some(s) => s,
                None => ref_sizes.as_ref().map(|r| r[i] as i128).unwrap_or(0),
            };
            if sz < 0 {
                ctx.res.resolve(buf_ptrs[i], 0)?;
                buffers.push(vec![]);
            } else {
                buffers.push(ctx.res.bytes_at(buf_ptrs[i], sz as usize, None)?);
            }
        }
        let total: i128 = if p1 != 0 {
            (p1 as i128 - p0 as i128) * mult as i128
        } else {
            buffers.iter().map(|b| b.len() as i128).sum()
        };
        ctx.res
            .claim(p0, total, "shader cbuffer data (all copies)")?;
        if p1 != 0 {
            for k in 1..mult {
                for i in 0..nbuf {
                    let other = ctx
                        .res
                        .bytes_at(buf_ptrs[k * nbuf + i], buffers[i].len(), None)?;
                    if other != buffers[i] {
                        copies_identical = false;
                    }
                }
            }
        }
    }
    let tex_ptrs = if h.u("texture_refs_ptr") != 0 && ntex > 0 {
        ctx.res.u64s(
            h.u("texture_refs_ptr"),
            ntex * mult,
            Some("shader texture ref pointers"),
        )?
    } else {
        vec![]
    };
    let unk_data = if h.u("unknown_params_ptr") != 0 && nunk > 0 {
        ctx.res.u64s(
            h.u("unknown_params_ptr"),
            nunk * mult,
            Some("shader unknown params"),
        )?
    } else {
        vec![]
    };
    let mut samplers: Vec<u8> = vec![];
    if nsmp > 0 {
        let blen: usize = buffers.iter().map(|b| b.len()).sum();
        let sp = pptr + (nbuf * 8 * mult + blen * mult + ntex * 8 * mult + nunk * 8 * mult) as u64;
        samplers = ctx.res.bytes_at(sp, nsmp, Some("shader sampler states"))?;
    }
    let slice = |a: usize, b: usize| -> &[u64] {
        let a = a.min(tex_ptrs.len());
        let b = b.min(tex_ptrs.len());
        &tex_ptrs[a..b.max(a)]
    };
    let copies: Vec<&[u64]> = if ntex > 0 {
        (1..mult).map(|k| slice(k * ntex, (k + 1) * ntex)).collect()
    } else {
        vec![]
    };
    let first = slice(0, ntex);
    let tex_copies_state = if copies.iter().all(|c| *c == first) {
        "identical"
    } else if copies.iter().all(|c| c.iter().all(|&x| x == 0)) {
        "zero"
    } else {
        ctx.warn(format!(
            "shader {name_hash:08X}: texture pointer copies differ"
        ));
        "differ"
    };

    let mut pdefs: HashMap<u32, &names::ParamDef> = HashMap::new();
    if let Some(sd) = sdef {
        for p in &sd.params {
            pdefs.insert(joaat(&p.name), p);
        }
    }
    let mut params = vec![];
    for (slot, inf) in infos.iter().enumerate() {
        let hsh = inf.u("hash") as u32;
        let pname = names::lookup(hsh);
        let pdef = pdefs.get(&hsh);
        let mut ex = Dict::new();
        ex.set("g9_info", Value::Dict(inf.clone()));
        if let Some(pd) = pdef {
            if let Some(ln) = pd.legacy_name.as_ref().filter(|s| !s.is_empty()) {
                ex.set("legacy_name", ln.as_str());
                ex.set("legacy_hash", joaat(ln));
            }
        }
        let ty = inf.int("type");
        let ti = inf.int("tex_index") as usize;
        let (kind, value) = if ty == 0 {
            let tptr = if ti < tex_ptrs.len() { tex_ptrs[ti] } else { 0 };
            let r = tex_ref(ctx, tptr, embedded)?;
            ("texture", r.map(|r| r.to_value()).unwrap_or(Value::None))
        } else if ty == 3 {
            let cb = inf.int("cbuf_index") as usize;
            if cb >= buffers.len() {
                return Err(format!(
                    "shader param cbuffer index {cb} >= {}",
                    buffers.len()
                ));
            }
            let b = &buffers[cb];
            let (o, ln) = (inf.int("offset") as usize, inf.int("length") as usize);
            if o + ln > b.len() {
                return Err(format!(
                    "shader param {hsh:08X} outside cbuffer ({o}+{ln} > {})",
                    b.len()
                ));
            }
            let raw = b[o..o + ln].to_vec();
            let n4 = ln / 4;
            let val = NdArray {
                dtype: DType::F32,
                shape: vec![n4],
                data: raw[..n4 * 4].to_vec(),
                descr: None,
            };
            ex.set("raw", Value::Bytes(raw));
            ("value", Value::Nd(val))
        } else if ty == 2 {
            ex.set(
                "sampler_state",
                if ti < samplers.len() {
                    Value::Int(samplers[ti] as i128)
                } else {
                    Value::None
                },
            );
            ("sampler", Value::None)
        } else {
            ex.set(
                "unknown_value",
                if ti < unk_data.len() {
                    Value::Int(unk_data[ti] as i128)
                } else {
                    Value::None
                },
            );
            ("unknown", Value::None)
        };
        params.push(ShaderParam {
            name: pname,
            name_hash: hsh as i64,
            kind: kind.into(),
            value,
            slot: Some(slot as i64),
            extras: ex,
        });
    }
    let mut extras = Dict::new();
    extras.set("raw", Value::Dict(h.clone()));
    extras.set("gen9", true);
    extras.set("num_buffers", nbuf);
    extras.set("num_textures", ntex);
    extras.set("num_unknowns", nunk);
    extras.set("num_samplers", nsmp);
    extras.set("infos_unk0", u0);
    extras.set("infos_unk1", u1);
    extras.set("copies", mult);
    extras.set(
        "buffer_sizes",
        Value::List(
            buffers
                .iter()
                .map(|b| Value::Int(b.len() as i128))
                .collect(),
        ),
    );
    extras.set(
        "buffers",
        Value::List(buffers.iter().map(|b| Value::Bytes(b.clone())).collect()),
    );
    extras.set("samplers", Value::Bytes(samplers));
    extras.set("buffer_copies_identical", copies_identical);
    extras.set("texture_copies_state", tex_copies_state);
    extras.set("preset_name", names::lookup(h.u("preset_hash") as u32));
    extras.set("codewalker_def", sdef.is_some());
    if !copies_identical {
        let label = match &sname {
            Some(s) if !s.is_empty() => s.clone(),
            _ => format!("0x{name_hash:x}"),
        };
        ctx.warn(format!(
            "shader {label}: cbuffer copies differ; copy 0 used"
        ));
    }
    Ok(Shader {
        name: sname.map(names::without_snow),
        name_hash: name_hash as i64,
        params,
        draw_bucket: h.i("render_bucket"),
        render_bucket_mask: h.i("render_bucket_mask"),
        preset: sdef.and_then(|s| s.file_name.clone()),
        material: None,
        extras,
    })
}

fn read_shader_legacy(ctx: &mut Ctx, h: Dict, embedded: &HashSet<String>) -> RResult<Shader> {
    let n = h.int("param_count") as usize;
    let pptr = h.u("params_ptr");
    let hdr = ctx
        .res
        .array(pptr, DType::Void(16), n, Some("legacy shader params"))?;
    let rec = |i: usize| &hdr.data[i * 16..(i + 1) * 16];
    let data_len: u64 = (0..n).map(|i| 16 * rec(i)[0] as u64).sum();
    let hashes = ctx
        .res
        .array(
            pptr + 16 * n as u64 + data_len,
            DType::U32,
            n,
            Some("legacy shader param hashes"),
        )?
        .to_u32();
    ctx.res.claim(
        pptr,
        h.int("param_data_size"),
        "legacy shader parameter block",
    )?;
    let mut params = vec![];
    for i in 0..n {
        let r = rec(i);
        let t = r[0] as usize;
        let ptr = u64::from_le_bytes(r[8..16].try_into().unwrap());
        let hh = hashes[i];
        let mut ex = Dict::new();
        ex.set("unk1", r[1]);
        if t == 0 {
            let tr = tex_ref(ctx, ptr, embedded)?;
            params.push(ShaderParam {
                name: names::lookup(hh),
                name_hash: hh as i64,
                kind: "texture".into(),
                value: tr.map(|r| r.to_value()).unwrap_or(Value::None),
                slot: Some(i as i64),
                extras: ex,
            });
        } else {
            let val = if ptr != 0 {
                Value::Nd(ctx.res.array(ptr, DType::F32, 4 * t, None)?)
            } else {
                Value::None
            };
            params.push(ShaderParam {
                name: names::lookup(hh),
                name_hash: hh as i64,
                kind: "value".into(),
                value: val,
                slot: Some(i as i64),
                extras: ex,
            });
        }
    }
    let mut extras = Dict::new();
    extras.set("raw", Value::Dict(h.clone()));
    extras.set("gen9", false);
    Ok(Shader {
        name: names::lookup(h.u("name_hash") as u32).map(names::without_snow),
        name_hash: h.i("name_hash"),
        params,
        draw_bucket: h.i("render_bucket"),
        render_bucket_mask: h.i("render_bucket_mask"),
        preset: names::lookup(h.u("file_name_hash") as u32),
        material: None,
        extras,
    })
}

// ------------------------------------------------------------------------------------------------ skeleton

// The matrix conversion assumes a unit quaternion. Small export errors can
// otherwise look like shear when a duplicate parent is folded into a child.
// Leave invalid rotations outside the validator's unit tolerance alone.
fn bone_rotation(mut q: Vec<f64>) -> NdArray {
    let length = q.iter().map(|x| x * x).sum::<f64>().sqrt();
    let drift = (length - 1.0).abs();
    if drift > f32::EPSILON as f64 && drift <= 1e-3 {
        for component in &mut q {
            *component /= length;
        }
    }
    f32_array(&q)
}

#[test]
fn bone_rotation_corrects_export_drift_only() {
    let q = bone_rotation(vec![0.0, 0.707, 0.707, 0.0]);
    let half = std::f32::consts::FRAC_1_SQRT_2;
    assert_eq!(q.to_f32(), vec![0.0, half, half, 0.0]);
    for w in [0.0, 0.9, 1.0, 1.1] {
        let raw = vec![0.0, 0.0, 0.0, w];
        assert_eq!(bone_rotation(raw.clone()), f32_array(&raw));
    }
}

pub fn read_skeleton(ctx: &mut Ctx, ptr: u64) -> RResult<Skeleton> {
    if let Some(s) = ctx.cache.skeleton.get(&ptr) {
        return Ok(s.clone());
    }
    let s = ctx.res.fields(ptr, skeleton_spec(), None)?;
    let n = check_count(s.int("bones_count"), 4096, "bone")?;
    let bones_ptr = s.u("bones_ptr");
    let bhdr = if bones_ptr != 0 {
        Some(
            ctx.res
                .array(bones_ptr - 16, DType::U32, 4, Some("bones block header"))?,
        )
    } else {
        None
    };
    let inv = if s.u("inv_transforms_ptr") != 0 {
        Some(
            ctx.res
                .array(
                    s.u("inv_transforms_ptr"),
                    DType::F32,
                    16 * n,
                    Some("bone inverse transforms"),
                )?
                .to_f32(),
        )
    } else {
        None
    };
    let xf = if s.u("transforms_ptr") != 0 {
        Some(
            ctx.res
                .array(
                    s.u("transforms_ptr"),
                    DType::F32,
                    16 * n,
                    Some("bone transforms"),
                )?
                .to_f32(),
        )
    } else {
        None
    };
    let parents = if s.u("parent_indices_ptr") != 0 {
        Some(ctx.res.array(
            s.u("parent_indices_ptr"),
            DType::I16,
            n,
            Some("bone parent indices"),
        )?)
    } else {
        None
    };
    let child = if s.u("child_indices_ptr") != 0 {
        Some(ctx.res.array(
            s.u("child_indices_ptr"),
            DType::I16,
            s.int("child_indices_count") as usize,
            Some("bone child indices"),
        )?)
    } else {
        None
    };
    let fl = |v: &[f32]| Value::List(v.iter().map(|&x| Value::Float(x as f64)).collect());
    let mut bones = vec![];
    for i in 0..n {
        let b = ctx
            .res
            .fields(bones_ptr + (i * bone_spec().size) as u64, bone_spec(), None)?;
        let name = bone_name(
            ctx.res
                .string(b.u("name_ptr"), "bone name")?
                .unwrap_or_default(),
            i,
        );
        let mut ex = Dict::new();
        ex.set("raw", Value::Dict(b.clone()));
        ex.set("next_sibling", b.int("next_sibling"));
        ex.set("index", b.int("index"));
        if let Some(x) = &xf {
            ex.set("transform_raw", fl(&x[i * 16..(i + 1) * 16]));
        }
        if let Some(v) = &inv {
            ex.set("inverse_raw", fl(&v[i * 16..(i + 1) * 16]));
        }
        let mut ib = None;
        if let Some(v) = &inv {
            let r = &v[i * 16..(i + 1) * 16];
            let mut m = m4(r).to_f32();
            ex.set("inverse_raw_w", fl(&[r[3], r[7], r[11], r[15]]));
            m[12..16].copy_from_slice(&[0.0, 0.0, 0.0, 1.0]);
            ib = Some(NdArray::from_f32(vec![4, 4], &m));
        }
        bones.push(Bone {
            name_hash: if name.is_empty() {
                0
            } else {
                joaat(&name) as i64
            },
            tag: b.i("tag"),
            parent: b.i("parent"),
            translation: f32_array(&b.list_f("translation")),
            rotation: bone_rotation(b.list_f("rotation")),
            scale: f32_array(&b.list_f("scale")),
            flags: b.i("flags"),
            inverse_bind: ib,
            extras: ex,
            name,
        });
    }
    let mut tag_map = vec![];
    if s.u("bone_tags_ptr") != 0 {
        let cap = check_count(s.int("bone_tags_capacity"), 65536, "bone tag bucket")?;
        let bptrs = ctx
            .res
            .u64s(s.u("bone_tags_ptr"), cap, Some("bone tag buckets"))?;
        for (bucket, p0) in bptrs.into_iter().enumerate() {
            let mut p = p0;
            let mut seen = 0;
            while p != 0 {
                let t = match ctx.cache.bonetag.get(&p) {
                    Some(t) => t.clone(),
                    None => {
                        let t = ctx.res.fields(p, bone_tag_spec(), None)?;
                        ctx.cache.bonetag.insert(p, t.clone());
                        t
                    }
                };
                tag_map.push(Value::Tuple(vec![
                    Value::Int(bucket as i128),
                    Value::Int(t.int("tag")),
                    Value::Int(t.int("index")),
                ]));
                p = t.u("next_ptr");
                seen += 1;
                if seen > 4096 {
                    return Err("bone tag chain loop".into());
                }
            }
        }
    }
    let matches = bones
        .iter()
        .filter(|b| !b.name.is_empty() && elf_bone_tag(&b.name) as i64 == b.tag)
        .count();
    let mut ex = Dict::new();
    ex.set("raw", Value::Dict(s));
    ex.set(
        "bones_header",
        bhdr.map(|a| tolist(&a)).unwrap_or(Value::None),
    );
    ex.set(
        "parent_indices",
        parents.map(|a| tolist(&a)).unwrap_or(Value::None),
    );
    ex.set(
        "child_indices",
        child.map(|a| tolist(&a)).unwrap_or(Value::None),
    );
    ex.set("tag_table", Value::List(tag_map));
    ex.set("elf_tag_formula_matches", matches);
    let sk = Skeleton { bones, extras: ex };
    ctx.cache.skeleton.insert(ptr, sk.clone());
    Ok(sk)
}

fn f32s_at(raw: &[u8], byte: usize, n: usize) -> Value {
    Value::List(
        (0..n)
            .map(|i| {
                let o = byte + 4 * i;
                Value::Float(f32::from_le_bytes(raw[o..o + 4].try_into().unwrap()) as f64)
            })
            .collect(),
    )
}

pub fn read_joints(ctx: &mut Ctx, ptr: u64) -> RResult<Value> {
    if let Some(j) = ctx.cache.joints.get(&ptr) {
        return Ok(j.clone());
    }
    let j = ctx.res.fields(ptr, joints_spec(), None)?;
    let mut rots = vec![];
    for i in 0..j.int("rot_limits_count") as u64 {
        let p = j.u("rot_limits_ptr") + i * JOINT_ROT_LIMIT_SIZE;
        let raw = ctx.res.bytes_at(
            p,
            JOINT_ROT_LIMIT_SIZE as usize,
            Some("joint rotation limit"),
        )?;
        let mut d = Dict::new();
        d.set("bone_id", u16::from_le_bytes([raw[8], raw[9]]));
        d.set("unk_0A", u16::from_le_bytes([raw[10], raw[11]]));
        d.set("min", f32s_at(&raw, 0x5C, 3));
        d.set("max", f32s_at(&raw, 0x68, 3));
        d.set("raw", Value::Bytes(raw));
        rots.push(Value::Dict(d));
    }
    let mut trans = vec![];
    for i in 0..j.int("trans_limits_count") as u64 {
        let p = j.u("trans_limits_ptr") + i * JOINT_TRANS_LIMIT_SIZE;
        let raw = ctx.res.bytes_at(
            p,
            JOINT_TRANS_LIMIT_SIZE as usize,
            Some("joint translation limit"),
        )?;
        let mut d = Dict::new();
        d.set(
            "bone_id",
            u32::from_le_bytes(raw[8..12].try_into().unwrap()),
        );
        d.set("min", f32s_at(&raw, 32, 3));
        d.set("max", f32s_at(&raw, 48, 3));
        d.set("raw", Value::Bytes(raw));
        trans.push(Value::Dict(d));
    }
    let mut out = Dict::new();
    out.set("raw", Value::Dict(j));
    out.set("rotation_limits", Value::List(rots));
    out.set("translation_limits", Value::List(trans));
    let v = Value::Dict(out);
    ctx.cache.joints.insert(ptr, v.clone());
    Ok(v)
}

// ------------------------------------------------------------------------------------------------ geometry

/// `_decode_elem`: n elements of `fmt` at `off` with `stride` -> (n, comps) array.
pub fn decode_elem(raw: &[u8], off: usize, stride: usize, n: usize, fmt: ElemFmt) -> NdArray {
    let (dt, comps, kind) = fmt;
    let width = dt.size() * comps;
    let mut data = Vec::with_capacity(n * width);
    for i in 0..n {
        let s = off + i * stride;
        data.extend_from_slice(&raw[s..s + width]);
    }
    let arr = NdArray {
        dtype: dt,
        shape: vec![n, comps],
        data,
        descr: None,
    };
    match kind {
        ElemKind::Float => astype(&arr, DType::F32),
        ElemKind::R10G10B10A2 => {
            let v = arr.to_u32();
            let mut out = Vec::with_capacity(n * 4);
            for x in v {
                out.push(((x & 1023) as f64 / 1023.0) as f32);
                out.push((((x >> 10) & 1023) as f64 / 1023.0) as f32);
                out.push((((x >> 20) & 1023) as f64 / 1023.0) as f32);
                out.push(((x >> 30) as f64 / 3.0) as f32);
            }
            NdArray::from_f32(vec![n, 4], &out)
        }
        ElemKind::Unorm16 => {
            let v: Vec<f32> = arr
                .to_u16()
                .into_iter()
                .map(|x| (x as f64 / 65535.0) as f32)
                .collect();
            NdArray::from_f32(vec![n, comps], &v)
        }
        _ => arr,
    }
}

/// Decode an interleaved vertex buffer described by a gen9 (or legacy) declaration.
pub fn decode_vertices(
    ctx: &mut Ctx,
    decl: &Dict,
    raw: &[u8],
    n: usize,
    stride: usize,
) -> RResult<(VertexData, Vec<Value>)> {
    let g9 = decl.get("kind").and_then(|v| v.as_str()) == Some("g9");
    let mut elems: Vec<(usize, usize, i64, Option<ElemFmt>)> = vec![];
    if g9 {
        let types = decl.list_i("types");
        let sizes = decl.list_i("sizes");
        let offsets = decl.list_i("offsets");
        for slot in 0..52 {
            let t = types[slot] as i64;
            if t == 0 {
                continue;
            }
            if sizes[slot] != 0 && sizes[slot] != stride as i128 {
                ctx.warn(format!(
                    "vertex element slot {slot} stride {} != vertex stride {stride}",
                    sizes[slot]
                ));
            }
            elems.push((slot, offsets[slot] as usize, t, g9_format(t)));
        }
    } else {
        let flags = decl.int("flags");
        let types = decl.int("types");
        let mut off = 0;
        for lci in 0..16 {
            if (flags >> lci) & 1 == 0 {
                continue;
            }
            let ct = ((types >> (4 * lci)) & 0xF) as i64;
            elems.push((legacy_to_slot(lci), off, ct, legacy_type(ct)));
            off += legacy_type_size(ct);
        }
    }
    let mut vd = VertexData {
        positions: NdArray::from_f32(vec![n, 3], &vec![0f32; n * 3]),
        ..Default::default()
    };
    let mut layout = vec![];
    let mut have_pos = false;
    for (slot, off, code, fmt) in elems {
        let sem = semantic(slot);
        let mut entry = Dict::new();
        entry.set("slot", slot);
        entry.set("semantic", sem.as_str());
        entry.set("offset", off);
        entry.set("format", code);
        entry.set(
            "format_name",
            if g9 {
                g9_format_name(code)
                    .map(String::from)
                    .unwrap_or(code.to_string())
            } else {
                format!("legacy{code}")
            },
        );
        layout.push(Value::Dict(entry));
        let Some(fmt) = fmt else {
            ctx.warn(format!("unknown vertex format {code} for {sem}; kept raw"));
            vd.extra_streams.insert(
                sem.clone(),
                decode_elem(raw, off, stride, n, (DType::U8, 4, ElemKind::Uint8)),
            );
            continue;
        };
        let arr = decode_elem(raw, off, stride, n, fmt);
        if sem == "POSITION" {
            vd.positions = astype(&cols(&arr, 3), DType::F32);
            have_pos = true;
        } else if sem == "NORMAL" {
            vd.normals = Some(astype(&cols(&arr, 3), DType::F32));
        } else if sem == "TANGENT" {
            if arr.shape[1] == 4 {
                vd.tangents = Some(astype(&arr, DType::F32));
            } else {
                vd.extra_streams.insert(sem.clone(), arr);
            }
        } else if sem.starts_with("TANGENT") || sem.starts_with("BINORMAL") {
            vd.extra_tangents.insert(sem.to_lowercase(), arr);
        } else if sem == "BLENDWEIGHT" {
            vd.blend_weights = Some(astype(&arr, DType::U8));
        } else if sem == "BLENDINDICES" {
            vd.blend_indices = Some(astype(&arr, DType::U16));
        } else if let Some(c) = sem.strip_prefix("COLOR") {
            let ch: usize = c.parse().unwrap();
            while vd.colors.len() < ch {
                vd.colors.push(None);
            }
            if fmt.2 == ElemKind::Unorm8 {
                vd.colors.push(Some(astype(&arr, DType::U8)));
            } else {
                vd.colors.push(Some(arr));
                ctx.warn(format!("{sem} has non-unorm8 format {code}"));
            }
        } else if let Some(c) = sem.strip_prefix("TEXCOORD") {
            let ch: usize = c.parse().unwrap();
            while vd.uvs.len() < ch {
                vd.uvs.push(None);
            }
            vd.uvs.push(Some(astype(&cols(&arr, 2), DType::F32)));
            if arr.shape[1] > 2 {
                vd.extra_streams.insert(format!("{sem}_full"), arr);
            }
        } else {
            vd.extra_streams.insert(sem.clone(), arr);
        }
    }
    if !have_pos {
        return Err("vertex declaration has no POSITION".into());
    }
    Ok((vd, layout))
}

pub fn read_vertex_decl(ctx: &mut Ctx, ptr: u64) -> RResult<Dict> {
    if let Some(d) = ctx.cache.vdecl.get(&ptr) {
        return Ok(d.clone());
    }
    let out = if ctx.gen9 {
        let d = ctx.res.fields(ptr, vertex_decl_g9_spec(), None)?;
        let data = d.u("data");
        let bl = |k: &str| Value::List(d.bytes(k).iter().map(|&b| Value::Int(b as i128)).collect());
        let mut o = Dict::new();
        o.set("kind", "g9");
        o.set("offsets", d.get("offsets").unwrap().clone());
        o.set("sizes", bl("sizes"));
        o.set("types", bl("types"));
        o.set("data", data);
        o.set("soa", data & 1 != 0);
        o.set("flag", (data >> 1) & 1 != 0);
        o.set("vertex_size", (data >> 2) & 0xFF);
        o.set("vertex_count", (data >> 10) & 0x3FFFFF);
        o.set("data_high", data >> 32);
        o.set("_ptr", ptr);
        o
    } else {
        let mut d = ctx.res.fields(ptr, vertex_decl_legacy_spec(), None)?;
        d.set("kind", "legacy");
        d
    };
    ctx.cache.vdecl.insert(ptr, out.clone());
    Ok(out)
}

fn once_fields(ctx: &mut Ctx, which: u8, ptr: u64, spec: &Spec) -> RResult<Dict> {
    let map = if which == 0 {
        &ctx.cache.vb
    } else {
        &ctx.cache.ib
    };
    if let Some(d) = map.get(&ptr) {
        return Ok(d.clone());
    }
    let d = ctx.res.fields(ptr, spec, None)?;
    let map = if which == 0 {
        &mut ctx.cache.vb
    } else {
        &mut ctx.cache.ib
    };
    map.insert(ptr, d.clone());
    Ok(d)
}

pub fn read_geometry(ctx: &mut Ctx, ptr: u64) -> RResult<(Geometry, Dict)> {
    let g = ctx.res.fields(ptr, geometry_spec(), None)?;
    let bone_ids = if g.u("bone_ids_ptr") != 0 {
        Some(ctx.res.array(
            g.u("bone_ids_ptr"),
            DType::U16,
            g.int("bone_ids_count") as usize,
            Some("geometry bone ids"),
        )?)
    } else {
        None
    };
    let vbp = g.u("vertex_buffer_ptr");
    if vbp == 0 {
        return Err("geometry without vertex buffer".into());
    }
    let (vb, decl, srv) = if ctx.gen9 {
        let vb = once_fields(ctx, 0, vbp, vertex_buffer_g9_spec())?;
        let decl = read_vertex_decl(ctx, vb.u("decl_ptr"))?;
        let srv = read_srv(ctx, vb.u("srv_ptr"))?;
        (vb, decl, srv)
    } else {
        let vb = once_fields(ctx, 0, vbp, vertex_buffer_legacy_spec())?;
        let decl = read_vertex_decl(ctx, vb.u("decl_ptr"))?;
        (vb, decl, None)
    };
    let n = check_count(vb.int("vertex_count"), 1 << 22, "vertex")?;
    let stride = vb.int("vertex_stride") as usize;
    if decl.get("kind").and_then(|v| v.as_str()) == Some("g9") {
        let vs = decl.int("vertex_size");
        if vs != 0 && vs != stride as i128 {
            ctx.warn(format!("vertex decl size {vs} != buffer stride {stride}"));
        }
    }
    let raw = ctx
        .res
        .bytes_at(vb.u("data_ptr"), n * stride, Some("vertex data"))?;
    let (vd, layout) = decode_vertices(ctx, &decl, &raw, n, stride)?;
    let ibp = g.u("index_buffer_ptr");
    let (ib, isz, ib_srv) = if ctx.gen9 {
        let ib = once_fields(ctx, 1, ibp, index_buffer_g9_spec())?;
        let isz = if ib.int("index_size") != 0 {
            ib.int("index_size")
        } else {
            2
        };
        let s = read_srv(ctx, ib.u("srv_ptr"))?;
        (ib, isz, s)
    } else {
        (
            once_fields(ctx, 1, ibp, index_buffer_legacy_spec())?,
            2,
            None,
        )
    };
    if isz != 2 && isz != 4 {
        return Err(format!("index size {isz}"));
    }
    let ni = check_count(ib.int("indices_count"), 1 << 24, "index")?;
    let idx = ctx.res.array(
        ib.u("indices_ptr"),
        if isz == 2 { DType::U16 } else { DType::U32 },
        ni,
        Some("index data"),
    )?;
    let idx = astype(&idx, DType::U32);
    if ni % 3 != 0 {
        return Err(format!("index count {ni} not a multiple of 3"));
    }
    let tris = reshape(idx, vec![ni / 3, 3]);
    if ni > 0 {
        let mx = tris.to_u32().into_iter().max().unwrap();
        if mx as usize >= n {
            return Err(format!("index {mx} >= vertex count {n}"));
        }
    }
    if g.int("indices_count") != ni as i128 {
        ctx.warn(format!(
            "geometry index count {} != index buffer {ni}",
            g.int("indices_count")
        ));
    }
    let mut ex = Dict::new();
    ex.set("raw", Value::Dict(g.clone()));
    ex.set("vertex_buffer", Value::Dict(vb));
    ex.set("index_buffer", Value::Dict(ib));
    ex.set("vertex_decl", Value::Dict(decl));
    ex.set("vertex_layout", Value::List(layout));
    ex.set("vertex_srv", srv.map(Value::Dict).unwrap_or(Value::None));
    ex.set("index_srv", ib_srv.map(Value::Dict).unwrap_or(Value::None));
    ex.set("raw_vertex_bytes", Value::Bytes(raw));
    ex.set("vertex_stride", stride);
    ex.set("index_size", isz);
    let geom = Geometry {
        vertices: vd,
        indices: tris,
        shader_index: 0,
        bone_palette: bone_ids.map(|b| b.to_u16().into_iter().map(|x| x as i64).collect()),
        aabb_min: None,
        aabb_max: None,
        encoded: None,
        extras: ex,
    };
    Ok((geom, g))
}

pub fn read_model(ctx: &mut Ctx, ptr: u64) -> RResult<Model> {
    if let Some(m) = ctx.cache.model.get(&ptr) {
        return Ok(m.clone());
    }
    let m = ctx.res.fields(ptr, model_spec(), None)?;
    let n = check_count(m.int("geometries_count1"), 1024, "geometry")?;
    let mapping = if n > 0 {
        ctx.res
            .array(
                m.u("shader_mapping_ptr"),
                DType::U16,
                n,
                Some("model shader mapping"),
            )?
            .to_u16()
    } else {
        vec![]
    };
    let gptrs = if n > 0 {
        ctx.res
            .u64s(m.u("geometries_ptr"), n, Some("model geometry pointers"))?
    } else {
        vec![]
    };
    let nb = if n > 1 { n + 1 } else { n };
    let aabbs = if m.u("bounds_ptr") != 0 && nb > 0 {
        Some(
            ctx.res
                .array(m.u("bounds_ptr"), DType::F32, 8 * nb, Some("model AABBs"))?
                .to_f32(),
        )
    } else {
        None
    };
    let mut geoms = vec![];
    for (i, gp) in gptrs.into_iter().enumerate() {
        let (mut geom, _) = read_geometry(ctx, gp)?;
        geom.shader_index = mapping[i] as i64;
        if let Some(a) = &aabbs {
            let r = if nb > 1 { i + 1 } else { 0 };
            let a = &a[r * 8..r * 8 + 8];
            geom.extras
                .set("aabb_min", Value::Nd(NdArray::from_f32(vec![3], &a[0..3])));
            geom.extras
                .set("aabb_max", Value::Nd(NdArray::from_f32(vec![3], &a[4..7])));
            geom.extras.set(
                "aabb_w",
                Value::Tuple(vec![Value::Float(a[3] as f64), Value::Float(a[7] as f64)]),
            );
        }
        geoms.push(geom);
    }
    let sb = m.int("skeleton_binding");
    let rm = m.int("render_mask_flags");
    let mut ex = Dict::new();
    ex.set("raw", Value::Dict(m.clone()));
    ex.set("skeleton_binding", sb);
    ex.set("has_skin", (sb >> 8) & 0xFF);
    ex.set("bind_unk_lo", sb & 0xFF);
    ex.set("bind_unk_2", (sb >> 16) & 0xFF);
    ex.set("flags", (rm >> 8) & 0xFF);
    if let Some(a) = &aabbs {
        if nb > 1 {
            ex.set("aabb_min", Value::Nd(NdArray::from_f32(vec![3], &a[0..3])));
            ex.set("aabb_max", Value::Nd(NdArray::from_f32(vec![3], &a[4..7])));
        }
    }
    let model = Model {
        geometries: geoms,
        bone_index: ((sb >> 24) & 0xFF) as i64,
        skinned: (sb >> 8) & 0xFF != 0,
        render_mask: (rm & 0xFF) as i64,
        extras: ex,
    };
    ctx.cache.model.insert(ptr, model.clone());
    Ok(model)
}

pub fn read_model_list(ctx: &mut Ctx, hdr_ptr: u64) -> RResult<(Vec<Model>, Dict)> {
    let hdr = ctx.res.fields(hdr_ptr, pointer_list_header_spec(), None)?;
    let cap = check_count(hdr.int("capacity"), 1024, "model")?;
    let ptrs = if cap > 0 {
        ctx.res.u64s(hdr.u("ptr"), cap, Some("model pointers"))?
    } else {
        vec![]
    };
    let cnt = (hdr.int("count") as usize).min(ptrs.len());
    let mut models = vec![];
    for &p in &ptrs[..cnt] {
        if p != 0 {
            models.push(read_model(ctx, p)?);
        }
    }
    Ok((models, hdr))
}

// ------------------------------------------------------------------------------------------------ drawable

pub fn read_drawable(
    ctx: &mut Ctx,
    ptr: u64,
    frag: bool,
    parent: Option<&Drawable>,
) -> RResult<Drawable> {
    if let Some(d) = ctx.cache.drawable.get(&(frag, ptr)) {
        return Ok(d.clone());
    }
    let d = read_drawable_inner(ctx, ptr, frag, parent)?;
    ctx.cache.drawable.insert((frag, ptr), d.clone());
    Ok(d)
}

/// Python mutates a memoised drawable in place (`d.extras[...] = ...`); keep the memo in step.
pub fn update_drawable_cache(ctx: &mut Ctx, ptr: u64, frag: bool, d: &Drawable) {
    ctx.cache.drawable.insert((frag, ptr), d.clone());
}

fn read_drawable_inner(
    ctx: &mut Ctx,
    ptr: u64,
    frag: bool,
    parent: Option<&Drawable>,
) -> RResult<Drawable> {
    let d = ctx.res.fields(ptr, drawable_base_spec(), None)?;
    let tail = if frag {
        Some(ctx.res.fields(
            ptr + drawable_base_spec().size as u64,
            frag_drawable_tail_spec(),
            None,
        )?)
    } else {
        None
    };
    claim_pages_info(&mut ctx.res, d.u("pages_info_ptr"))?;
    let mut shaders = vec![];
    let mut emb_tex = vec![];
    let mut sg = None;
    if d.u("shader_group_ptr") != 0 {
        let g = read_shader_group(ctx, d.u("shader_group_ptr"))?;
        shaders = g.shaders.clone();
        if let Some(td) = &g.texture_dict {
            emb_tex = td.textures.iter().flatten().cloned().collect();
        }
        sg = Some(g);
    } else if let Some(p) = parent {
        shaders = p.shaders.clone();
    }
    let skel = if d.u("skeleton_ptr") != 0 {
        Some(read_skeleton(ctx, d.u("skeleton_ptr"))?)
    } else {
        None
    };
    let joints = if d.u("joints_ptr") != 0 {
        Some(read_joints(ctx, d.u("joints_ptr"))?)
    } else {
        None
    };
    let lod_dist = d.list_f("lod_dist");
    let rmf = d.list_i("render_mask_flags");
    let mut lods = vec![];
    let mut lod_hdrs = vec![];
    for (li, key) in [
        "models_high_ptr",
        "models_med_ptr",
        "models_low_ptr",
        "models_vlow_ptr",
    ]
    .iter()
    .enumerate()
    {
        if d.u(key) != 0 {
            let (models, hdr) = read_model_list(ctx, d.u(key))?;
            lods.push(Some(Lod {
                models,
                distance: lod_dist[li],
                render_bucket_mask: rmf[li] as i64,
            }));
            lod_hdrs.push(Value::Dict(hdr));
        } else {
            lods.push(None);
            lod_hdrs.push(Value::None);
        }
    }
    let mut name = None;
    let mut extras = Dict::new();
    extras.set("raw", Value::Dict(d.clone()));
    extras.set("lod_list_headers", Value::List(lod_hdrs));
    extras.set("joints", joints.unwrap_or(Value::None));
    extras.set(
        "shader_group",
        sg.as_ref()
            .map(|g| Value::Dict(g.raw.clone()))
            .unwrap_or(Value::None),
    );
    extras.set(
        "texture_dict_raw",
        sg.as_ref()
            .and_then(|g| g.texture_dict.as_ref())
            .map(|t| Value::Dict(t.raw.clone()))
            .unwrap_or(Value::None),
    );
    extras.set(
        "inherits_shaders",
        d.u("shader_group_ptr") == 0 && parent.is_some(),
    );
    extras.set(
        "render_mask_flags",
        d.get("render_mask_flags").unwrap().clone(),
    );
    if let Some(tail) = tail {
        name = ctx.res.string(tail.u("name_ptr"), "drawable name")?;
        extras.set("frag_raw", Value::Dict(tail.clone()));
        let fm: Vec<f32> = tail
            .list_f("frag_matrix")
            .iter()
            .map(|&x| x as f32)
            .collect();
        extras.set("frag_matrix", Value::Nd(m4(&fm)));
        if tail.u("frag_matrices_ptr") != 0 {
            let cap = check_count(tail.int("frag_matrices_capacity"), 4096, "frag matrix")?;
            let mats = ctx
                .res
                .array(
                    tail.u("frag_matrices_ptr"),
                    DType::F32,
                    16 * cap,
                    Some("frag matrices"),
                )?
                .to_f32();
            extras.set(
                "frag_matrices",
                Value::List(
                    (0..cap)
                        .map(|i| Value::Nd(m4(&mats[i * 16..i * 16 + 16])))
                        .collect(),
                ),
            );
        }
        if tail.u("frag_matrices_inds_ptr") != 0 {
            let a = ctx.res.array(
                tail.u("frag_matrices_inds_ptr"),
                DType::U64,
                tail.int("frag_matrices_inds_count") as usize,
                Some("frag matrix ids"),
            )?;
            extras.set("frag_matrices_inds", tolist(&a));
        }
        if tail.u("bound_ptr") != 0 {
            let b = read_bound(ctx, tail.u("bound_ptr"))?;
            extras.set("bound", b.map(|b| b.to_value()).unwrap_or(Value::None));
        }
    }
    if skel.is_none() && parent.map(|p| p.skeleton.is_some()).unwrap_or(false) {
        extras.set("inherits_skeleton", true);
    }
    let mut bs = d.list_f("bs_center");
    bs.push(d.f("bs_radius"));
    Ok(Drawable {
        name,
        shaders,
        lods,
        skeleton: skel,
        bounding_sphere: Some(f32_array(&bs)),
        bbox_min: Some(f32_array(&d.list_f("bb_min"))),
        bbox_max: Some(f32_array(&d.list_f("bb_max"))),
        embedded_textures: emb_tex,
        unknown: vec![],
        extras,
    })
}

#[cfg(test)]
mod printable_name_tests {
    use super::{bone_name, printable_name};

    #[test]
    fn bone_names_become_printable() {
        assert_eq!(printable_name("chassis".into()), "chassis");
        assert_eq!(printable_name("wheel_lf".into()), "wheel_lf");
        assert_eq!(printable_name("name\u{1}bad".into()), "name_bad");
        assert_eq!(printable_name("x\u{7f}y".into()), "x_y");
        assert_eq!(bone_name(String::new(), 45), "unnamed_45");
        assert_eq!(bone_name("\u{1}\u{2}".into(), 7), "__");
        assert_eq!(bone_name("chassis".into(), 0), "chassis");
    }
}
