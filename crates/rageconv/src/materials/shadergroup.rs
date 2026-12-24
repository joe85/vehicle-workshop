//! Port of rageconv/materials/shadergroup.py: independent shader-group parser for GTA V gen9 / legacy
//! (RSC7) and GTA VI (RPF9) resources. See the Python module docstring for the layouts.
use crate::hashes::joaat;
use crate::pyobj;
use crate::value::{Dict, Value};

pub const CPU_BASE: u64 = 0x5000_0000;
pub const GPU_BASE: u64 = 0x6000_0000;
pub const META: u32 = 0x6D65_7461;

/// Python `ParseError(ValueError)`: the message.
pub type ParseError = String;

/// Pointer space over a resource's CPU (virtual) and GPU (physical) parts.
pub struct Space<'a> {
    pub cpu: &'a [u8],
    pub gpu: &'a [u8],
}

impl<'a> Space<'a> {
    pub fn new(cpu: &'a [u8], gpu: &'a [u8]) -> Self {
        Space { cpu, gpu }
    }
    /// (part, offset); part 0 = cpu, 1 = gpu.
    pub fn resolve(&self, ptr: u64) -> Result<(&'a [u8], usize), ParseError> {
        if ptr >= CPU_BASE && ptr < CPU_BASE + self.cpu.len() as u64 {
            return Ok((self.cpu, (ptr - CPU_BASE) as usize));
        }
        if ptr >= GPU_BASE && ptr < GPU_BASE + self.gpu.len() as u64 {
            return Ok((self.gpu, (ptr - GPU_BASE) as usize));
        }
        Err(format!("pointer 0x{ptr:X} outside resource"))
    }
    pub fn is_ptr(&self, ptr: u64) -> bool {
        self.resolve(ptr).is_ok()
    }
    pub fn read(&self, ptr: u64, n: usize) -> Result<&'a [u8], ParseError> {
        let (buf, o) = self.resolve(ptr)?;
        if o + n > buf.len() {
            return Err(format!("read 0x{ptr:X}+{n} overruns part"));
        }
        Ok(&buf[o..o + n])
    }
    pub fn u8(&self, p: u64) -> Result<u8, ParseError> {
        Ok(self.read(p, 1)?[0])
    }
    pub fn u16(&self, p: u64) -> Result<u16, ParseError> {
        Ok(u16::from_le_bytes(self.read(p, 2)?.try_into().unwrap()))
    }
    pub fn u32(&self, p: u64) -> Result<u32, ParseError> {
        Ok(u32::from_le_bytes(self.read(p, 4)?.try_into().unwrap()))
    }
    pub fn u64(&self, p: u64) -> Result<u64, ParseError> {
        Ok(u64::from_le_bytes(self.read(p, 8)?.try_into().unwrap()))
    }
    pub fn cstr(&self, p: u64, limit: usize) -> Result<String, ParseError> {
        let (buf, o) = self.resolve(p)?;
        let end = (o + limit).min(buf.len());
        match buf[o..end].iter().position(|&b| b == 0) {
            Some(e) => Ok(buf[o..o + e].iter().map(|&b| b as char).collect()),
            None => Err(format!("unterminated string at 0x{p:X}")),
        }
    }
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes(b[o..o + 2].try_into().unwrap())
}
fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

pub fn kind_name(kind: u32) -> &'static str {
    match kind {
        0 => "texture",
        1 => "unknown",
        2 => "sampler",
        _ => "value",
    }
}

pyobj! {
    pub struct ParamDesc = "ParamDesc" {
        pub hash: u32,
        pub w: u32,
    }
}

impl ParamDesc {
    pub fn new(hash: u32, w: u32) -> Self {
        ParamDesc { hash, w }
    }
    pub fn kind(&self) -> u32 {
        self.w & 3
    }
    pub fn kind_name(&self) -> &'static str {
        kind_name(self.kind())
    }
    /// texture slot / cbuffer index (6 bits); samplers use 8 bits.
    pub fn index(&self) -> usize {
        ((self.w >> 2) & if self.kind() == 2 { 0xFF } else { 0x3F }) as usize
    }
    pub fn offset(&self) -> usize {
        ((self.w >> 8) & 0xFFF) as usize
    }
    pub fn size(&self) -> usize {
        ((self.w >> 20) & 0xFFF) as usize
    }
}

