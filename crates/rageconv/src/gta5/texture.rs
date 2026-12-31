//! Port of rageconv/gta5/texture.py: GTA V texture dictionary / texture reader (gen9 Enhanced and legacy PC).
use super::drawable::Ctx;
use super::reader::{check_count, Fields, RResult, Res};
use crate::hashes::joaat;
use crate::ir::Texture;
use crate::value::{DType, Dict, Value};

macro_rules! spec {
    ($fn:ident, $name:literal, [$(($n:literal, $c:literal)),* $(,)?]) => {
        pub fn $fn() -> &'static $crate::gta5::reader::Spec {
            static S: std::sync::OnceLock<$crate::gta5::reader::Spec> = std::sync::OnceLock::new();
            S.get_or_init(|| $crate::gta5::reader::Spec::new($name, &[$(($n, $c)),*]))
        }
    };
}
pub(crate) use spec;

spec!(
    texdict_spec,
    "TextureDictionary",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("pages_info_ptr", "ptr"),
        ("unk_10", "u32"),
        ("unk_14", "u32"),
        ("unk_18", "u32"),
        ("unk_1C", "u32"),
        ("hashes_ptr", "ptr"),
        ("hashes_count", "u16"),
        ("hashes_capacity", "u16"),
        ("unk_2C", "u32"),
        ("textures_ptr", "ptr"),
        ("textures_count", "u16"),
        ("textures_capacity", "u16"),
        ("unk_3C", "u32"),
    ]
);

spec!(
    tex_g9_spec,
    "TextureG9",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("block_count", "u32"),
        ("block_stride", "u32"),
        ("flags", "u32"),
        ("unk_14", "u32"),
        ("width", "u16"),
        ("height", "u16"),
        ("depth", "u16"),
        ("dimension", "u8"),
        ("format", "u8"),
        ("tile_mode", "u8"),
        ("aa_type", "u8"),
        ("levels", "u8"),
        ("unk_23", "u8"),
        ("unk_24", "u8"),
        ("unk_25", "u8"),
        ("usage_count", "u16"),
        ("name_ptr", "ptr"),
        ("srv_ptr", "ptr"),
        ("data_ptr", "ptr"),
        ("usage_data", "u32"),
        ("unk_44", "u32"),
        ("unk_48", "u64"),
    ]
);
spec!(
    tex_g9_tail_spec,
    "TextureG9Tail",
    [
        ("unk_50", "u64"),
        ("srv_vft", "u64"),
        ("srv_unk_08", "u64"),
        ("srv_dimension", "u16"),
        ("srv_unk_12", "u16"),
        ("srv_unk_14", "u32"),
        ("srv_unk_18", "u64"),
        ("unk_78", "u64"),
    ]
);
spec!(
    srv_g9_spec,
    "ShaderResourceViewG9",
    [
        ("vft", "u64"),
        ("unk_08", "u64"),
        ("dimension", "u16"),
        ("unk_12", "u16"),
        ("unk_14", "u32"),
        ("unk_18", "u64"),
    ]
);
spec!(
    tex_legacy_spec,
    "TextureLegacy",
    [
        ("vft", "u32"),
        ("unk_04", "u32"),
        ("unk_08", "u32"),
        ("unk_0C", "u32"),
        ("unk_10", "u32"),
        ("unk_14", "u32"),
        ("unk_18", "u32"),
        ("unk_1C", "u32"),
        ("unk_20", "u32"),
        ("unk_24", "u32"),
        ("name_ptr", "ptr"),
        ("unk_30", "u16"),
        ("unk_32", "u16"),
        ("unk_34", "u32"),
        ("unk_38", "u32"),
        ("unk_3C", "u32"),
        ("usage_data", "u32"),
        ("unk_44", "u32"),
        ("extra_flags", "u32"),
        ("unk_4C", "u32"),
    ]
);
spec!(
    tex_legacy_tail_spec,
    "TextureLegacyTail",
    [
        ("width", "u16"),
        ("height", "u16"),
        ("depth", "u16"),
        ("stride", "u16"),
        ("d3d_format", "u32"),
        ("unk_5C", "u8"),
        ("levels", "u8"),
        ("unk_5E", "u16"),
        ("unk_60", "u32"),
        ("unk_64", "u32"),
        ("unk_68", "u32"),
        ("unk_6C", "u32"),
        ("data_ptr", "ptr"),
        ("unk_78", "u32"),
        ("unk_7C", "u32"),
        ("unk_80", "u32"),
        ("unk_84", "u32"),
        ("unk_88", "u32"),
        ("unk_8C", "u32"),
    ]
);

