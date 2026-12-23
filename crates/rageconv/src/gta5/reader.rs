//! Port of rageconv/gta5/reader.py: pointer resolution, typed reads and coverage tracking.
//!
//! `Spec::unpack` returns the Python dict form (`Dict` with Python ints/floats/lists/bytes) so parsed raw
//! structures can be stored in IR `extras` exactly as the Python reader stores them.
//! The Python memo `Res.cache` is kept per structure kind by the callers (see drawable.rs `Ctx`); it is not
//! part of `Res` here (it is an internal memo, not compared).
use crate::pyobj::ToValue;
use crate::value::{DType, Dict, NdArray, Obj, Value};

pub const VIRTUAL_BASE: u64 = 0x5000_0000;
pub const PHYSICAL_BASE: u64 = 0x6000_0000;

/// Python `ResourceError(ValueError)`: the message.
pub type RResult<T> = Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    U8,
    I8,
    U16,
    I16,
    U32,
    I32,
    U64,
    I64,
    F32,
}

impl Kind {
    fn size(self) -> usize {
        match self {
            Kind::U8 | Kind::I8 => 1,
            Kind::U16 | Kind::I16 => 2,
            Kind::U32 | Kind::I32 | Kind::F32 => 4,
            Kind::U64 | Kind::I64 => 8,
        }
    }
    fn parse(s: &str) -> Option<Kind> {
        Some(match s {
            "u8" => Kind::U8,
            "i8" => Kind::I8,
            "u16" => Kind::U16,
            "i16" => Kind::I16,
            "u32" => Kind::U32,
            "i32" => Kind::I32,
            "u64" | "ptr" => Kind::U64,
            "i64" => Kind::I64,
            "f32" => Kind::F32,
            _ => return None,
        })
    }
    fn read(self, b: &[u8]) -> Value {
        match self {
            Kind::U8 => Value::Int(b[0] as i128),
            Kind::I8 => Value::Int(b[0] as i8 as i128),
            Kind::U16 => Value::Int(u16::from_le_bytes([b[0], b[1]]) as i128),
            Kind::I16 => Value::Int(i16::from_le_bytes([b[0], b[1]]) as i128),
            Kind::U32 => Value::Int(u32::from_le_bytes(b[..4].try_into().unwrap()) as i128),
            Kind::I32 => Value::Int(i32::from_le_bytes(b[..4].try_into().unwrap()) as i128),
            Kind::U64 => Value::Int(u64::from_le_bytes(b[..8].try_into().unwrap()) as i128),
            Kind::I64 => Value::Int(i64::from_le_bytes(b[..8].try_into().unwrap()) as i128),
            Kind::F32 => Value::Float(f32::from_le_bytes(b[..4].try_into().unwrap()) as f64),
        }
    }
}

#[derive(Clone, Debug)]
enum Code {
    /// single scalar
    Scalar(Kind),
    /// list of n scalars (v3, v4, m4, x[n])
    List(Kind, usize),
    Bytes(usize),
}

impl Code {
    fn parse(c: &str) -> Code {
        if let Some(k) = Kind::parse(c) {
            return Code::Scalar(k);
        }
        match c {
            "v3" => return Code::List(Kind::F32, 3),
            "v4" => return Code::List(Kind::F32, 4),
            "m4" => return Code::List(Kind::F32, 16),
            _ => {}
        }
        if let Some(n) = c.strip_prefix("bytes") {
            return Code::Bytes(n.parse().expect("bytes<n>"));
        }
        if c.ends_with(']') {
            let (base, n) = c[..c.len() - 1].split_once('[').expect("x[n]");
            return Code::List(Kind::parse(base).expect("array base"), n.parse().unwrap());
        }
        panic!("unknown field code {c}")
    }
    fn size(&self) -> usize {
        match self {
            Code::Scalar(k) => k.size(),
            Code::List(k, n) => k.size() * n,
            Code::Bytes(n) => *n,
        }
    }
}

