//! Python-like dynamic values.
//!
//! Two uses:
//! 1. `extras` dictionaries of the IR and other plain parsed data the Python code keeps in dicts/lists, where
//!    insertion order, int/float distinction and tuple/list distinction matter for byte-exact output.
//! 2. Golden records written by `tools/rustport/trace.py` (the exact JSON encoding is documented there), so each
//!    ported function can be checked bit for bit against the Python implementation.

use base64::Engine;
use std::fmt;

/// numpy dtype (little-endian only; the golden encoder writes `dtype.str`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DType {
    Bool,
    U8,
    I8,
    U16,
    I16,
    U32,
    I32,
    U64,
    I64,
    F16,
    F32,
    F64,
    /// raw record of n bytes (numpy void / structured dtype; see `NdArray::descr`)
    Void(usize),
}

impl DType {
    pub fn size(self) -> usize {
        match self {
            DType::Bool | DType::U8 | DType::I8 => 1,
            DType::U16 | DType::I16 | DType::F16 => 2,
            DType::U32 | DType::I32 | DType::F32 => 4,
            DType::U64 | DType::I64 | DType::F64 => 8,
            DType::Void(n) => n,
        }
    }
    pub fn parse(s: &str) -> Result<DType, String> {
        let t = s.trim_start_matches(['<', '|', '=']);
        Ok(match t {
            "b1" => DType::Bool,
            "u1" => DType::U8,
            "i1" => DType::I8,
            "u2" => DType::U16,
            "i2" => DType::I16,
            "u4" => DType::U32,
            "i4" => DType::I32,
            "u8" => DType::U64,
            "i8" => DType::I64,
            "f2" => DType::F16,
            "f4" => DType::F32,
            "f8" => DType::F64,
            v if v.starts_with('V') => {
                DType::Void(v[1..].parse().map_err(|_| format!("bad dtype {s}"))?)
            }
            _ => return Err(format!("unsupported dtype {s}")),
        })
    }
    pub fn numpy_str(self) -> String {
        if let DType::Void(n) = self {
            return format!("|V{n}");
        }
        match self {
            DType::Bool => "|b1",
            DType::U8 => "|u1",
            DType::I8 => "|i1",
            DType::U16 => "<u2",
            DType::I16 => "<i2",
            DType::U32 => "<u4",
            DType::I32 => "<i4",
            DType::U64 => "<u8",
            DType::I64 => "<i8",
            DType::F16 => "<f2",
            DType::F32 => "<f4",
            DType::F64 => "<f8",
            DType::Void(_) => unreachable!(),
        }
        .to_string()
    }
}

/// A C-order numpy array (or a numpy scalar when `shape` is empty), stored as raw little-endian bytes.
#[derive(Clone, PartialEq)]
pub struct NdArray {
    pub dtype: DType,
    pub shape: Vec<usize>,
    pub data: Vec<u8>,
    /// numpy `dtype.descr` as JSON for structured dtypes (field names/types), else None
    pub descr: Option<String>,
}

macro_rules! typed_access {
    ($from:ident, $to:ident, $t:ty, $dt:expr) => {
        /// Build an array of this dtype from a flat slice (C order).
        pub fn $from(shape: Vec<usize>, v: &[$t]) -> NdArray {
            assert_eq!(
                shape.iter().product::<usize>(),
                v.len(),
                "shape does not match data"
            );
            let mut data = Vec::with_capacity(v.len() * std::mem::size_of::<$t>());
            for x in v {
                data.extend_from_slice(&x.to_le_bytes());
            }
            NdArray {
                dtype: $dt,
                shape,
                data,
                descr: None,
            }
        }
        /// Flat copy of the elements; panics unless the dtype matches exactly.
        pub fn $to(&self) -> Vec<$t> {
            assert_eq!(self.dtype, $dt, "dtype mismatch");
            self.data
                .chunks_exact(std::mem::size_of::<$t>())
                .map(|c| <$t>::from_le_bytes(c.try_into().unwrap()))
                .collect()
        }
    };
}