pyobj! {
    pub struct Descriptor = "Descriptor" {
        pub raw: Vec<u8>,
        pub n_buffers: i64,
        pub n_textures: i64,
        pub n_unknowns: i64,
        pub n_samplers: i64,
        pub n_params: i64,
        pub b5: i64,
        pub b6: i64,
        pub b7: i64,
        pub params: Vec<ParamDesc>,
    }
}

pyobj! {
    pub struct TextureSlot = "TextureSlot" {
        pub slot: i64,
        pub ptr: u64,
        pub key64: Option<u64>,
        pub name_hash: Option<u32>,
        pub inline_name: Option<String>,
        pub name: Option<String>,
        pub width: Option<i64>,
        pub height: Option<i64>,
        pub embedded: bool,
        pub raw: Vec<u8>,
    }
}

/// Bit 7 of a shader record's draw-bucket byte; the low seven bits are the bucket itself.
const DRAW_BUCKET_FLAG_SHIFT: u32 = 7;
const DRAW_BUCKET_MASK: u8 = (1 << DRAW_BUCKET_FLAG_SHIFT) - 1;

pyobj! {
    pub struct ShaderRecord = "ShaderRecord" {
        pub index: i64,
        pub offset: i64,
        pub name_hash: i64,
        pub raw: Vec<u8>,
        pub descriptor: Descriptor,
        pub buffers: Vec<Vec<u8>>,
        pub buffer_copies: i64,
        pub textures: Vec<Option<TextureSlot>>,
        pub unknown_18: u64,
        pub draw_bucket: i64,
        pub draw_bucket_flag: i64,
        pub data_size: i64,
        pub render_bucket_mask: i64,
        pub unknown_28: u64,
        pub unknown_30: u64,
        pub unknown_38: i64,
        pub orphan_block: Vec<u8>,
        /// V legacy only: gen9 hash (int) -> legacy name it replaced
        pub legacy_param_names: Dict,
    }
}

impl ShaderRecord {
    /// The draw-bucket byte as stored in the record: the bucket with its flag bit restored.
    #[must_use]
    pub fn encoded_draw_bucket(&self) -> i64 {
        self.draw_bucket | (self.draw_bucket_flag << DRAW_BUCKET_FLAG_SHIFT)
    }
}

#[test]
fn encoded_draw_bucket_restores_the_flag_bit() {
    let record = |draw_bucket, draw_bucket_flag| ShaderRecord {
        draw_bucket,
        draw_bucket_flag,
        ..Default::default()
    };
    assert_eq!(record(0, 1).encoded_draw_bucket(), 0x80);
    assert_eq!(record(3, 1).encoded_draw_bucket(), 0x83);
    assert_eq!(record(3, 0).encoded_draw_bucket(), 3);
}

impl ShaderRecord {
    /// Bytes of a cbuffer value parameter.
    pub fn value(&self, p: &ParamDesc) -> &[u8] {
        let b = &self.buffers[p.index()];
        let end = (p.offset() + p.size()).min(b.len());
        let start = p.offset().min(end);
        &b[start..end]
    }
}

pyobj! {
    pub struct ShaderGroup = "ShaderGroup" {
        pub game: String,
        pub offset: i64,
        pub raw: Vec<u8>,
        pub texture_dictionary_ptr: u64,
        pub shaders: Vec<ShaderRecord>,
    }
}

