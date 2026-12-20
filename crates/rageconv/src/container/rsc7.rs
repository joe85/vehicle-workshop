//! Port of rageconv/container/rsc7.py: GTA V RSC7 resource container (Legacy and Enhanced/gen9).
//!
//! 16-byte header (magic 'RSC7', version, system flags, graphics flags) followed by a raw DEFLATE stream of
//! virtual||physical bytes. Page-size formula from CodeWalker RpfFile.GetSizeFromFlags.
use crate::pyobj::ToValue;
use crate::value::{Dict, Obj, Value};

pub const MAGIC: &[u8; 4] = b"RSC7";

pub fn size_from_flags(flags: u32) -> usize {
    let f = flags as usize;
    let s = ((f >> 27) & 1)
        + (((f >> 26) & 1) << 1)
        + (((f >> 25) & 1) << 2)
        + (((f >> 24) & 1) << 3)
        + (((f >> 17) & 0x7F) << 4)
        + (((f >> 11) & 0x3F) << 5)
        + (((f >> 7) & 0xF) << 6)
        + (((f >> 5) & 0x3) << 7)
        + (((f >> 4) & 1) << 8);
    (0x200usize << (f & 0xF)) * s
}

/// Individual page sizes in allocation order (largest first).
pub fn page_sizes_from_flags(flags: u32) -> Vec<usize> {
    let f = flags as usize;
    let base = 0x200usize << (f & 0xF);
    let counts = [
        (f >> 4) & 1,
        (f >> 5) & 3,
        (f >> 7) & 0xF,
        (f >> 11) & 0x3F,
        (f >> 17) & 0x7F,
        (f >> 24) & 1,
        (f >> 25) & 1,
        (f >> 26) & 1,
        (f >> 27) & 1,
    ];
    let mult = [256, 128, 64, 32, 16, 8, 4, 2, 1];
    let mut out = vec![];
    for (c, m) in counts.iter().zip(mult) {
        out.extend(std::iter::repeat(base * m).take(*c));
    }
    out
}

#[derive(Clone, Debug, Default)]
pub struct Rsc7 {
    pub version: u32,
    pub system_flags: u32,
    pub graphics_flags: u32,
    pub r#virtual: Vec<u8>,
    pub physical: Vec<u8>,
}

impl Rsc7 {
    pub fn is_gen9(&self) -> bool {
        matches!(self.version, 171 | 159 | 5)
    }

    pub fn parse(data: &[u8]) -> Result<Rsc7, String> {
        if data.len() < 16 {
            return Err("unpack_from requires a buffer of at least 16 bytes".into());
        }
        let u = |i: usize| u32::from_le_bytes(data[i..i + 4].try_into().unwrap());
        let magic = &data[0..4];
        if magic != MAGIC {
            return Err(format!("not RSC7: {}", py_bytes_repr(magic)));
        }
        let (ver, sf, gf) = (u(4), u(8), u(12));
        let raw = inflate_raw(&data[16..])?;
        let (vs, ps) = (size_from_flags(sf), size_from_flags(gf));
        if raw.len() != vs + ps {
            return Err(format!(
                "inflated {} != virtual {vs} + physical {ps}",
                raw.len()
            ));
        }
        Ok(Rsc7 {
            version: ver,
            system_flags: sf,
            graphics_flags: gf,
            r#virtual: raw[..vs].to_vec(),
            physical: raw[vs..].to_vec(),
        })
    }

    /// Raw-deflate the pages behind the header. NOTE: flate2's (miniz_oxide) compressed bytes differ from
    /// zlib's; the inflated content is identical. Not used by the conversion path.
    pub fn serialize(&self, level: u32) -> Vec<u8> {
        use std::io::Write;
        let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(level));
        e.write_all(&self.r#virtual).unwrap();
        e.write_all(&self.physical).unwrap();
        let body = e.finish().unwrap();
        let mut out = MAGIC.to_vec();
        for v in [self.version, self.system_flags, self.graphics_flags] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend(body);
        out
    }
}

/// zlib.decompressobj(-15) + flush, requiring the end of the stream (`d.eof`).
fn inflate_raw(src: &[u8]) -> Result<Vec<u8>, String> {
    let mut d = flate2::Decompress::new(false);
    let mut out: Vec<u8> = Vec::with_capacity(src.len() * 4);
    loop {
        if out.capacity() - out.len() < 1 << 16 {
            out.reserve(out.capacity().max(1 << 16));
        }
        let before_in = d.total_in();
        let before_out = d.total_out();
        let st = d
            .decompress_vec(
                &src[d.total_in() as usize..],
                &mut out,
                flate2::FlushDecompress::None,
            )
            .map_err(|e| format!("Error -3 while decompressing data: {e}"))?;
        match st {
            flate2::Status::StreamEnd => return Ok(out),
            _ => {
                if d.total_in() == before_in && d.total_out() == before_out {
                    if d.total_in() as usize >= src.len() {
                        return Err("truncated deflate stream".into());
                    }
                }
            }
        }
    }
}

fn py_bytes_repr(b: &[u8]) -> String {
    let mut s = String::from("b'");
    for &c in b {
        match c {
            b'\\' => s.push_str("\\\\"),
            b'\'' => s.push_str("\\'"),
            b'\n' => s.push_str("\\n"),
            b'\r' => s.push_str("\\r"),
            b'\t' => s.push_str("\\t"),
            0x20..=0x7e => s.push(c as char),
            _ => s.push_str(&format!("\\x{c:02x}")),
        }
    }
    s.push('\'');
    s
}

impl ToValue for Rsc7 {
    fn to_value(&self) -> Value {
        let mut d = Dict::new();
        d.set("version", self.version);
        d.set("system_flags", self.system_flags);
        d.set("graphics_flags", self.graphics_flags);
        d.set("virtual", Value::Bytes(self.r#virtual.clone()));
        d.set("physical", Value::Bytes(self.physical.clone()));
        Value::Obj(Box::new(Obj {
            class: "Rsc7".into(),
            fields: d,
        }))
    }
}