impl NdArray {
    pub fn len(&self) -> usize {
        self.shape.first().copied().unwrap_or(1)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn size(&self) -> usize {
        self.shape.iter().product()
    }
    typed_access!(from_u8, to_u8, u8, DType::U8);
    typed_access!(from_i8, to_i8, i8, DType::I8);
    typed_access!(from_u16, to_u16, u16, DType::U16);
    typed_access!(from_i16, to_i16, i16, DType::I16);
    typed_access!(from_u32, to_u32, u32, DType::U32);
    typed_access!(from_i32, to_i32, i32, DType::I32);
    typed_access!(from_u64, to_u64, u64, DType::U64);
    typed_access!(from_i64, to_i64, i64, DType::I64);
    typed_access!(from_f32, to_f32, f32, DType::F32);
    typed_access!(from_f64, to_f64, f64, DType::F64);

    pub fn from_bool(shape: Vec<usize>, v: &[bool]) -> NdArray {
        NdArray {
            dtype: DType::Bool,
            shape,
            data: v.iter().map(|&b| b as u8).collect(),
            descr: None,
        }
    }

    /// Element i (flat index) widened to f64, any numeric dtype.
    pub fn get_f64(&self, i: usize) -> f64 {
        let s = self.dtype.size();
        let b = &self.data[i * s..(i + 1) * s];
        match self.dtype {
            DType::Bool | DType::U8 => b[0] as f64,
            DType::I8 => b[0] as i8 as f64,
            DType::U16 => u16::from_le_bytes([b[0], b[1]]) as f64,
            DType::I16 => i16::from_le_bytes([b[0], b[1]]) as f64,
            DType::U32 => u32::from_le_bytes(b.try_into().unwrap()) as f64,
            DType::I32 => i32::from_le_bytes(b.try_into().unwrap()) as f64,
            DType::U64 => u64::from_le_bytes(b.try_into().unwrap()) as f64,
            DType::I64 => i64::from_le_bytes(b.try_into().unwrap()) as f64,
            DType::F16 => f16_to_f64(u16::from_le_bytes([b[0], b[1]])),
            DType::F32 => f32::from_le_bytes(b.try_into().unwrap()) as f64,
            DType::F64 => f64::from_le_bytes(b.try_into().unwrap()),
            DType::Void(_) => f64::NAN,
        }
    }
    /// Element i (flat index) as i128, integer and bool dtypes only.
    pub fn get_int(&self, i: usize) -> i128 {
        let s = self.dtype.size();
        let b = &self.data[i * s..(i + 1) * s];
        match self.dtype {
            DType::Bool | DType::U8 => b[0] as i128,
            DType::I8 => b[0] as i8 as i128,
            DType::U16 => u16::from_le_bytes([b[0], b[1]]) as i128,
            DType::I16 => i16::from_le_bytes([b[0], b[1]]) as i128,
            DType::U32 => u32::from_le_bytes(b.try_into().unwrap()) as i128,
            DType::I32 => i32::from_le_bytes(b.try_into().unwrap()) as i128,
            DType::U64 => u64::from_le_bytes(b.try_into().unwrap()) as i128,
            DType::I64 => i64::from_le_bytes(b.try_into().unwrap()) as i128,
            _ => panic!("get_int on float array"),
        }
    }
    /// All elements widened to f64 (any numeric dtype).
    pub fn as_f64_vec(&self) -> Vec<f64> {
        (0..self.size()).map(|i| self.get_f64(i)).collect()
    }
}

pub fn f16_to_f64(h: u16) -> f64 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let e = ((h >> 10) & 0x1F) as i32;
    let m = (h & 0x3FF) as f64;
    if e == 0 {
        sign * m * 2f64.powi(-24)
    } else if e == 31 {
        if m == 0.0 {
            sign * f64::INFINITY
        } else {
            f64::NAN
        }
    } else {
        sign * (1.0 + m / 1024.0) * 2f64.powi(e - 15)
    }
}

impl Default for NdArray {
    /// Empty float64 array of shape (0,).
    fn default() -> Self {
        NdArray {
            dtype: DType::F64,
            shape: vec![0],
            data: vec![],
            descr: None,
        }
    }
}

impl Default for Value {
    fn default() -> Self {
        Value::None
    }
}

impl fmt::Debug for NdArray {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "ndarray({}, {:?}, {} bytes)",
            self.dtype.numpy_str(),
            self.shape,
            self.data.len()
        )
    }
}