pub fn parse_descriptor(sp: &Space, ptr: u64) -> Result<Descriptor, ParseError> {
    let h = sp.read(ptr, 8)?;
    let npar = h[4] as usize;
    let ent = sp.read(ptr + 8, 8 * npar)?;
    let params = (0..npar)
        .map(|i| ParamDesc::new(u32_at(ent, 8 * i), u32_at(ent, 8 * i + 4)))
        .collect();
    let mut raw = h.to_vec();
    raw.extend_from_slice(ent);
    let d = Descriptor {
        raw,
        n_buffers: h[0] as i64,
        n_textures: h[1] as i64,
        n_unknowns: h[2] as i64,
        n_samplers: h[3] as i64,
        n_params: h[4] as i64,
        b5: h[5] as i64,
        b6: h[6] as i64,
        b7: h[7] as i64,
        params,
    };
    check_descriptor(&d)?;
    Ok(d)
}

fn check_descriptor(d: &Descriptor) -> Result<(), ParseError> {
    let tex: Vec<&ParamDesc> = d.params.iter().filter(|p| p.kind() == 0).collect();
    let smp = d.params.iter().filter(|p| p.kind() == 2).count();
    if tex.len() as i64 != d.n_textures {
        return Err(format!(
            "descriptor texture count {} != {} texture entries",
            d.n_textures,
            tex.len()
        ));
    }
    if smp as i64 != d.n_samplers {
        return Err(format!(
            "descriptor sampler count {} != {} sampler entries",
            d.n_samplers, smp
        ));
    }
    let mut slots: Vec<usize> = tex.iter().map(|p| p.index()).collect();
    slots.sort();
    if slots != (0..d.n_textures as usize).collect::<Vec<_>>() {
        return Err("texture slots are not a permutation of 0..n-1".into());
    }
    for p in &d.params {
        if p.kind() == 1 {
            return Err(format!(
                "parameter {:08x} has kind 1 (never seen; loader skips it)",
                p.hash
            ));
        }
        if p.kind() == 3 && (p.index() as i64 >= d.n_buffers || p.size() == 0) {
            return Err(format!(
                "value parameter {:08x} has bad buffer {}/size {}",
                p.hash,
                p.index(),
                p.size()
            ));
        }
    }
    Ok(())
}

fn new_slot(slot: usize, ptr: u64, raw: &[u8]) -> TextureSlot {
    TextureSlot {
        slot: slot as i64,
        ptr,
        raw: raw.to_vec(),
        ..Default::default()
    }
}

fn parse_vi_texref(sp: &Space, ptr: u64, slot: usize) -> Result<TextureSlot, ParseError> {
    let raw = sp.read(ptr, 0x50)?;
    let marker = u16_at(raw, 0x10);
    let mut ts = new_slot(slot, ptr, raw);
    if (marker & 0x1F80) != 0x980 {
        ts.embedded = true;
        return Ok(ts);
    }
    ts.embedded = u32_at(raw, 8) != 0;
    let mut node = u64_at(raw, 0x30);
    let mut seen = 0;
    while node != 0 {
        if seen > 16 {
            return Err(format!("texture ref property list too long at 0x{ptr:X}"));
        }
        let nxt = sp.u64(node)?;
        let tag = nxt & 7;
        match tag {
            5 => ts.key64 = Some(sp.u64(node + 8)?),
            6 => ts.name_hash = Some(sp.u32(node + 8)?),
            0 => ts.inline_name = Some(sp.cstr(node + 8, 256)?),
            _ => return Err(format!("unknown texture property tag {tag} at 0x{node:X}")),
        }
        node = nxt & !7;
        seen += 1;
    }
    Ok(ts)
}

fn parse_v_texture(sp: &Space, ptr: u64, slot: usize) -> Result<TextureSlot, ParseError> {
    let raw = sp.read(ptr, 0x50)?;
    let mut ts = new_slot(slot, ptr, raw);
    let (w, h) = (u16_at(raw, 0x18), u16_at(raw, 0x1A));
    let namep = u64_at(raw, 0x28);
    let datap = u64_at(raw, 0x38);
    ts.width = Some(w as i64);
    ts.height = Some(h as i64);
    ts.name = if namep != 0 {
        Some(sp.cstr(namep, 256)?)
    } else {
        None
    };
    ts.embedded = datap != 0;
    if let Some(n) = ts.name.as_deref().filter(|n| !n.is_empty()) {
        ts.name_hash = Some(joaat_latin1(n));
    }
    Ok(ts)
}

