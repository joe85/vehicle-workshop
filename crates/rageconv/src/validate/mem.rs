//! Port of rageconv/validate/mem.py: bounds-checked view over an inflated GTA VI resource with region
//! bookkeeping.
//!
//! Python raises on reads outside a buffer (`struct.error`, `IndexError`, numpy `ValueError`); the walker turns
//! that into a `walker.exception` issue. Reads here return `PyResult` with the same exception type name and
//! message so that issue text matches.
use crate::value::{Dict, Value};

pub const CPU: u64 = 0x5000_0000;
pub const GPU: u64 = 0x6000_0000;
const POOLED: [&str; 2] = ["bone_palette", "shader_index[]"];

/// A Python exception: type name and message (`f"{type(e).__name__}: {e}"`).
#[derive(Clone, Debug, PartialEq)]
pub struct PyErr {
    pub kind: String,
    pub msg: String,
}

impl PyErr {
    pub fn new(kind: &str, msg: impl Into<String>) -> PyErr {
        PyErr {
            kind: kind.into(),
            msg: msg.into(),
        }
    }
}

pub type PyResult<T> = Result<T, PyErr>;

/// `struct.unpack_from` bounds check with CPython's error text.
pub fn struct_check(buf: &[u8], off: i64, size: usize) -> PyResult<usize> {
    let n = buf.len() as i64;
    let mut o = off;
    if o < 0 {
        if o + n < 0 {
            return Err(PyErr::new(
                "error",
                format!("offset {off} out of range for {n}-byte buffer"),
            ));
        }
        o += n;
        if n - o < size as i64 {
            return Err(PyErr::new(
                "error",
                format!("not enough data to unpack {size} bytes at offset {off}"),
            ));
        }
        return Ok(o as usize);
    }
    if n - o < size as i64 {
        return Err(PyErr::new(
            "error",
            format!(
                "unpack_from requires a buffer of at least {} bytes for unpacking {size} bytes at offset {off} \
                 (actual buffer size is {n})",
                o + size as i64
            ),
        ));
    }
    Ok(o as usize)
}

/// `np.frombuffer(buf, dtype, count, offset)` bounds check with numpy's error text; returns the byte offset.
pub fn frombuffer_check(buf: &[u8], off: i64, count: usize, itemsize: usize) -> PyResult<usize> {
    if off < 0 || off as usize > buf.len() {
        return Err(PyErr::new(
            "ValueError",
            format!(
                "offset must be non-negative and no greater than buffer length ({})",
                buf.len()
            ),
        ));
    }
    if buf.len() - (off as usize) < count * itemsize {
        return Err(PyErr::new(
            "ValueError",
            "buffer is smaller than requested size",
        ));
    }
    Ok(off as usize)
}

pub fn rd_u16(b: &[u8], off: i64) -> PyResult<u16> {
    let o = struct_check(b, off, 2)?;
    Ok(u16::from_le_bytes([b[o], b[o + 1]]))
}
pub fn rd_i16(b: &[u8], off: i64) -> PyResult<i16> {
    Ok(rd_u16(b, off)? as i16)
}
pub fn rd_u32(b: &[u8], off: i64) -> PyResult<u32> {
    let o = struct_check(b, off, 4)?;
    Ok(u32::from_le_bytes(b[o..o + 4].try_into().unwrap()))
}
pub fn rd_u64(b: &[u8], off: i64) -> PyResult<u64> {
    let o = struct_check(b, off, 8)?;
    Ok(u64::from_le_bytes(b[o..o + 8].try_into().unwrap()))
}
pub fn rd_f32(b: &[u8], off: i64) -> PyResult<f32> {
    Ok(f32::from_bits(rd_u32(b, off)?))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub severity: String,
    pub code: String,
    pub r#where: String,
    pub message: String,
}