/// Python object with named attributes (dataclass, namedtuple or plain object), in definition order.
#[derive(Clone, Debug, PartialEq)]
pub struct Obj {
    pub class: String,
    pub fields: Dict,
}

/// Insertion-ordered dict with arbitrary keys (Python dict semantics for the key types used here).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dict(pub Vec<(Value, Value)>);

impl Dict {
    pub fn new() -> Dict {
        Dict(Vec::new())
    }
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0
            .iter()
            .find(|(k, _)| matches!(k, Value::Str(s) if s == key))
            .map(|(_, v)| v)
    }
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        self.0
            .iter_mut()
            .find(|(k, _)| matches!(k, Value::Str(s) if s == key))
            .map(|(_, v)| v)
    }
    pub fn get_key(&self, key: &Value) -> Option<&Value> {
        self.0.iter().find(|(k, _)| k.py_eq(key)).map(|(_, v)| v)
    }
    pub fn contains(&self, key: &str) -> bool {
        self.get(key).is_some()
    }
    /// Python `d[key] = value`: replaces in place (keeping position) or appends.
    pub fn set(&mut self, key: impl Into<Value>, value: impl Into<Value>) {
        let key = key.into();
        let value = value.into();
        if let Some(slot) = self.0.iter_mut().find(|(k, _)| k.py_eq(&key)) {
            slot.1 = value;
        } else {
            self.0.push((key, value));
        }
    }
    pub fn remove(&mut self, key: &str) -> Option<Value> {
        let i = self
            .0
            .iter()
            .position(|(k, _)| matches!(k, Value::Str(s) if s == key))?;
        Some(self.0.remove(i).1)
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = (&Value, &Value)> {
        self.0.iter().map(|(k, v)| (k, v))
    }
    pub fn keys_str(&self) -> impl Iterator<Item = &str> {
        self.0.iter().filter_map(|(k, _)| k.as_str())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    None,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(String),
    Bytes(Vec<u8>),
    List(Vec<Value>),
    Tuple(Vec<Value>),
    Set(Vec<Value>),
    Dict(Dict),
    /// numpy array; a numpy scalar is `Np` (0-d)
    Nd(NdArray),
    Np(NdArray),
    /// numpy object array: shape, flat elements
    NdObj(Vec<usize>, Vec<Value>),
    Obj(Box<Obj>),
    Enum(String, Box<Value>),
    Fn(String),
    /// argument the tracer deliberately did not record (class name)
    Skip(String),
    Cycle(String),
}

impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Bool(v)
    }
}
impl From<f64> for Value {
    fn from(v: f64) -> Self {
        Value::Float(v)
    }
}
impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Value::Str(v.to_string())
    }
}
impl From<String> for Value {
    fn from(v: String) -> Self {
        Value::Str(v)
    }
}
impl From<Dict> for Value {
    fn from(v: Dict) -> Self {
        Value::Dict(v)
    }
}
impl From<NdArray> for Value {
    fn from(v: NdArray) -> Self {
        Value::Nd(v)
    }
}
impl From<Vec<Value>> for Value {
    fn from(v: Vec<Value>) -> Self {
        Value::List(v)
    }
}
impl From<Vec<u8>> for Value {
    fn from(v: Vec<u8>) -> Self {
        Value::Bytes(v)
    }
}
macro_rules! int_from {
    ($($t:ty),*) => {$(impl From<$t> for Value { fn from(v: $t) -> Self { Value::Int(v as i128) } })*};
}
int_from!(u8, i8, u16, i16, u32, i32, u64, i64, usize, isize, i128);
impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(v: Option<T>) -> Self {
        v.map(Into::into).unwrap_or(Value::None)
    }
}