/// joaat of a str decoded from latin-1 bytes (Python encodes the str as UTF-8 before hashing).
fn joaat_latin1(s: &str) -> u32 {
    joaat(s)
}

fn parse_v_legacy_texture(sp: &Space, ptr: u64, slot: usize) -> Result<TextureSlot, ParseError> {
    let raw = sp.read(ptr, 0x40)?;
    let mut ts = new_slot(slot, ptr, raw);
    let namep = u64_at(raw, 0x28);
    ts.name = if namep != 0 {
        Some(sp.cstr(namep, 256)?)
    } else {
        None
    };
    if let Ok(full) = sp.read(ptr, 0x78) {
        let (w, h) = (u16_at(full, 0x50), u16_at(full, 0x52));
        let datap = u64_at(full, 0x70);
        if datap != 0 && sp.is_ptr(datap) && 0 < w && w <= 16384 && 0 < h && h <= 16384 {
            ts.width = Some(w as i64);
            ts.height = Some(h as i64);
            ts.embedded = true;
        }
    }
    if let Some(n) = ts.name.as_deref().filter(|n| !n.is_empty()) {
        ts.name_hash = Some(joaat_latin1(n));
    }
    Ok(ts)
}

/// GTA V legacy ShaderFX (0x30 bytes) with a synthesised gen9-style descriptor (see Python docstring).
pub fn parse_v_legacy_shader(
    sp: &Space,
    ptr: u64,
    index: usize,
) -> Result<ShaderRecord, ParseError> {
    let raw = sp.read(ptr, 0x30)?;
    let pptr = u64_at(raw, 0);
    let name_hash = u32_at(raw, 8);
    let (n, bucket) = (raw[0x10] as usize, raw[0x11]);
    let dsize = u16_at(raw, 0x16);
    let mask = u32_at(raw, 0x20);
    let hdr: &[u8] = if n > 0 { sp.read(pptr, 16 * n)? } else { &[] };
    let types: Vec<usize> = (0..n).map(|i| hdr[16 * i] as usize).collect();
    let dptrs: Vec<u64> = (0..n).map(|i| u64_at(hdr, 16 * i + 8)).collect();
    let tsum: usize = types.iter().sum();
    let mut hashes = vec![];
    for i in 0..n {
        hashes.push(sp.u32(pptr + 16 * n as u64 + 16 * tsum as u64 + 4 * i as u64)?);
    }
    let mut params = vec![];
    let mut textures: Vec<Option<TextureSlot>> = vec![];
    let mut buf: Vec<u8> = vec![];
    let mut renamed = Dict::new();
    for ((&t, &dp), &hh0) in types.iter().zip(&dptrs).zip(&hashes) {
        let mut hh = hh0;
        if let Some((old, g9)) = super::legacy_names::gen9_name(name_hash, hh) {
            hh = joaat(&g9);
            renamed.set(Value::Int(hh as i128), old);
        }
        if t == 0 {
            params.push(ParamDesc::new(hh, (textures.len() as u32) << 2));
            let slot = textures.len();
            textures.push(if dp != 0 {
                Some(parse_v_legacy_texture(sp, dp, slot)?)
            } else {
                None
            });
        } else {
            let (off, size) = (buf.len(), 16 * t);
            if off > 0xFFF || size > 0xFFF {
                return Err(format!(
                    "legacy shader {index}: parameter {hh:08x} beyond descriptor range"
                ));
            }
            if dp != 0 {
                buf.extend_from_slice(sp.read(dp, size)?);
            } else {
                buf.extend(std::iter::repeat(0u8).take(size));
            }
            params.push(ParamDesc::new(
                hh,
                3 | ((off as u32) << 8) | ((size as u32) << 20),
            ));
        }
    }
    let nb = if buf.is_empty() { 0 } else { 1 };
    let mut raw_d = vec![
        nb as u8,
        textures.len() as u8,
        0,
        0,
        (n & 0xFF) as u8,
        0,
        0,
        1,
    ];
    for p in &params {
        raw_d.extend_from_slice(&p.hash.to_le_bytes());
        raw_d.extend_from_slice(&p.w.to_le_bytes());
    }
    let d = Descriptor {
        raw: raw_d,
        n_buffers: nb,
        n_textures: textures.len() as i64,
        n_unknowns: 0,
        n_samplers: 0,
        n_params: n as i64,
        b5: 0,
        b6: 0,
        b7: 1,
        params,
    };
    check_descriptor(&d)?;
    Ok(ShaderRecord {
        index: index as i64,
        offset: sp.resolve(ptr)?.1 as i64,
        name_hash: name_hash as i64,
        raw: raw.to_vec(),
        descriptor: d,
        buffers: if nb > 0 { vec![buf] } else { vec![] },
        buffer_copies: 1,
        textures,
        unknown_18: 0,
        draw_bucket: (bucket & DRAW_BUCKET_MASK) as i64,
        draw_bucket_flag: (bucket >> DRAW_BUCKET_FLAG_SHIFT) as i64,
        data_size: dsize as i64,
        render_bucket_mask: mask as i64,
        unknown_28: 0,
        unknown_30: 0,
        unknown_38: 0,
        orphan_block: vec![],
        legacy_param_names: renamed,
    })
}