impl Issue {
    pub fn new(severity: &str, code: &str, where_: &str, message: impl Into<String>) -> Issue {
        Issue {
            severity: severity.into(),
            code: code.into(),
            r#where: where_.into(),
            message: message.into(),
        }
    }
    /// `Issue.as_dict()`.
    pub fn as_dict(&self) -> Dict {
        let mut d = Dict::new();
        d.set("severity", self.severity.as_str());
        d.set("code", self.code.as_str());
        d.set("where", self.r#where.as_str());
        d.set("message", self.message.as_str());
        d
    }
    pub fn to_value(&self) -> Value {
        Value::Dict(self.as_dict())
    }
}

#[derive(Clone, Debug)]
pub struct Region {
    pub space: char,
    pub start: i64,
    pub end: i64,
    pub kind: String,
    pub r#where: String,
}

pub struct Mem {
    pub v: Vec<u8>,
    pub p: Vec<u8>,
    pub issues: Vec<Issue>,
    pub regions: Vec<Region>,
}

/// Options of `Mem.ptr` (Python keyword defaults: space "V", align 8, required False, size 1, tag_bits 0).
#[derive(Clone, Copy)]
pub struct PtrOpts {
    pub space: Option<char>,
    pub align: i64,
    pub required: bool,
    pub size: i64,
    pub tag_bits: u32,
}

impl Default for PtrOpts {
    fn default() -> Self {
        PtrOpts {
            space: Some('V'),
            align: 8,
            required: false,
            size: 1,
            tag_bits: 0,
        }
    }
}

impl PtrOpts {
    pub fn align(mut self, a: i64) -> Self {
        self.align = a;
        self
    }
    pub fn size(mut self, s: i64) -> Self {
        self.size = s;
        self
    }
    pub fn req(mut self, r: bool) -> Self {
        self.required = r;
        self
    }
    pub fn space(mut self, s: Option<char>) -> Self {
        self.space = s;
        self
    }
    pub fn tag(mut self, t: u32) -> Self {
        self.tag_bits = t;
        self
    }
}

pub fn opts() -> PtrOpts {
    PtrOpts::default()
}

impl Mem {
    pub fn new(v: Vec<u8>, p: Vec<u8>) -> Mem {
        Mem {
            v,
            p,
            issues: vec![],
            regions: vec![],
        }
    }

    pub fn err(&mut self, code: &str, where_: &str, msg: impl Into<String>) {
        self.issues.push(Issue::new("error", code, where_, msg));
    }
    pub fn warn(&mut self, code: &str, where_: &str, msg: impl Into<String>) {
        self.issues.push(Issue::new("warn", code, where_, msg));
    }
    pub fn info(&mut self, code: &str, where_: &str, msg: impl Into<String>) {
        self.issues.push(Issue::new("info", code, where_, msg));
    }

    pub fn buf(&self, space: char) -> &[u8] {
        if space == 'V' {
            &self.v
        } else {
            &self.p
        }
    }

    pub fn ok(&self, space: char, off: i64, size: i64) -> bool {
        0 <= off && off + size <= self.buf(space).len() as i64
    }

    pub fn u8(&self, off: i64) -> PyResult<u8> {
        let n = self.v.len() as i64;
        let o = if off < 0 { off + n } else { off };
        if o < 0 || o >= n {
            return Err(PyErr::new("IndexError", "index out of range"));
        }
        Ok(self.v[o as usize])
    }
    pub fn u16(&self, off: i64) -> PyResult<u16> {
        rd_u16(&self.v, off)
    }
    pub fn i16(&self, off: i64) -> PyResult<i16> {
        rd_i16(&self.v, off)
    }
    pub fn u32(&self, off: i64) -> PyResult<u32> {
        rd_u32(&self.v, off)
    }
    pub fn u64(&self, off: i64) -> PyResult<u64> {
        rd_u64(&self.v, off)
    }
    pub fn f32(&self, off: i64) -> PyResult<f64> {
        Ok(rd_f32(&self.v, off)? as f64)
    }
    /// `m.f32(off, n)` -> tuple of n Python floats.
    pub fn f32n(&self, off: i64, n: usize) -> PyResult<Vec<f64>> {
        let o = struct_check(&self.v, off, 4 * n)? as i64;
        (0..n).map(|i| self.f32(o + 4 * i as i64)).collect()
    }

    /// `Mem.classify(p)`.
    pub fn classify(p: u64) -> Option<(char, i64)> {
        if (CPU..GPU).contains(&p) {
            Some(('V', (p - CPU) as i64))
        } else if (GPU..0x7000_0000).contains(&p) {
            Some(('P', (p - GPU) as i64))
        } else {
            None
        }
    }