impl Value {
    pub fn is_none(&self) -> bool {
        matches!(self, Value::None)
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_int(&self) -> Option<i128> {
        match self {
            Value::Int(i) => Some(*i),
            Value::Bool(b) => Some(*b as i128),
            Value::Np(a) if !matches!(a.dtype, DType::F16 | DType::F32 | DType::F64) => {
                Some(a.get_int(0))
            }
            _ => None,
        }
    }
    /// Python `float(x)` for ints, floats and numpy scalars.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Float(f) => Some(*f),
            Value::Int(i) => Some(*i as f64),
            Value::Bool(b) => Some(*b as u8 as f64),
            Value::Np(a) => Some(a.get_f64(0)),
            _ => None,
        }
    }
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            Value::Np(a) if a.dtype == DType::Bool => Some(a.data[0] != 0),
            _ => None,
        }
    }
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Value::Bytes(b) => Some(b),
            _ => None,
        }
    }
    /// Elements of a list, tuple or set.
    pub fn as_seq(&self) -> Option<&[Value]> {
        match self {
            Value::List(v) | Value::Tuple(v) | Value::Set(v) => Some(v),
            _ => None,
        }
    }
    pub fn as_dict(&self) -> Option<&Dict> {
        match self {
            Value::Dict(d) => Some(d),
            _ => None,
        }
    }
    pub fn as_dict_mut(&mut self) -> Option<&mut Dict> {
        match self {
            Value::Dict(d) => Some(d),
            _ => None,
        }
    }
    pub fn as_nd(&self) -> Option<&NdArray> {
        match self {
            Value::Nd(a) | Value::Np(a) => Some(a),
            _ => None,
        }
    }
    pub fn as_obj(&self) -> Option<&Obj> {
        match self {
            Value::Obj(o) => Some(o),
            _ => None,
        }
    }
    /// Attribute of an object or item of a str-keyed dict.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Obj(o) => o.fields.get(key),
            Value::Dict(d) => d.get(key),
            _ => None,
        }
    }
    /// Like `get` but panics with the path on absence; convenient in golden tests.
    pub fn at(&self, key: &str) -> &Value {
        self.get(key)
            .unwrap_or_else(|| panic!("missing attribute/key {key:?} in {}", self.kind()))
    }
    pub fn idx(&self, i: usize) -> &Value {
        &self
            .as_seq()
            .unwrap_or_else(|| panic!("not a sequence: {}", self.kind()))[i]
    }
    pub fn kind(&self) -> String {
        match self {
            Value::None => "None".into(),
            Value::Bool(_) => "bool".into(),
            Value::Int(_) => "int".into(),
            Value::Float(_) => "float".into(),
            Value::Str(_) => "str".into(),
            Value::Bytes(_) => "bytes".into(),
            Value::List(_) => "list".into(),
            Value::Tuple(_) => "tuple".into(),
            Value::Set(_) => "set".into(),
            Value::Dict(_) => "dict".into(),
            Value::Nd(a) => format!("ndarray[{}]", a.dtype.numpy_str()),
            Value::Np(a) => format!("np.{}", a.dtype.numpy_str()),
            Value::NdObj(..) => "ndarray[object]".into(),
            Value::Obj(o) => o.class.clone(),
            Value::Enum(c, _) => format!("enum {c}"),
            Value::Fn(n) => format!("function {n}"),
            Value::Skip(c) => format!("skipped {c}"),
            Value::Cycle(c) => format!("cycle {c}"),
        }
    }
    /// Python equality for dict keys (int == float == bool where Python says so, tuple == tuple, str == str).
    pub fn py_eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Tuple(a), Value::Tuple(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.py_eq(y))
            }
            (Value::None, Value::None) => true,
            _ => match (self.as_f64(), other.as_f64()) {
                (Some(a), Some(b)) => a == b,
                _ => self == other,
            },
        }
    }

    // ------------------------------------------------------------------ golden JSON decoding
    pub fn from_json(j: &serde_json::Value) -> Result<Value, String> {
        use serde_json::Value as J;
        Ok(match j {
            J::Null => Value::None,
            J::Bool(b) => Value::Bool(*b),
            J::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Value::Int(i as i128)
                } else if let Some(u) = n.as_u64() {
                    Value::Int(u as i128)
                } else {
                    return Err(format!(
                        "unexpected JSON float {n} (floats are encoded as $f)"
                    ));
                }
            }
            J::String(s) => Value::Str(s.clone()),
            J::Array(a) => Value::List(a.iter().map(Value::from_json).collect::<Result<_, _>>()?),
            J::Object(o) => {
                let (tag, body) = match o.iter().next() {
                    Some(kv) => kv,
                    None => return Err("empty object in golden JSON".into()),
                };
                let seq = |b: &J| -> Result<Vec<Value>, String> {
                    b.as_array()
                        .ok_or("expected array")?
                        .iter()
                        .map(Value::from_json)
                        .collect()
                };
                match tag.as_str() {
                    "$f" => {
                        let s = body.as_str().ok_or("$f")?;
                        Value::Float(f64::from_bits(
                            u64::from_str_radix(s, 16).map_err(|e| e.to_string())?,
                        ))
                    }
                    "$i" => Value::Int(
                        body.as_str()
                            .ok_or("$i")?
                            .parse()
                            .map_err(|e| format!("$i: {e}"))?,
                    ),
                    "$b" => Value::Bytes(b64(body.as_str().ok_or("$b")?)?),
                    "$t" => Value::Tuple(seq(body)?),
                    "$s" => Value::Set(seq(body)?),
                    "$d" => {
                        let mut d = Dict::new();
                        for kv in body.as_array().ok_or("$d")? {
                            let kv = kv.as_array().ok_or("$d item")?;
                            d.0.push((Value::from_json(&kv[0])?, Value::from_json(&kv[1])?));
                        }
                        Value::Dict(d)
                    }
                    "$nd" | "$np" => {
                        let a = body.as_array().ok_or("$nd")?;
                        let dtype = DType::parse(a[0].as_str().ok_or("dtype")?)?;
                        let (shape, data) = if tag == "$nd" {
                            let shape = a[1]
                                .as_array()
                                .ok_or("shape")?
                                .iter()
                                .map(|x| x.as_u64().map(|v| v as usize).ok_or("shape item"))
                                .collect::<Result<Vec<_>, _>>()?;
                            (shape, b64(a[2].as_str().ok_or("data")?)?)
                        } else {
                            (vec![], b64(a[1].as_str().ok_or("data")?)?)
                        };
                        let descr = if tag == "$nd" {
                            a.get(3).map(|d| d.to_string())
                        } else {
                            None
                        };
                        let arr = NdArray {
                            dtype,
                            shape,
                            data,
                            descr,
                        };
                        if tag == "$nd" {
                            Value::Nd(arr)
                        } else {
                            Value::Np(arr)
                        }
                    }
                    "$ndo" => {
                        let a = body.as_array().ok_or("$ndo")?;
                        let shape = a[0]
                            .as_array()
                            .ok_or("shape")?
                            .iter()
                            .map(|x| x.as_u64().unwrap() as usize)
                            .collect();
                        Value::NdObj(shape, seq(&a[1])?)
                    }
                    "$o" => {
                        let class = body.as_str().ok_or("$o")?.to_string();
                        let mut fields = Dict::new();
                        if let Some(J::Object(f)) = o.get("f") {
                            for (k, v) in f {
                                fields.0.push((Value::Str(k.clone()), Value::from_json(v)?));
                            }
                        }
                        Value::Obj(Box::new(Obj { class, fields }))
                    }
                    "$e" => {
                        let a = body.as_array().ok_or("$e")?;
                        Value::Enum(
                            a[0].as_str().unwrap_or("").into(),
                            Box::new(Value::from_json(&a[1])?),
                        )
                    }
                    "$fn" => Value::Fn(body.as_str().unwrap_or("").into()),
                    "$skip" => Value::Skip(body.as_str().unwrap_or("").into()),
                    "$cycle" => Value::Cycle(body.as_str().unwrap_or("").into()),
                    other => return Err(format!("unknown golden tag {other}")),
                }
            }
        })
    }

    /// Encode in the same JSON form as the Python tracer (for writing Rust-side dumps).
    pub fn to_json(&self) -> serde_json::Value {
        use serde_json::{json, Value as J};
        let enc = base64::engine::general_purpose::STANDARD;
        match self {
            Value::None => J::Null,
            Value::Bool(b) => J::Bool(*b),
            Value::Int(i) => {
                if *i >= i64::MIN as i128 && *i <= i64::MAX as i128 {
                    json!(*i as i64)
                } else if *i >= 0 && *i <= u64::MAX as i128 {
                    json!(*i as u64)
                } else {
                    json!({"$i": i.to_string()})
                }
            }
            Value::Float(f) => json!({"$f": format!("{:016x}", f.to_bits())}),
            Value::Str(s) => J::String(s.clone()),
            Value::Bytes(b) => json!({"$b": enc.encode(b)}),
            Value::List(v) => J::Array(v.iter().map(Value::to_json).collect()),
            Value::Tuple(v) => json!({"$t": v.iter().map(Value::to_json).collect::<Vec<_>>()}),
            Value::Set(v) => json!({"$s": v.iter().map(Value::to_json).collect::<Vec<_>>()}),
            Value::Dict(d) => {
                json!({"$d": d.0.iter().map(|(k, v)| json!([k.to_json(), v.to_json()])).collect::<Vec<_>>()})
            }
            Value::Nd(a) => match &a.descr {
                Some(d) => json!({"$nd": [a.dtype.numpy_str(), a.shape, enc.encode(&a.data),
                                          serde_json::from_str::<J>(d).unwrap_or(J::Null)]}),
                None => json!({"$nd": [a.dtype.numpy_str(), a.shape, enc.encode(&a.data)]}),
            },
            Value::Np(a) => json!({"$np": [a.dtype.numpy_str(), enc.encode(&a.data)]}),
            Value::NdObj(s, v) => {
                json!({"$ndo": [s, v.iter().map(Value::to_json).collect::<Vec<_>>()]})
            }
            Value::Obj(o) => {
                let mut f = serde_json::Map::new();
                for (k, v) in &o.fields.0 {
                    f.insert(k.as_str().unwrap_or("?").to_string(), v.to_json());
                }
                json!({"$o": o.class, "f": f})
            }
            Value::Enum(c, v) => json!({"$e": [c, v.to_json()]}),
            Value::Fn(n) => json!({"$fn": n}),
            Value::Skip(c) => json!({"$skip": c}),
            Value::Cycle(c) => json!({"$cycle": c}),
        }
    }
}