/// DXGI format -> (block dimension, bytes per block, name).
pub fn dxgi_info(fmt: i64) -> Option<(i64, i64, &'static str)> {
    Some(match fmt {
        2 => (1, 16, "R32G32B32A32_FLOAT"),
        10 => (1, 8, "R16G16B16A16_FLOAT"),
        11 => (1, 8, "R16G16B16A16_UNORM"),
        16 => (1, 8, "R32G32_FLOAT"),
        24 => (1, 4, "R10G10B10A2_UNORM"),
        26 => (1, 4, "R11G11B10_FLOAT"),
        28 => (1, 4, "R8G8B8A8_UNORM"),
        29 => (1, 4, "R8G8B8A8_UNORM_SRGB"),
        34 => (1, 4, "R16G16_FLOAT"),
        35 => (1, 4, "R16G16_UNORM"),
        41 => (1, 4, "R32_FLOAT"),
        49 => (1, 2, "R8G8_UNORM"),
        54 => (1, 2, "R16_FLOAT"),
        56 => (1, 2, "R16_UNORM"),
        61 => (1, 1, "R8_UNORM"),
        65 => (1, 1, "A8_UNORM"),
        71 => (4, 8, "BC1_UNORM"),
        72 => (4, 8, "BC1_UNORM_SRGB"),
        74 => (4, 16, "BC2_UNORM"),
        75 => (4, 16, "BC2_UNORM_SRGB"),
        77 => (4, 16, "BC3_UNORM"),
        78 => (4, 16, "BC3_UNORM_SRGB"),
        80 => (4, 8, "BC4_UNORM"),
        81 => (4, 8, "BC4_SNORM"),
        83 => (4, 16, "BC5_UNORM"),
        84 => (4, 16, "BC5_SNORM"),
        85 => (1, 2, "B5G6R5_UNORM"),
        86 => (1, 2, "B5G5R5A1_UNORM"),
        87 => (1, 4, "B8G8R8A8_UNORM"),
        91 => (1, 4, "B8G8R8A8_UNORM_SRGB"),
        95 => (4, 16, "BC6H_UF16"),
        96 => (4, 16, "BC6H_SF16"),
        98 => (4, 16, "BC7_UNORM"),
        99 => (4, 16, "BC7_UNORM_SRGB"),
        115 => (1, 2, "B4G4R4A4_UNORM"),
        _ => return None,
    })
}

fn normalize_legacy_xrgb(bytes: &mut [u8]) {
    for pixel in bytes.chunks_exact_mut(4) {
        pixel[3] = 255;
    }
}

#[test]
fn xrgb_padding_is_not_alpha() {
    assert_eq!(legacy_d3d_to_dxgi(22), 87);
    let mut pixels = [10, 20, 30, 0, 12, 25, 70, 126];
    normalize_legacy_xrgb(&mut pixels);
    assert_eq!(pixels, [10, 20, 30, 255, 12, 25, 70, 255]);
}

/// legacy D3D9 FOURCC/enum -> DXGI (CodeWalker DDSIO.GetDXGIFormat)
pub fn legacy_d3d_to_dxgi(d3d: i64) -> i64 {
    match d3d {
        0x31545844 => 71,
        0x33545844 => 74,
        0x35545844 => 77,
        0x31495441 => 80,
        0x32495441 => 83,
        0x20374342 => 98,
        21 | 22 => 87, // A8R8G8B8 / X8R8G8B8 (opaque padding normalized below)
        32 => 28,
        28 => 65,
        50 => 61,
        25 => 86,
        _ => 0,
    }
}

pub const USAGE_NAMES: [&str; 30] = [
    "UNKNOWN",
    "DEFAULT",
    "TERRAIN",
    "CLOUDDENSITY",
    "CLOUDNORMAL",
    "CABLE",
    "FENCE",
    "ENVEFF",
    "SCRIPT",
    "WATERFLOW",
    "WATERFOAM",
    "WATERFOG",
    "WATEROCEAN",
    "WATER",
    "FOAMOPACITY",
    "FOAM",
    "DIFFUSEMIPSHARPEN",
    "DIFFUSEDETAIL",
    "DIFFUSEDARK",
    "DIFFUSEALPHAOPAQUE",
    "DIFFUSE",
    "DETAIL",
    "NORMAL",
    "SPECULAR",
    "EMISSIVE",
    "TINTPALETTE",
    "SKIPPROCESSING",
    "DONOTOPTIMIZE",
    "TEST",
    "COUNT",
];