pub fn parse_shader(
    sp: &Space,
    ptr: u64,
    index: usize,
    game: &str,
) -> Result<ShaderRecord, ParseError> {
    if game == "gta5" && sp.u32(ptr + 4)? != META {
        return parse_v_legacy_shader(sp, ptr, index);
    }
    let raw = sp.read(ptr, 0x40)?;
    let name_hash = u32_at(raw, 0);
    let meta = u32_at(raw, 4);
    let (cbp, texp, u18, descp, u28, u30) = (
        u64_at(raw, 8),
        u64_at(raw, 0x10),
        u64_at(raw, 0x18),
        u64_at(raw, 0x20),
        u64_at(raw, 0x28),
        u64_at(raw, 0x30),
    );
    if meta != META {
        return Err(format!(
            "shader {index} at 0x{ptr:X}: +4 = 0x{meta:08X}, expected 'meta'"
        ));
    }
    let (u38, bucket, dsize, mask) = (raw[0x38], raw[0x39], u16_at(raw, 0x3A), u32_at(raw, 0x3C));
    let d = parse_descriptor(sp, descp)?;
    let mut buffers: Vec<Vec<u8>> = vec![];
    let mut copies = 0i64;
    let nbuf = d.n_buffers as usize;
    if nbuf > 0 {
        copies = if game == "gta5" { d.b7.max(1) } else { 1 };
        let nptr = nbuf * copies as usize;
        let mut ptrs = vec![];
        for i in 0..nptr {
            ptrs.push(sp.u64(cbp + 8 * i as u64)?);
        }
        if ptrs[0] != cbp + 8 * nptr as u64 {
            return Err(format!(
                "shader {index}: cbuffer data does not follow its pointer array (0x{:X} vs 0x{:X})",
                ptrs[0],
                cbp + 8 * nptr as u64
            ));
        }
        if ptrs.windows(2).any(|w| w[1] <= w[0]) {
            return Err(format!("shader {index}: cbuffer pointers not increasing"));
        }
        let mut sizes: Vec<u64> = (0..nbuf.min(nptr - 1))
            .map(|b| ptrs[b + 1] - ptrs[b])
            .collect();
        if sizes.len() < nbuf {
            let last = *ptrs.last().unwrap();
            let end = if texp != 0 {
                texp
            } else {
                let hi = d
                    .params
                    .iter()
                    .filter(|p| p.kind() == 3 && p.index() == nbuf - 1)
                    .map(|p| (p.offset() + p.size()) as u64)
                    .max()
                    .unwrap_or(0);
                last + ((hi + 15) & !15)
            };
            sizes.push(end.wrapping_sub(last));
        }
        for b in 0..nbuf {
            buffers.push(sp.read(ptrs[b], sizes[b] as usize)?.to_vec());
        }
        for p in &d.params {
            if p.kind() == 3 && p.offset() + p.size() > buffers[p.index()].len() {
                return Err(format!(
                    "shader {index}: param {:08x} overruns cbuffer {}",
                    p.hash,
                    p.index()
                ));
            }
        }
    }
    let nt = d.n_textures as usize;
    let mut textures: Vec<Option<TextureSlot>> = vec![None; nt];
    if nt > 0 {
        if texp == 0 {
            return Err(format!(
                "shader {index}: {nt} textures but null texture array"
            ));
        }
        for (s, slot) in textures.iter_mut().enumerate() {
            let tp = sp.u64(texp + 8 * s as u64)?;
            if tp != 0 {
                *slot = Some(if game == "gta6" {
                    parse_vi_texref(sp, tp, s)?
                } else {
                    parse_v_texture(sp, tp, s)?
                });
            }
        }
    }
    let mut orphan = vec![];
    if nbuf == 0 && cbp != 0 && sp.is_ptr(cbp) {
        orphan = sp.read(cbp, 0x40)?.to_vec();
    }
    if mask != (0xFF00 | (1u32 << (bucket & 0x7F))) {
        return Err(format!(
            "shader {index}: render mask 0x{mask:X} inconsistent with bucket {}",
            bucket & 0x7F
        ));
    }
    Ok(ShaderRecord {
        index: index as i64,
        offset: sp.resolve(ptr)?.1 as i64,
        name_hash: name_hash as i64,
        raw: raw.to_vec(),
        descriptor: d,
        buffers,
        buffer_copies: copies,
        textures,
        unknown_18: u18,
        draw_bucket: (bucket & DRAW_BUCKET_MASK) as i64,
        draw_bucket_flag: (bucket >> DRAW_BUCKET_FLAG_SHIFT) as i64,
        data_size: dsize as i64,
        render_bucket_mask: mask as i64,
        unknown_28: u28,
        unknown_30: u30,
        unknown_38: u38 as i64,
        orphan_block: orphan,
        legacy_param_names: Dict::new(),
    })
}