fn b64(s: &str) -> Result<Vec<u8>, String> {
    base64::engine::general_purpose::STANDARD
        .decode(s)
        .map_err(|e| e.to_string())
}

/// Options for `diff`.
#[derive(Clone, Default)]
pub struct DiffOptions {
    /// treat list and tuple as the same container type
    pub seq_lenient: bool,
    /// dict keys / object attributes to skip anywhere
    pub ignore: Vec<String>,
    /// stop after this many differences (0 = 50)
    pub max: usize,
    /// compare numpy scalars with Python int/float by value (dtype of scalars not checked)
    pub num_lenient: bool,
}

/// Exact structural comparison (floats by bit pattern, arrays by dtype, shape and bytes).
/// Returns human-readable differences with paths like `/drawable/lods/0/models/1`.
pub fn diff(expected: &Value, actual: &Value, opts: &DiffOptions) -> Vec<String> {
    let mut out = Vec::new();
    let max = if opts.max == 0 { 50 } else { opts.max };
    diff_into(expected, actual, "", opts, &mut out, max);
    out
}

fn diff_into(e: &Value, a: &Value, path: &str, o: &DiffOptions, out: &mut Vec<String>, max: usize) {
    if out.len() >= max {
        return;
    }
    let p = |s: &str| format!("{path}/{s}");
    match (e, a) {
        (Value::Float(x), Value::Float(y)) => {
            if x.to_bits() != y.to_bits() && !(x.is_nan() && y.is_nan()) {
                out.push(format!("{path}: expected {x:?} got {y:?}"));
            }
        }
        (Value::List(x), Value::List(y))
        | (Value::Tuple(x), Value::Tuple(y))
        | (Value::Set(x), Value::Set(y)) => diff_seq(x, y, path, o, out, max),
        (Value::List(x), Value::Tuple(y)) | (Value::Tuple(x), Value::List(y)) if o.seq_lenient => {
            diff_seq(x, y, path, o, out, max)
        }
        (Value::Dict(x), Value::Dict(y)) => diff_dict(x, y, path, o, out, max),
        (Value::Obj(x), Value::Obj(y)) => {
            if x.class != y.class {
                out.push(format!("{path}: class {} vs {}", x.class, y.class));
            }
            diff_dict(&x.fields, &y.fields, path, o, out, max)
        }
        (Value::Nd(x), Value::Nd(y)) | (Value::Np(x), Value::Np(y)) => {
            if x.dtype != y.dtype || x.shape != y.shape || x.descr != y.descr {
                out.push(format!(
                    "{path}: array {}{:?} vs {}{:?}",
                    x.dtype.numpy_str(),
                    x.shape,
                    y.dtype.numpy_str(),
                    y.shape
                ));
            } else if x.data != y.data {
                let s = x.dtype.size();
                let i = (0..x.size())
                    .find(|&i| x.data[i * s..(i + 1) * s] != y.data[i * s..(i + 1) * s])
                    .unwrap();
                let n = (0..x.size())
                    .filter(|&i| x.data[i * s..(i + 1) * s] != y.data[i * s..(i + 1) * s])
                    .count();
                out.push(format!(
                    "{path}: {n} of {} elements differ; first at flat index {i}: expected {} got {}",
                    x.size(),
                    x.get_f64(i),
                    y.get_f64(i)
                ));
            }
        }
        (Value::NdObj(s1, x), Value::NdObj(s2, y)) => {
            if s1 != s2 {
                out.push(format!("{path}: object array shape {s1:?} vs {s2:?}"));
            } else {
                diff_seq(x, y, path, o, out, max)
            }
        }
        (Value::Enum(c1, x), Value::Enum(c2, y)) => {
            if c1 != c2 {
                out.push(format!("{path}: enum {c1} vs {c2}"));
            }
            diff_into(x, y, &p("value"), o, out, max)
        }
        (Value::Skip(_), _) | (_, Value::Skip(_)) => {}
        (Value::Np(_), Value::Float(_) | Value::Int(_))
        | (Value::Float(_) | Value::Int(_), Value::Np(_))
            if o.num_lenient =>
        {
            let (x, y) = (e.as_f64().unwrap(), a.as_f64().unwrap());
            if x.to_bits() != y.to_bits() && x != y {
                out.push(format!("{path}: expected {x:?} got {y:?}"));
            }
        }
        _ => {
            if e != a {
                out.push(format!("{path}: expected {} got {}", short(e), short(a)));
            }
        }
    }
}