pub fn mip_size(fmt: i64, w: i64, h: i64) -> RResult<i64> {
    let (bd, bb, _) = dxgi_info(fmt).ok_or_else(|| format!("unsupported texture format {fmt}"))?;
    if bd == 1 {
        return Ok(w.max(1) * h.max(1) * bb);
    }
    Ok(((w + 3).div_euclid(4)).max(1) * ((h + 3).div_euclid(4)).max(1) * bb)
}

pub fn mip_chain_sizes(fmt: i64, w: i64, h: i64, levels: i64) -> RResult<Vec<i64>> {
    (0..levels)
        .map(|i| mip_size(fmt, (w >> i).max(1), (h >> i).max(1)))
        .collect()
}

pub fn read_srv(ctx: &mut Ctx, ptr: u64) -> RResult<Option<Dict>> {
    if ptr == 0 {
        return Ok(None);
    }
    if let Some(d) = ctx.cache.srv.get(&ptr) {
        return Ok(Some(d.clone()));
    }
    let d = ctx.res.fields(ptr, srv_g9_spec(), None)?;
    ctx.cache.srv.insert(ptr, d.clone());
    Ok(Some(d))
}

/// Read a grcTexture (`full` for dictionary entries with pixel data; shader references are TextureBase only).
pub fn read_texture(ctx: &mut Ctx, ptr: u64, gen9: bool, full: bool) -> RResult<Option<Texture>> {
    if ptr == 0 {
        return Ok(None);
    }
    if let Some(t) = ctx.cache.tex.get(&(full, ptr)) {
        return Ok(Some(t.clone()));
    }
    let t = read_texture_inner(ctx, ptr, gen9, full)?;
    ctx.cache.tex.insert((full, ptr), t.clone());
    Ok(Some(t))
}

fn usage_value(usage: i128) -> Value {
    if (usage as usize) < USAGE_NAMES.len() {
        Value::Str(USAGE_NAMES[usage as usize].into())
    } else {
        Value::Int(usage)
    }
}

