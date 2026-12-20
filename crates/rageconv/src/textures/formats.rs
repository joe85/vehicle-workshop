//! Port of rageconv/textures/formats.py: DXGI format facts shared by the GTA V gen9 and GTA VI texture code.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormatInfo {
    pub dxgi: i64,
    pub name: &'static str,
    /// bytes per element (block for BCn, texel otherwise)
    pub element_bytes: i64,
    /// texels per element side (4 for BCn, 1 otherwise)
    pub block: i64,
    pub srgb: bool,
    pub channels: &'static str,
}

impl FormatInfo {
    pub fn compressed(&self) -> bool {
        self.block > 1
    }
}

const fn fi(
    dxgi: i64,
    name: &'static str,
    eb: i64,
    block: i64,
    srgb: bool,
    channels: &'static str,
) -> FormatInfo {
    FormatInfo {
        dxgi,
        name,
        element_bytes: eb,
        block,
        srgb,
        channels,
    }
}

pub const TABLE: [FormatInfo; 34] = [
    fi(2, "R32G32B32A32_FLOAT", 16, 1, false, "RGBA"),
    fi(10, "R16G16B16A16_FLOAT", 8, 1, false, "RGBA"),
    fi(11, "R16G16B16A16_UNORM", 8, 1, false, "RGBA"),
    fi(16, "R32G32_FLOAT", 8, 1, false, "RG"),
    fi(24, "R10G10B10A2_UNORM", 4, 1, false, "RGBA"),
    fi(26, "R11G11B10_FLOAT", 4, 1, false, "RGB"),
    fi(28, "R8G8B8A8_UNORM", 4, 1, false, "RGBA"),
    fi(29, "R8G8B8A8_UNORM_SRGB", 4, 1, true, "RGBA"),
    fi(34, "R16G16_FLOAT", 4, 1, false, "RG"),
    fi(35, "R16G16_UNORM", 4, 1, false, "RG"),
    fi(41, "R32_FLOAT", 4, 1, false, "R"),
    fi(49, "R8G8_UNORM", 2, 1, false, "RG"),
    fi(54, "R16_FLOAT", 2, 1, false, "R"),
    fi(56, "R16_UNORM", 2, 1, false, "R"),
    fi(61, "R8_UNORM", 1, 1, false, "R"),
    fi(65, "A8_UNORM", 1, 1, false, "A"),
    fi(71, "BC1_UNORM", 8, 4, false, "RGBA1"),
    fi(72, "BC1_UNORM_SRGB", 8, 4, true, "RGBA1"),
    fi(74, "BC2_UNORM", 16, 4, false, "RGBA"),
    fi(75, "BC2_UNORM_SRGB", 16, 4, true, "RGBA"),
    fi(77, "BC3_UNORM", 16, 4, false, "RGBA"),
    fi(78, "BC3_UNORM_SRGB", 16, 4, true, "RGBA"),
    fi(80, "BC4_UNORM", 8, 4, false, "R"),
    fi(81, "BC4_SNORM", 8, 4, false, "R"),
    fi(83, "BC5_UNORM", 16, 4, false, "RG"),
    fi(84, "BC5_SNORM", 16, 4, false, "RG"),
    fi(85, "B5G6R5_UNORM", 2, 1, false, "BGR"),
    fi(86, "B5G5R5A1_UNORM", 2, 1, false, "BGRA"),
    fi(87, "B8G8R8A8_UNORM", 4, 1, false, "BGRA"),
    fi(91, "B8G8R8A8_UNORM_SRGB", 4, 1, true, "BGRA"),
    fi(95, "BC6H_UF16", 16, 4, false, "RGB"),
    fi(96, "BC6H_SF16", 16, 4, false, "RGB"),
    fi(98, "BC7_UNORM", 16, 4, false, "RGBA"),
    fi(99, "BC7_UNORM_SRGB", 16, 4, true, "RGBA"),
];

pub fn formats(dxgi: i64) -> Option<&'static FormatInfo> {
    TABLE.iter().find(|f| f.dxgi == dxgi)
}

pub fn by_name(name: &str) -> Option<&'static FormatInfo> {
    TABLE.iter().find(|f| f.name == name)
}

/// srgb <-> linear twins
pub fn srgb_twin(dxgi: i64) -> Option<i64> {
    Some(match dxgi {
        71 => 72,
        72 => 71,
        74 => 75,
        75 => 74,
        77 => 78,
        78 => 77,
        28 => 29,
        29 => 28,
        87 => 91,
        91 => 87,
        98 => 99,
        99 => 98,
        _ => return None,
    })
}

/// `info(dxgi)`; Err is the `UnsupportedFormat` (ValueError) message.
pub fn info(dxgi: i64) -> Result<&'static FormatInfo, String> {
    formats(dxgi).ok_or_else(|| format!("DXGI format {dxgi} not in table"))
}

pub fn mip_dims(width: i64, height: i64, level: u32) -> (i64, i64) {
    ((width >> level).max(1), (height >> level).max(1))
}

fn ceil_div(a: i64, b: i64) -> i64 {
    -((-a).div_euclid(b))
}

pub fn mip_elements(width: i64, height: i64, fmt: &FormatInfo, level: u32) -> (i64, i64) {
    let (w, h) = mip_dims(width, height, level);
    (ceil_div(w, fmt.block), ceil_div(h, fmt.block))
}

pub fn mip_size(width: i64, height: i64, fmt: &FormatInfo, level: u32) -> i64 {
    let (ew, eh) = mip_elements(width, height, fmt, level);
    ew * eh * fmt.element_bytes
}

/// `max(width, height).bit_length()`
pub fn max_mips(width: i64, height: i64) -> i64 {
    let m = width.max(height);
    if m <= 0 {
        0
    } else {
        64 - m.leading_zeros() as i64
    }
}