fn diff_seq(
    x: &[Value],
    y: &[Value],
    path: &str,
    o: &DiffOptions,
    out: &mut Vec<String>,
    max: usize,
) {
    if x.len() != y.len() {
        out.push(format!("{path}: length {} vs {}", x.len(), y.len()));
    }
    for (i, (a, b)) in x.iter().zip(y).enumerate() {
        diff_into(a, b, &format!("{path}/{i}"), o, out, max);
    }
}

fn diff_dict(x: &Dict, y: &Dict, path: &str, o: &DiffOptions, out: &mut Vec<String>, max: usize) {
    for (k, v) in x.iter() {
        let ks = key_label(k);
        if o.ignore.iter().any(|i| *i == ks) {
            continue;
        }
        match y.get_key(k) {
            None => out.push(format!("{path}/{ks}: missing")),
            Some(w) => diff_into(v, w, &format!("{path}/{ks}"), o, out, max),
        }
    }
    for (k, _) in y.iter() {
        let ks = key_label(k);
        if !o.ignore.iter().any(|i| *i == ks) && x.get_key(k).is_none() {
            out.push(format!("{path}/{ks}: unexpected"));
        }
    }
    let kx: Vec<_> = x
        .iter()
        .map(|(k, _)| key_label(k))
        .filter(|k| !o.ignore.contains(k))
        .collect();
    let ky: Vec<_> = y
        .iter()
        .map(|(k, _)| key_label(k))
        .filter(|k| !o.ignore.contains(k))
        .collect();
    if kx != ky && out.len() < max && kx.len() == ky.len() {
        out.push(format!("{path}: key order {kx:?} vs {ky:?}"));
    }
}

fn key_label(k: &Value) -> String {
    match k {
        Value::Str(s) => s.clone(),
        other => short(other),
    }
}

pub fn short(v: &Value) -> String {
    let s = match v {
        Value::Str(s) => format!("{s:?}"),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => format!("{f:?}"),
        Value::Bool(b) => b.to_string(),
        Value::None => "None".into(),
        Value::Bytes(b) => format!("bytes[{}]", b.len()),
        other => format!("{}", other.kind()),
    };
    if s.len() > 120 {
        format!("{}...", &s[..120])
    } else {
        s
    }
}