pub fn parse_shader_group(sp: &Space, ptr: u64, game: &str) -> Result<ShaderGroup, ParseError> {
    let raw = sp.read(ptr, 0x40)?;
    let (td, arr) = (u64_at(raw, 8), u64_at(raw, 16));
    let n = u16_at(raw, 0x18) as usize;
    if n == 0 || n > 512 {
        return Err(format!("implausible shader count {n}"));
    }
    let mut g = ShaderGroup {
        game: game.into(),
        offset: sp.resolve(ptr)?.1 as i64,
        raw: raw.to_vec(),
        texture_dictionary_ptr: td,
        shaders: vec![],
    };
    for i in 0..n {
        let p = sp.u64(arr + 8 * i as u64)?;
        g.shaders.push(parse_shader(sp, p, i, game)?);
    }
    Ok(g)
}

/// GTA VI .#ft / .zft: root +0x18 -> fragDrawable; drawable +0x10 -> shader group.
pub fn gta6_fragment_shader_group(cpu: &[u8], gpu: &[u8]) -> Result<ShaderGroup, ParseError> {
    let sp = Space::new(cpu, gpu);
    let drawable = sp.u64(CPU_BASE + 0x18)?;
    parse_shader_group(&sp, sp.u64(drawable + 0x10)?, "gta6")
}

/// GTA V .yft: FragType +0x30 -> FragDrawable; drawable +0x10 -> shader group.
pub fn gta5_fragment_shader_group(virt: &[u8], physical: &[u8]) -> Result<ShaderGroup, ParseError> {
    let sp = Space::new(virt, physical);
    let drawable = sp.u64(CPU_BASE + 0x30)?;
    parse_shader_group(&sp, sp.u64(drawable + 0x10)?, "gta5")
}