/// Ordered struct layout: list of (name, code).
pub struct Spec {
    pub name: &'static str,
    fields: Vec<(&'static str, Code, usize)>,
    pub size: usize,
}

impl Spec {
    pub fn new(name: &'static str, fields: &[(&'static str, &'static str)]) -> Spec {
        Spec::sized(name, fields, None)
    }
    pub fn sized(
        name: &'static str,
        fields: &[(&'static str, &'static str)],
        size: Option<usize>,
    ) -> Spec {
        let mut off = 0;
        let mut out = Vec::new();
        for (n, c) in fields {
            let code = Code::parse(c);
            let sz = code.size();
            out.push((*n, code, off));
            off += sz;
        }
        if let Some(s) = size {
            assert!(off <= s, "{name}: fields {off} > size {s}");
        }
        Spec {
            name,
            fields: out,
            size: size.unwrap_or(off),
        }
    }
    /// Field list built at runtime (owned names leaked once; specs are static).
    pub fn from_owned(name: &'static str, fields: Vec<(String, String)>) -> Spec {
        let f: Vec<(&'static str, &'static str)> = fields
            .into_iter()
            .map(|(a, b)| -> (&'static str, &'static str) {
                (Box::leak(a.into_boxed_str()), Box::leak(b.into_boxed_str()))
            })
            .collect();
        Spec::new(name, &f)
    }
    pub fn offset(&self, field: &str) -> usize {
        self.fields
            .iter()
            .find(|(n, _, _)| *n == field)
            .map(|x| x.2)
            .expect("field")
    }
    pub fn unpack(&self, data: &[u8], off: usize) -> Dict {
        let mut d = Dict::new();
        for (n, code, o) in &self.fields {
            let b = &data[off + o..off + o + code.size()];
            let v = match code {
                Code::Scalar(k) => k.read(b),
                Code::List(k, cnt) => {
                    Value::List((0..*cnt).map(|i| k.read(&b[i * k.size()..])).collect())
                }
                Code::Bytes(_) => Value::Bytes(b.to_vec()),
            };
            d.0.push((Value::Str(n.to_string()), v));
        }
        d
    }
}

/// Typed access to the Python dicts produced by `Spec::unpack`.
pub trait Fields {
    fn int(&self, k: &str) -> i128;
    fn u(&self, k: &str) -> u64 {
        self.int(k) as u64
    }
    fn i(&self, k: &str) -> i64 {
        self.int(k) as i64
    }
    fn f(&self, k: &str) -> f64;
    fn list_f(&self, k: &str) -> Vec<f64>;
    fn list_i(&self, k: &str) -> Vec<i128>;
    fn bytes(&self, k: &str) -> Vec<u8>;
}

impl Fields for Dict {
    fn int(&self, k: &str) -> i128 {
        self.get(k)
            .and_then(|v| v.as_int())
            .unwrap_or_else(|| panic!("field {k} not an int"))
    }
    fn f(&self, k: &str) -> f64 {
        self.get(k)
            .and_then(|v| v.as_f64())
            .unwrap_or_else(|| panic!("field {k} not a float"))
    }
    fn list_f(&self, k: &str) -> Vec<f64> {
        self.get(k)
            .and_then(|v| v.as_seq())
            .map(|s| s.iter().map(|x| x.as_f64().unwrap()).collect())
            .unwrap_or_else(|| panic!("field {k} not a list"))
    }
    fn list_i(&self, k: &str) -> Vec<i128> {
        self.get(k)
            .and_then(|v| v.as_seq())
            .map(|s| s.iter().map(|x| x.as_int().unwrap()).collect())
            .unwrap_or_else(|| panic!("field {k} not a list"))
    }
    fn bytes(&self, k: &str) -> Vec<u8> {
        self.get(k)
            .and_then(|v| v.as_bytes())
            .map(|b| b.to_vec())
            .unwrap_or_else(|| panic!("field {k} not bytes"))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Claim {
    pub start: usize,
    pub end: usize,
    pub label: String,
    pub part: &'static str,
}

impl ToValue for Claim {
    fn to_value(&self) -> Value {
        let mut d = Dict::new();
        d.set("start", self.start);
        d.set("end", self.end);
        d.set("label", self.label.as_str());
        d.set("part", self.part);
        Value::Obj(Box::new(Obj {
            class: "Claim".into(),
            fields: d,
        }))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Res {
    pub r#virtual: Vec<u8>,
    pub physical: Vec<u8>,
    pub claims: Vec<Claim>,
}

impl ToValue for Res {
    /// Python `Res` without its `cache` memo.
    fn to_value(&self) -> Value {
        let mut d = Dict::new();
        d.set("virtual", Value::Bytes(self.r#virtual.clone()));
        d.set("physical", Value::Bytes(self.physical.clone()));
        d.set(
            "claims",
            Value::List(self.claims.iter().map(|c| c.to_value()).collect()),
        );
        Value::Obj(Box::new(Obj {
            class: "Res".into(),
            fields: d,
        }))
    }
}

/// numpy dtype of `Res::array` items: a plain dtype or a raw record of n bytes (structured dtypes).
impl Res {
    pub fn new(r#virtual: Vec<u8>, physical: Vec<u8>) -> Res {
        Res {
            r#virtual,
            physical,
            claims: Vec::new(),
        }
    }

    /// (segment, offset, part)
    pub fn resolve(&self, ptr: u64, size: usize) -> RResult<(&[u8], usize, &'static str)> {
        let seg = ptr >> 28;
        let (buf, part, off): (&[u8], &'static str, i128) = if seg == 5 {
            (&self.r#virtual, "cpu", ptr as i128 - VIRTUAL_BASE as i128)
        } else if seg == 6 {
            (&self.physical, "gpu", ptr as i128 - PHYSICAL_BASE as i128)
        } else {
            return Err(format!("invalid resource pointer 0x{ptr:X}"));
        };
        if off < 0 || off + size as i128 > buf.len() as i128 {
            return Err(format!(
                "pointer 0x{ptr:X}+{size} outside {part} segment ({} bytes)",
                buf.len()
            ));
        }
        Ok((buf, off as usize, part))
    }

    pub fn claim(&mut self, ptr: u64, size: i128, label: &str) -> RResult<()> {
        if size <= 0 {
            return Ok(());
        }
        let (_, off, part) = self.resolve(ptr, size as usize)?;
        self.claims.push(Claim {
            start: off,
            end: off + size as usize,
            label: label.to_string(),
            part,
        });
        Ok(())
    }

    pub fn bytes_at(&mut self, ptr: u64, size: usize, label: Option<&str>) -> RResult<Vec<u8>> {
        let (buf, off, _) = self.resolve(ptr, size)?;
        let out = buf[off..off + size].to_vec();
        if let Some(l) = label {
            self.claim(ptr, size as i128, l)?;
        }
        Ok(out)
    }

    pub fn fields(&mut self, ptr: u64, spec: &Spec, label: Option<&str>) -> RResult<Dict> {
        let (buf, off, _) = self.resolve(ptr, spec.size)?;
        let mut d = spec.unpack(buf, off);
        self.claim(ptr, spec.size as i128, label.unwrap_or(spec.name))?;
        d.set("_ptr", ptr);
        Ok(d)
    }

    /// `Res.array(ptr, dtype, count, label)` as a 1-D array (`count` items of `dtype`).
    pub fn array(
        &mut self,
        ptr: u64,
        dtype: DType,
        count: usize,
        label: Option<&str>,
    ) -> RResult<NdArray> {
        let n = dtype.size() * count;
        if count == 0 {
            return Ok(NdArray {
                dtype,
                shape: vec![0],
                data: vec![],
                descr: None,
            });
        }
        let (buf, off, _) = self.resolve(ptr, n)?;
        let data = buf[off..off + n].to_vec();
        if let Some(l) = label {
            self.claim(ptr, n as i128, l)?;
        }
        Ok(NdArray {
            dtype,
            shape: vec![count],
            data,
            descr: None,
        })
    }

    pub fn u64s(&mut self, ptr: u64, count: usize, label: Option<&str>) -> RResult<Vec<u64>> {
        Ok(self.array(ptr, DType::U64, count, label)?.to_u64())
    }

    pub fn string(&mut self, ptr: u64, label: &str) -> RResult<Option<String>> {
        if ptr == 0 {
            return Ok(None);
        }
        let maxlen = 4096;
        let (buf, off, _) = self.resolve(ptr, 1)?;
        let lim = (off + maxlen).min(buf.len());
        let end = match buf[off..lim].iter().position(|&b| b == 0) {
            Some(e) => off + e,
            None => return Err(format!("unterminated string at 0x{ptr:X}")),
        };
        let s = decode_name(&buf[off..end]);
        self.claim(ptr, (end - off + 1) as i128, label)?;
        Ok(Some(s))
    }
}

/// Windows-1252 for 0x80..=0x9F; unmapped bytes are `None`.
const CP1252_HIGH: [Option<char>; 32] = [
    Some('\u{20AC}'), None, Some('\u{201A}'), Some('\u{0192}'),
    Some('\u{201E}'), Some('\u{2026}'), Some('\u{2020}'), Some('\u{2021}'),
    Some('\u{02C6}'), Some('\u{2030}'), Some('\u{0160}'), Some('\u{2039}'),
    Some('\u{0152}'), None, Some('\u{017D}'), None,
    None, Some('\u{2018}'), Some('\u{2019}'), Some('\u{201C}'),
    Some('\u{201D}'), Some('\u{2022}'), Some('\u{2013}'), Some('\u{2014}'),
    Some('\u{02DC}'), Some('\u{2122}'), Some('\u{0161}'), Some('\u{203A}'),
    Some('\u{0153}'), None, Some('\u{017E}'), Some('\u{0178}'),
];

/// Resource names are normally UTF-8; older assets store Windows-1252 bytes.
fn decode_name(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => bytes
            .iter()
            .map(|&b| match b {
                0x80..=0x9F => CP1252_HIGH[b as usize - 0x80].unwrap_or('?'),
                _ => b as char,
            })
            .collect(),
    }
}

pub fn check_count(n: i128, limit: i128, what: &str) -> RResult<usize> {
    if n < 0 || n > limit {
        return Err(format!("implausible {what} count {n}"));
    }
    Ok(n as usize)
}

/// Reshape helper: same data, new shape.
pub fn reshape(mut a: NdArray, shape: Vec<usize>) -> NdArray {
    assert_eq!(shape.iter().product::<usize>(), a.size(), "reshape size");
    a.shape = shape;
    a
}

/// numpy `a.reshape(-1, k)`.
pub fn reshape_rows(a: NdArray, k: usize) -> NdArray {
    let n = a.size() / k;
    reshape(a, vec![n, k])
}

/// Row i of a 2-D array as a 1-D array (`a[i]`).
pub fn row(a: &NdArray, i: usize) -> NdArray {
    let k: usize = a.shape[1..].iter().product();
    let s = a.dtype.size() * k;
    NdArray {
        dtype: a.dtype,
        shape: a.shape[1..].to_vec(),
        data: a.data[i * s..(i + 1) * s].to_vec(),
        descr: a.descr.clone(),
    }
}

/// `a.tolist()` for a numeric array (Python ints for integer dtypes, floats for float dtypes).
pub fn tolist(a: &NdArray) -> Value {
    fn rec(a: &NdArray, dims: &[usize], base: usize) -> Value {
        if dims.is_empty() {
            return scalar_py(a, base);
        }
        let step: usize = dims[1..].iter().product();
        Value::List(
            (0..dims[0])
                .map(|i| rec(a, &dims[1..], base + i * step))
                .collect(),
        )
    }
    rec(a, &a.shape.clone(), 0)
}

/// Element i as a Python scalar (`int(x)`/`float(x)` / `.tolist()` element).
pub fn scalar_py(a: &NdArray, i: usize) -> Value {
    match a.dtype {
        DType::F16 | DType::F32 | DType::F64 => Value::Float(a.get_f64(i)),
        DType::Bool => Value::Bool(a.data[i] != 0),
        _ => Value::Int(a.get_int(i)),
    }
}

/// Python `repr(s)` for a str (or `None`).
pub fn py_repr_opt(s: Option<&str>) -> String {
    match s {
        None => "None".into(),
        Some(s) => py_repr_str(s),
    }
}

/// Python `repr(str)`.
pub fn py_repr_str(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == q => {
                out.push('\\');
                out.push(c)
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push(q);
    out
}

/// numpy `a.astype(dtype)` (C casts: float->int truncates toward zero, int->int wraps).
pub fn astype(a: &NdArray, dt: DType) -> NdArray {
    if a.dtype == dt {
        return a.clone();
    }
    let n = a.size();
    let is_float = |d: DType| matches!(d, DType::F16 | DType::F32 | DType::F64);
    let mut data = Vec::with_capacity(n * dt.size());
    for i in 0..n {
        if is_float(dt) {
            let v = if is_float(a.dtype) {
                a.get_f64(i)
            } else {
                a.get_int(i) as f64
            };
            match dt {
                DType::F32 => data.extend_from_slice(&(v as f32).to_le_bytes()),
                DType::F64 => data.extend_from_slice(&v.to_le_bytes()),
                _ => panic!("astype to f16 unsupported"),
            }
        } else {
            let v: i128 = if is_float(a.dtype) {
                let f = a.get_f64(i);
                if f.is_nan() {
                    0
                } else {
                    f.trunc() as i128
                }
            } else if a.dtype == DType::Bool {
                a.data[i] as i128
            } else {
                a.get_int(i)
            };
            match dt {
                DType::Bool => data.push((v != 0) as u8),
                DType::U8 | DType::I8 => data.push(v as u8),
                DType::U16 | DType::I16 => data.extend_from_slice(&(v as u16).to_le_bytes()),
                DType::U32 | DType::I32 => data.extend_from_slice(&(v as u32).to_le_bytes()),
                DType::U64 | DType::I64 => data.extend_from_slice(&(v as u64).to_le_bytes()),
                _ => unreachable!(),
            }
        }
    }
    NdArray {
        dtype: dt,
        shape: a.shape.clone(),
        data,
        descr: None,
    }
}

/// `a[:, :k]` of a 2-D array (copy).
pub fn cols(a: &NdArray, k: usize) -> NdArray {
    let (n, m) = (a.shape[0], a.shape[1]);
    let k = k.min(m);
    let s = a.dtype.size();
    let mut data = Vec::with_capacity(n * k * s);
    for r in 0..n {
        data.extend_from_slice(&a.data[(r * m) * s..(r * m + k) * s]);
    }
    NdArray {
        dtype: a.dtype,
        shape: vec![n, k],
        data,
        descr: None,
    }
}

/// float32 array from Python floats (`np.array(vals, np.float32)`).
pub fn f32_array(vals: &[f64]) -> NdArray {
    let v: Vec<f32> = vals.iter().map(|&x| x as f32).collect();
    NdArray::from_f32(vec![v.len()], &v)
}

/// `_m4(vals)`: row-major 16 floats -> 4x4 float32 column-vector matrix (transpose).
pub fn m4(vals: &[f32]) -> NdArray {
    let mut out = [0f32; 16];
    for r in 0..4 {
        for c in 0..4 {
            out[r * 4 + c] = vals[c * 4 + r];
        }
    }
    NdArray::from_f32(vec![4, 4], &out)
}

#[cfg(test)]
mod tests {
    use super::decode_name;

    #[test]
    fn decode_name_falls_back_to_cp1252() {
        assert_eq!(decode_name(b"Preto Thiago\xb3D"), "Preto Thiago\u{b3}D");
        assert_eq!(decode_name("Cr\u{e9}ditos".as_bytes()), "Cr\u{e9}ditos");
    }
}