fn read_texture_inner(ctx: &mut Ctx, ptr: u64, gen9: bool, full: bool) -> RResult<Texture> {
    let (h, fmt, w, ht, depth, levels, mut extras, dim);
    if gen9 {
        let mut hh = ctx.res.fields(ptr, tex_g9_spec(), None)?;
        if full {
            let t = ctx
                .res
                .fields(ptr + tex_g9_spec().size as u64, tex_g9_tail_spec(), None)?;
            for (k, v) in t.0 {
                if k.as_str() != Some("_ptr") {
                    hh.set(k, v);
                }
            }
        }
        fmt = hh.i("format");
        w = hh.i("width");
        ht = hh.i("height");
        depth = hh.i("depth");
        levels = hh.i("levels");
        let usage = hh.int("usage_data") & 0x1F;
        let srv = read_srv(ctx, hh.u("srv_ptr"))?;
        let mut ex = Dict::new();
        ex.set("raw", Value::Dict(hh.clone()));
        ex.set("gen9", true);
        ex.set("tile_mode", hh.int("tile_mode"));
        ex.set("usage", usage_value(usage));
        ex.set("usage_flags", hh.int("usage_data") >> 5);
        ex.set("srv", srv.map(Value::Dict).unwrap_or(Value::None));
        let d = hh.i("dimension");
        dim = match d {
            1 | 2 => 2,
            3 => 3,
            x => x,
        };
        if d == 2 {
            ex.set("cube", true);
        }
        extras = ex;
        h = hh;
    } else {
        let mut hh = ctx.res.fields(ptr, tex_legacy_spec(), None)?;
        if full {
            let t = ctx.res.fields(
                ptr + tex_legacy_spec().size as u64,
                tex_legacy_tail_spec(),
                None,
            )?;
            for (k, v) in t.0 {
                if k.as_str() != Some("_ptr") {
                    hh.set(k, v);
                }
            }
            fmt = legacy_d3d_to_dxgi(hh.i("d3d_format"));
            w = hh.i("width");
            ht = hh.i("height");
            depth = hh.i("depth");
            levels = hh.i("levels");
        } else {
            fmt = 0;
            w = 0;
            ht = 0;
            depth = 1;
            levels = 0;
        }
        let usage = hh.int("usage_data") & 0x1F;
        let mut ex = Dict::new();
        ex.set("raw", Value::Dict(hh.clone()));
        ex.set("gen9", false);
        ex.set("usage", usage_value(usage));
        ex.set("usage_flags", hh.int("usage_data") >> 5);
        extras = ex;
        dim = 2;
        h = hh;
    }
    let name = ctx.res.string(h.u("name_ptr"), "texture name")?;
    let name_hash = match &name {
        Some(n) if !n.is_empty() => Some(joaat(n) as i64),
        _ => None,
    };
    let mut tex = Texture {
        name: name.clone(),
        width: w,
        height: ht,
        mip_count: levels,
        dxgi_format: fmt,
        depth: depth.max(1),
        dimension: dim,
        mips: vec![].into(),
        key64: None,
        name_hash,
        extras: Dict::new(),
    };
    let data_ptr = h.get("data_ptr").and_then(|v| v.as_int()).unwrap_or(0) as u64;
    if full && data_ptr != 0 {
        check_count(levels as i128, 16, "mip level")?;
        if dxgi_info(fmt).is_none() {
            return Err(format!(
                "texture {}: unsupported format {fmt}",
                super::reader::py_repr_opt(name.as_deref())
            ));
        }
        let sizes = mip_chain_sizes(fmt, w, ht, levels)?;
        let cube = extras.get("cube").is_some();
        let layers = depth.max(1) * if cube { 6 } else { 1 };
        let total = sizes.iter().sum::<i64>() * layers;
        let label = format!("texture data {}", name.as_deref().unwrap_or("None"));
        let mut raw = ctx.res.bytes_at(data_ptr, total as usize, Some(&label))?;
        if !gen9 && h.i("d3d_format") == 22 {
            normalize_legacy_xrgb(&mut raw);
        }
        if layers == 1 {
            let mut o = 0usize;
            for s in &sizes {
                tex.mips.push(raw[o..o + *s as usize].to_vec());
                o += *s as usize;
            }
        } else {
            extras.set("raw_data", Value::Bytes(raw));
            extras.set(
                "layout_note",
                "multi-layer texture kept raw; layer/mip order unverified",
            );
        }
        extras.set("data_size", total);
        extras.set("data_ptr", data_ptr);
    }
    tex.extras = extras;
    Ok(tex)
}

/// `read_texture_dictionary` result: {"raw", "hashes", "textures"}.
#[derive(Clone, Debug, Default)]
pub struct TexDict {
    pub raw: Dict,
    pub hashes: Vec<u32>,
    pub textures: Vec<Option<Texture>>,
}

pub fn read_texture_dictionary(ctx: &mut Ctx, ptr: u64, gen9: bool) -> RResult<TexDict> {
    if let Some(d) = ctx.cache.texdict.get(&ptr) {
        return Ok(d.clone());
    }
    let d = ctx.res.fields(ptr, texdict_spec(), None)?;
    claim_pages_info(&mut ctx.res, d.u("pages_info_ptr"))?;
    let n = check_count(d.int("textures_capacity"), 4096, "texture")?;
    let hashes = if d.u("hashes_ptr") != 0 {
        ctx.res
            .array(
                d.u("hashes_ptr"),
                DType::U32,
                d.int("hashes_count") as usize,
                Some("texture name hashes"),
            )?
            .to_u32()
    } else {
        vec![]
    };
    let tptrs = if d.u("textures_ptr") != 0 {
        ctx.res
            .u64s(d.u("textures_ptr"), n, Some("texture pointers"))?
    } else {
        vec![]
    };
    let cnt = (d.int("textures_count") as usize).min(tptrs.len());
    let mut texs = vec![];
    for &p in &tptrs[..cnt] {
        texs.push(read_texture(ctx, p, gen9, true)?);
    }
    let out = TexDict {
        raw: d,
        hashes,
        textures: texs,
    };
    ctx.cache.texdict.insert(ptr, out.clone());
    Ok(out)
}

pub fn claim_pages_info(res: &mut Res, ptr: u64) -> RResult<()> {
    if ptr == 0 {
        return Ok(());
    }
    let hdr = res.bytes_at(ptr, 16, None)?;
    let n = hdr[8] as i128 + hdr[9] as i128;
    res.claim(ptr, 16 + 8 * n, "ResourcePagesInfo")
}