    /// `Mem.ptr`: read u64 at CPU `field_off` and resolve it.
    pub fn ptr(
        &mut self,
        field_off: i64,
        where_: &str,
        kind: &str,
        o: PtrOpts,
    ) -> PyResult<Option<i64>> {
        if !self.ok('V', field_off, 8) {
            self.err(
                "ptr.field_oob",
                where_,
                format!("pointer field {} outside CPU part", hex(field_off)),
            );
            return Ok(None);
        }
        let raw = self.u64(field_off)?;
        let p = if o.tag_bits > 0 {
            raw & !((1u64 << o.tag_bits) - 1)
        } else {
            raw
        };
        if p == 0 {
            if o.required {
                self.err(
                    "ptr.null",
                    where_,
                    format!("required {kind} pointer at 0x{:X} is null", field_off),
                );
            }
            return Ok(None);
        }
        let Some((sp, off)) = Mem::classify(p) else {
            self.err(
                "ptr.invalid",
                where_,
                format!(
                    "{kind} pointer at 0x{:X} = 0x{:X} is not a resource address",
                    field_off, raw
                ),
            );
            return Ok(None);
        };
        if let Some(want) = o.space {
            if sp != want {
                self.err(
                    "ptr.space",
                    where_,
                    format!(
                        "{kind} pointer at 0x{:X} = 0x{:X} points into {sp}, expected {want}",
                        field_off, raw
                    ),
                );
                return Ok(None);
            }
        }
        let n = self.buf(sp).len() as i64;
        if off >= n {
            self.err(
                "ptr.oob",
                where_,
                format!(
                    "{kind} pointer at 0x{:X} = 0x{:X} beyond end of {sp} part (0x{:X})",
                    field_off, raw, n
                ),
            );
            return Ok(None);
        }
        if off + o.size > n {
            self.err(
                "ptr.extent_oob",
                where_,
                format!(
                    "{kind} at 0x{:X} needs 0x{:X} bytes, part ends at 0x{:X}",
                    raw, o.size, n
                ),
            );
            return Ok(None);
        }
        if o.align > 1 && off % o.align != 0 {
            self.err(
                "ptr.misaligned",
                where_,
                format!("{kind} pointer 0x{:X} not {}-byte aligned", raw, o.align),
            );
        }
        Ok(Some(off))
    }

    pub fn claim(&mut self, space: char, start: i64, size: i64, kind: &str, where_: &str) -> bool {
        if size < 0 || !self.ok(space, start, size) {
            self.err(
                "region.oob",
                where_,
                format!("{kind} [{space} {}+{}] exceeds part", hex(start), hex(size)),
            );
            return false;
        }
        if size != 0 {
            self.regions.push(Region {
                space,
                start,
                end: start + size,
                kind: kind.into(),
                r#where: where_.into(),
            });
        }
        true
    }

    /// `Mem.cstring` (Latin-1 decode).
    pub fn cstring(&mut self, off: i64, where_: &str, kind: &str) -> Option<String> {
        let n = self.v.len() as i64;
        // bytes.find(b"\0", off, min(len, off + 4096)) with Python slice clamping
        let lo = clamp_index(off, n);
        let hi = clamp_index(n.min(off + 4096), n);
        let end = if lo < hi {
            self.v[lo as usize..hi as usize]
                .iter()
                .position(|&c| c == 0)
        } else {
            None
        };
        let Some(e) = end else {
            self.err(
                "string.unterminated",
                where_,
                format!("{kind} string at V 0x{:X} not NUL-terminated", off),
            );
            return None;
        };
        let end = lo + e as i64;
        let s: Vec<u8> = self.v[lo as usize..end as usize].to_vec();
        if s.iter().any(|&c| !(0x20..=0x7E).contains(&c)) {
            self.err(
                "string.nonprintable",
                where_,
                format!("{kind} string at V 0x{:X} has non-printable bytes", off),
            );
        }
        self.claim('V', off, end - off + 1, "string", where_);
        Some(s.iter().map(|&c| c as char).collect())
    }

    /// `Mem.overlap_check`.
    pub fn overlap_check(&mut self) {
        let mut new_issues = vec![];
        for sp in ['V', 'P'] {
            // dict keyed by (start, end, kind): last region wins, insertion order of first occurrence
            let mut keys: Vec<(i64, i64, String)> = vec![];
            let mut vals: Vec<usize> = vec![];
            let mut index = std::collections::HashMap::new();
            for (ri, r) in self.regions.iter().enumerate() {
                if r.space != sp {
                    continue;
                }
                let k = (r.start, r.end, r.kind.clone());
                if let Some(&slot) = index.get(&k) {
                    vals[slot] = ri;
                } else {
                    index.insert(k.clone(), keys.len());
                    keys.push(k);
                    vals.push(ri);
                }
            }
            let mut regs: Vec<&Region> = vals.iter().map(|&i| &self.regions[i]).collect();
            regs.sort_by_key(|r| (r.start, -r.end)); // stable, like Python sorted
            let mut active: Vec<&Region> = vec![];
            for r in regs {
                active.retain(|a| a.end > r.start);
                for a in &active {
                    if a.start == r.start && a.end == r.end {
                        continue;
                    }
                    if a.kind == r.kind && r.kind == "string" && a.end >= r.end {
                        continue;
                    }
                    if a.kind == r.kind && POOLED.contains(&r.kind.as_str()) {
                        continue;
                    }
                    new_issues.push(Issue::new(
                        "error",
                        "region.overlap",
                        &r.r#where,
                        format!(
                            "{} [{sp} 0x{:X}-0x{:X}] overlaps {} [0x{:X}-0x{:X}] ({})",
                            r.kind, r.start, r.end, a.kind, a.start, a.end, a.r#where
                        ),
                    ));
                }
                active.push(r);
            }
        }
        self.issues.extend(new_issues);
    }

    fn intervals(&self, sp: char) -> Vec<(i64, i64)> {
        let mut iv: Vec<(i64, i64)> = self
            .regions
            .iter()
            .filter(|r| r.space == sp)
            .map(|r| (r.start, r.end))
            .collect();
        iv.sort();
        iv
    }

    pub fn unclaimed_nonzero(&self, sp: char) -> i64 {
        let b = self.buf(sp);
        let n = b.len() as i64;
        let mut iv = self.intervals(sp);
        iv.push((n, n));
        let (mut cur, mut nz) = (0i64, 0i64);
        for (s, e) in iv {
            if s > cur {
                let lo = clamp_index(cur, n) as usize;
                let hi = clamp_index(s, n) as usize;
                let zeros = if lo < hi {
                    b[lo..hi].iter().filter(|&&c| c == 0).count() as i64
                } else {
                    0
                };
                nz += (s - cur) - zeros;
            }
            cur = cur.max(e);
        }
        nz
    }

    /// `Mem.coverage()` -> {"V": {claimed, size, fraction}, "P": {...}}.
    pub fn coverage(&self) -> Dict {
        let mut out = Dict::new();
        for sp in ['V', 'P'] {
            let iv = self.intervals(sp);
            let mut tot = 0i64;
            let mut cur: Option<(i64, i64)> = None;
            for (s, e) in iv {
                match cur {
                    Some((cs, ce)) if s <= ce => cur = Some((cs, ce.max(e))),
                    Some((cs, ce)) => {
                        tot += ce - cs;
                        cur = Some((s, e));
                    }
                    None => cur = Some((s, e)),
                }
            }
            if let Some((cs, ce)) = cur {
                tot += ce - cs;
            }
            let n = self.buf(sp).len() as i64;
            let mut d = Dict::new();
            d.set("claimed", Value::Int(tot as i128));
            d.set("size", Value::Int(n as i128));
            d.set(
                "fraction",
                if n != 0 {
                    Value::Float(py_round(tot as f64 / n as f64, 4))
                } else {
                    Value::Float(1.0)
                },
            );
            out.set(sp.to_string(), Value::Dict(d));
        }
        out
    }

    /// `Mem.errors_in(where_prefix, code_prefix)`.
    pub fn errors_in(&self, where_prefix: &str, code_prefix: &str) -> bool {
        self.issues.iter().any(|i| {
            i.severity == "error"
                && i.r#where.starts_with(where_prefix)
                && i.code.starts_with(code_prefix)
        })
    }
}

fn clamp_index(i: i64, n: i64) -> i64 {
    if i < 0 {
        (i + n).max(0)
    } else {
        i.min(n)
    }
}

/// Python `f"0x{v:X}"` for a possibly negative int (`0x-10`).
pub fn hex(v: i64) -> String {
    if v < 0 {
        format!("0x-{:X}", -(v as i128))
    } else {
        format!("0x{:X}", v)
    }
}

/// Python `round(x, nd)` for float x (correctly rounded decimal, then back to the nearest double).
pub fn py_round(x: f64, nd: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{:.*}", nd, x).parse().unwrap()
}
