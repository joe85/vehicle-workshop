//! Port of rageconv/gta6/layout.py: core object model of GTA VI resources (typed allocation blocks).
//!
//! Nodes live in an arena (`graph::Arena`) and are addressed by `NodeId`; a pointer slot holds a `Ref`
//! (target node, delta, tag), null, or a plain integer kept verbatim (optr/tptr fields), exactly as the Python
//! `PtrValue`. Struct field values are `FV`s indexed by the schema's full field list (gaps included).
use crate::value::{Dict, Obj, Value};
use std::collections::HashMap;
use std::sync::Arc;

pub const CPU_BASE: u64 = 0x5000_0000;
pub const COOKIE: usize = 0x10;
pub const GPU_BASE: u64 = 0x6000_0000;

pub type NodeId = usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Cpu,
    Gpu,
}

impl Part {
    pub fn base(self) -> u64 {
        match self {
            Part::Cpu => CPU_BASE,
            Part::Gpu => GPU_BASE,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Part::Cpu => "cpu",
            Part::Gpu => "gpu",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ref {
    pub target: NodeId,
    pub delta: i64,
    pub tag: u64,
}

pub fn r(target: NodeId) -> FV {
    FV::Ref(Ref { target, delta: 0, tag: 0 })
}

pub fn ropt(target: Option<NodeId>) -> FV {
    target.map(r).unwrap_or(FV::Null)
}

/// A field value (Python object stored in `Node.fields`).
#[derive(Clone, Debug, PartialEq)]
pub enum FV {
    Null,
    Int(i128),
    F(f64),
    /// float32 NaN with its exact bit pattern (layout.F32NaN)
    NaN(u32),
    Bytes(Vec<u8>),
    List(Vec<FV>),
    Ref(Ref),
    /// unresolved pointer (reader only)
    Addr(u64, bool),
}

impl FV {
    pub fn int(&self) -> Option<i128> {
        match self {
            FV::Int(i) => Some(*i),
            _ => None,
        }
    }
    pub fn as_ref(&self) -> Option<Ref> {
        match self {
            FV::Ref(r) => Some(*r),
            _ => None,
        }
    }
    pub fn list(&self) -> &[FV] {
        match self {
            FV::List(v) => v,
            _ => &[],
        }
    }
    pub fn f64(&self) -> f64 {
        match self {
            FV::F(f) => *f,
            FV::Int(i) => *i as f64,
            FV::NaN(_) => f64::NAN,
            _ => panic!("not a number: {self:?}"),
        }
    }
    /// Python truthiness for the values used here.
    pub fn truthy(&self) -> bool {
        match self {
            FV::Null => false,
            FV::Int(i) => *i != 0,
            FV::F(f) => *f != 0.0,
            FV::NaN(_) => true,
            FV::Bytes(b) => !b.is_empty(),
            FV::List(v) => !v.is_empty(),
            FV::Ref(_) | FV::Addr(..) => true,
        }
    }
    pub fn floats(v: &[f64]) -> FV {
        FV::List(v.iter().map(|&x| FV::F(x)).collect())
    }
    pub fn ints<T: Copy + Into<i128>>(v: &[T]) -> FV {
        FV::List(v.iter().map(|&x| FV::Int(x.into())).collect())
    }

    /// A plain Python value (from golden extras) as a field value.
    pub fn from_value(v: &Value) -> FV {
        match v {
            Value::None => FV::Null,
            Value::Bool(b) => FV::Int(*b as i128),
            Value::Int(i) => FV::Int(*i),
            Value::Float(f) => FV::F(*f),
            Value::Bytes(b) => FV::Bytes(b.clone()),
            Value::List(x) | Value::Tuple(x) => FV::List(x.iter().map(FV::from_value).collect()),
            Value::Np(a) => {
                if matches!(
                    a.dtype,
                    crate::value::DType::F16 | crate::value::DType::F32 | crate::value::DType::F64
                ) {
                    FV::F(a.get_f64(0))
                } else {
                    FV::Int(a.get_int(0))
                }
            }
            Value::Nd(a) => {
                let float = matches!(
                    a.dtype,
                    crate::value::DType::F16 | crate::value::DType::F32 | crate::value::DType::F64
                );
                FV::List(
                    (0..a.size())
                        .map(|i| if float { FV::F(a.get_f64(i)) } else { FV::Int(a.get_int(i)) })
                        .collect(),
                )
            }
            Value::Obj(o) if o.class == "F32NaN" => {
                FV::NaN(o.fields.get("bits").and_then(|b| b.as_int()).unwrap_or(0x7FC0_0000) as u32)
            }
            other => panic!("field value from {}", other.kind()),
        }
    }

    /// Python value of a decoded field (Struct.decode result).
    pub fn to_value(&self) -> Value {
        match self {
            FV::Null => Value::None,
            FV::Int(i) => Value::Int(*i),
            FV::F(f) => Value::Float(*f),
            FV::NaN(bits) => {
                let mut d = Dict::new();
                d.set("bits", Value::Int(*bits as i128));
                Value::Obj(Box::new(Obj { class: "F32NaN".into(), fields: d }))
            }
            FV::Bytes(b) => Value::Bytes(b.clone()),
            FV::List(v) => Value::List(v.iter().map(FV::to_value).collect()),
            FV::Ref(_) => panic!("Ref has no plain value"),
            FV::Addr(v, t) => {
                let mut d = Dict::new();
                d.set("value", Value::Int(*v as i128));
                d.set("tagged", Value::Bool(*t));
                Value::Obj(Box::new(Obj { class: "Addr".into(), fields: d }))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scalar {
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

impl Scalar {
    pub fn parse(s: &str) -> Scalar {
        match s {
            "u8" => Scalar::U8,
            "i8" => Scalar::I8,
            "u16" => Scalar::U16,
            "i16" => Scalar::I16,
            "u32" => Scalar::U32,
            "i32" => Scalar::I32,
            "u64" => Scalar::U64,
            "i64" => Scalar::I64,
            "f32" => Scalar::F32,
            _ => panic!("scalar type {s}"),
        }
    }
    pub fn size(self) -> usize {
        match self {
            Scalar::U8 | Scalar::I8 => 1,
            Scalar::U16 | Scalar::I16 => 2,
            Scalar::U32 | Scalar::I32 | Scalar::F32 => 4,
            Scalar::U64 | Scalar::I64 => 8,
        }
    }
    pub fn pack(self, b: &mut [u8], v: &FV) {
        let n = self.size();
        if self == Scalar::F32 {
            let bits = match v {
                FV::NaN(bits) => *bits,
                FV::F(f) => (*f as f32).to_bits(),
                FV::Int(i) => (*i as f64 as f32).to_bits(),
                other => panic!("cannot pack {other:?} as f32"),
            };
            b[..4].copy_from_slice(&bits.to_le_bytes());
            return;
        }
        let i = match v {
            FV::Int(i) => *i,
            other => panic!("cannot pack {other:?} as {self:?}"),
        };
        let x = i as u64; // two's complement, low bytes
        b[..n].copy_from_slice(&x.to_le_bytes()[..n]);
    }
    pub fn unpack(self, b: &[u8]) -> FV {
        match self {
            Scalar::U8 => FV::Int(b[0] as i128),
            Scalar::I8 => FV::Int(b[0] as i8 as i128),
            Scalar::U16 => FV::Int(u16::from_le_bytes([b[0], b[1]]) as i128),
            Scalar::I16 => FV::Int(i16::from_le_bytes([b[0], b[1]]) as i128),
            Scalar::U32 => FV::Int(u32::from_le_bytes(b[..4].try_into().unwrap()) as i128),
            Scalar::I32 => FV::Int(i32::from_le_bytes(b[..4].try_into().unwrap()) as i128),
            Scalar::U64 => FV::Int(u64::from_le_bytes(b[..8].try_into().unwrap()) as i128),
            Scalar::I64 => FV::Int(i64::from_le_bytes(b[..8].try_into().unwrap()) as i128),
            Scalar::F32 => {
                let bits = u32::from_le_bytes(b[..4].try_into().unwrap());
                let f = f32::from_bits(bits);
                if f.is_nan() {
                    FV::NaN(bits)
                } else {
                    FV::F(f as f64)
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FType {
    Raw(usize),
    S(Scalar),
    Arr(Scalar, usize),
    Ptr,
    OPtr,
    TPtr,
}

impl FType {
    pub fn parse(t: &str) -> FType {
        if let Some(n) = t.strip_prefix("raw:") {
            return FType::Raw(n.parse().unwrap());
        }
        match t {
            "ptr" => return FType::Ptr,
            "optr" => return FType::OPtr,
            "tptr" => return FType::TPtr,
            _ => {}
        }
        if let Some((base, n)) = t.split_once('x') {
            return FType::Arr(Scalar::parse(base), n.parse().unwrap());
        }
        FType::S(Scalar::parse(t))
    }
    pub fn size(self) -> usize {
        match self {
            FType::Raw(n) => n,
            FType::S(s) => s.size(),
            FType::Arr(s, n) => s.size() * n,
            FType::Ptr | FType::OPtr | FType::TPtr => 8,
        }
    }
    pub fn is_ptr(self) -> bool {
        matches!(self, FType::Ptr | FType::OPtr | FType::TPtr)
    }
    /// synth._default
    pub fn default(self) -> FV {
        match self {
            FType::Raw(n) => FV::Bytes(vec![0; n]),
            FType::Ptr | FType::OPtr | FType::TPtr => FV::Null,
            FType::Arr(s, n) => FV::List(vec![if s == Scalar::F32 { FV::F(0.0) } else { FV::Int(0) }; n]),
            FType::S(Scalar::F32) => FV::F(0.0),
            FType::S(_) => FV::Int(0),
        }
    }
}

/// A fixed-size struct schema; gaps between declared fields become raw `_xx` fields.
#[derive(Debug)]
pub struct Struct {
    pub name: String,
    pub size: usize,
    pub align: usize,
    pub fields: Vec<(usize, String, FType)>,
    pub ptr_fields: Vec<usize>,
    index: HashMap<String, usize>,
}

impl Struct {
    pub fn new(name: &str, size: usize, fields: &[(usize, &str, &str)], align: usize) -> Struct {
        let mut decl: Vec<(usize, String, FType)> =
            fields.iter().map(|&(o, n, t)| (o, n.to_string(), FType::parse(t))).collect();
        // Python sorts (offset, name, type) tuples
        decl.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        let mut full = vec![];
        let mut pos = 0;
        for (off, n, t) in decl {
            if off < pos {
                panic!("{name}: field {n} at {off:#x} overlaps");
            }
            if off > pos {
                full.push((pos, format!("_{pos:02x}"), FType::Raw(off - pos)));
            }
            pos = off + t.size();
            full.push((off, n, t));
        }
        if pos > size {
            panic!("{name}: fields exceed size {size:#x}");
        }
        if pos < size {
            full.push((pos, format!("_{pos:02x}"), FType::Raw(size - pos)));
        }
        let ptr_fields = full.iter().enumerate().filter(|(_, f)| f.2.is_ptr()).map(|(i, _)| i).collect();
        let index = full.iter().enumerate().map(|(i, f)| (f.1.clone(), i)).collect();
        Struct { name: name.into(), size, align, fields: full, ptr_fields, index }
    }

    pub fn idx(&self, name: &str) -> Option<usize> {
        self.index.get(name).copied()
    }

    pub fn defaults(&self) -> Vec<FV> {
        self.fields.iter().map(|f| f.2.default()).collect()
    }

    /// Struct.decode -> field values in schema order.
    pub fn decode_fv(&self, buf: &[u8], off: usize) -> Result<Vec<FV>, String> {
        if off + self.size > buf.len() {
            return Err(format!(
                "{} at {:#x} (size {:#x}) passes the part end {:#x}",
                self.name,
                off,
                self.size,
                buf.len()
            ));
        }
        let mut out = Vec::with_capacity(self.fields.len());
        for (o, _, t) in &self.fields {
            let p = off + o;
            let q = |p: usize| u64::from_le_bytes(buf[p..p + 8].try_into().unwrap());
            out.push(match *t {
                FType::Raw(n) => FV::Bytes(buf[p..p + n].to_vec()),
                FType::Ptr => {
                    let v = q(p);
                    if v != 0 {
                        FV::Addr(v, false)
                    } else {
                        FV::Null
                    }
                }
                FType::OPtr => {
                    let v = q(p);
                    if (0x5000_0000..0x7000_0000).contains(&v) {
                        FV::Addr(v, false)
                    } else if v != 0 {
                        FV::Int(v as i128)
                    } else {
                        FV::Null
                    }
                }
                FType::TPtr => {
                    let v = q(p);
                    if v & !7 != 0 {
                        FV::Addr(v, true)
                    } else {
                        FV::Int(v as i128)
                    }
                }
                FType::Arr(s, k) => {
                    FV::List((0..k).map(|i| s.unpack(&buf[p + i * s.size()..])).collect())
                }
                FType::S(s) => s.unpack(&buf[p..]),
            });
        }
        Ok(out)
    }

    /// Struct.decode as a Python dict (field name -> value), for callers that work on plain values.
    pub fn decode(&self, buf: &[u8], off: usize) -> Result<Dict, String> {
        let v = self.decode_fv(buf, off)?;
        let mut d = Dict::new();
        for ((_, n, _), x) in self.fields.iter().zip(v) {
            d.set(n.as_str(), x.to_value());
        }
        Ok(d)
    }

    /// Struct.encode: bytes and (offset, pointer value) slots.
    pub fn encode(&self, values: &[FV]) -> (Vec<u8>, Vec<(usize, FV)>) {
        let mut b = vec![0u8; self.size];
        let mut ptrs = vec![];
        for ((o, n, t), v) in self.fields.iter().zip(values) {
            let o = *o;
            match *t {
                FType::Raw(k) => match v {
                    FV::Bytes(x) if x.len() == k => b[o..o + k].copy_from_slice(x),
                    _ => panic!("{}.{}: raw field needs {} bytes, got {:?}", self.name, n, k, v),
                },
                FType::Ptr | FType::OPtr | FType::TPtr => ptrs.push((o, v.clone())),
                FType::Arr(s, k) => {
                    let items = v.list();
                    if items.len() != k {
                        panic!("{}.{}: {} items, {} expected", self.name, n, items.len(), k);
                    }
                    for (i, x) in items.iter().enumerate() {
                        s.pack(&mut b[o + i * s.size()..], x);
                    }
                }
                FType::S(s) => s.pack(&mut b[o..], v),
            }
        }
        (b, ptrs)
    }
}

pub type Schema = Arc<Struct>;

/// Element type of a scalar array node (`{'type': t, 'items': [...]}`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrType {
    Ptr,
    S(Scalar),
}

impl ArrType {
    pub fn parse(t: &str) -> ArrType {
        if t == "ptr" {
            ArrType::Ptr
        } else {
            ArrType::S(Scalar::parse(t))
        }
    }
    pub fn size(self) -> usize {
        match self {
            ArrType::Ptr => 8,
            ArrType::S(s) => s.size(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Body {
    Struct(Vec<FV>),
    Items(Vec<Vec<FV>>),
    Array { typ: ArrType, items: Vec<FV> },
    CStr { text: Vec<u8>, pad: usize },
    Blob { data: Vec<u8>, ptrs: Vec<(usize, FV)> },
}

/// One allocation block (layout.Node).
#[derive(Clone, Debug)]
pub struct Node {
    pub kind: String,
    pub part: Part,
    pub schema: Option<Schema>,
    pub body: Body,
    pub align: usize,
    pub orig: Option<usize>,
    pub tail: Vec<u8>,
    pub note: String,
    pub cookie: bool,
    pub glue_prev: bool,
    pub glue_after: Option<NodeId>,
}

impl Node {
    pub fn new(kind: &str, part: Part, schema: Option<Schema>, body: Body, align: usize) -> Node {
        Node {
            kind: kind.into(),
            part,
            schema,
            body,
            align,
            orig: None,
            tail: vec![],
            note: String::new(),
            cookie: false,
            glue_prev: false,
            glue_after: None,
        }
    }

    pub fn items_off(&self) -> usize {
        if self.cookie {
            COOKIE
        } else {
            0
        }
    }

    pub fn get(&self, name: &str) -> &FV {
        let s = self.schema.as_ref().expect("struct node");
        let i = s.idx(name).unwrap_or_else(|| panic!("{} has no field {name}", s.name));
        match &self.body {
            Body::Struct(f) => &f[i],
            _ => panic!("not a struct node"),
        }
    }

    pub fn try_get(&self, name: &str) -> Option<&FV> {
        let s = self.schema.as_ref()?;
        let i = s.idx(name)?;
        match &self.body {
            Body::Struct(f) => Some(&f[i]),
            _ => None,
        }
    }

    pub fn set(&mut self, name: &str, v: FV) {
        let s = self.schema.clone().expect("struct node");
        let i = s.idx(name).unwrap_or_else(|| panic!("{} has no field {name}", s.name));
        match &mut self.body {
            Body::Struct(f) => f[i] = v,
            _ => panic!("not a struct node"),
        }
    }

    pub fn is_array(&self) -> bool {
        matches!(self.body, Body::Array { .. })
    }

    /// Node.body: bytes (with tail) and (offset, pointer value) slots.
    pub fn encode(&self) -> (Vec<u8>, Vec<(usize, FV)>) {
        let (mut b, ptrs) = match &self.body {
            Body::Items(items) => {
                let s = self.schema.as_ref().unwrap();
                let mut b = vec![];
                let mut ptrs = vec![];
                if self.cookie {
                    b.extend_from_slice(&(items.len() as u64).to_le_bytes());
                    b.extend_from_slice(&[0u8; 8]);
                }
                for it in items {
                    let (bb, pp) = s.encode(it);
                    let base = b.len();
                    ptrs.extend(pp.into_iter().map(|(o, v)| (base + o, v)));
                    b.extend_from_slice(&bb);
                }
                (b, ptrs)
            }
            Body::Struct(f) => self.schema.as_ref().unwrap().encode(f),
            Body::Array { typ, items } => match typ {
                ArrType::Ptr => (
                    vec![0u8; 8 * items.len()],
                    items.iter().enumerate().map(|(i, v)| (8 * i, v.clone())).collect(),
                ),
                ArrType::S(s) => {
                    let mut b = vec![0u8; s.size() * items.len()];
                    for (i, x) in items.iter().enumerate() {
                        s.pack(&mut b[i * s.size()..], x);
                    }
                    (b, vec![])
                }
            },
            Body::CStr { text, pad } => {
                let mut b = text.clone();
                b.extend(std::iter::repeat(0u8).take(1 + pad));
                (b, vec![])
            }
            Body::Blob { data, ptrs } => {
                let mut p = ptrs.clone();
                p.sort_by_key(|x| x.0);
                (data.clone(), p)
            }
        };
        b.extend_from_slice(&self.tail);
        (b, ptrs)
    }

    pub fn size(&self) -> usize {
        let core = match &self.body {
            Body::Items(items) => self.items_off() + self.schema.as_ref().unwrap().size * items.len(),
            Body::Struct(_) => self.schema.as_ref().unwrap().size,
            Body::Array { typ, items } => typ.size() * items.len(),
            Body::CStr { text, pad } => text.len() + 1 + pad,
            Body::Blob { data, .. } => data.len(),
        };
        core + self.tail.len()
    }

    /// Node.refs: every pointer slot value, in slot order (blob pointers in insertion order).
    pub fn refs(&self) -> Vec<&FV> {
        match &self.body {
            Body::Items(items) => {
                let s = self.schema.as_ref().unwrap();
                items.iter().flat_map(|it| s.ptr_fields.iter().map(move |&i| &it[i])).collect()
            }
            Body::Struct(f) => {
                let s = self.schema.as_ref().unwrap();
                s.ptr_fields.iter().map(|&i| &f[i]).collect()
            }
            Body::Array { typ: ArrType::Ptr, items } => items.iter().collect(),
            Body::Array { .. } | Body::CStr { .. } => vec![],
            Body::Blob { ptrs, .. } => ptrs.iter().map(|(_, v)| v).collect(),
        }
    }
}

/// layout.encode_ptr
pub fn encode_ptr(addr_of: &[Option<usize>], parts: &[Part], v: &FV) -> Result<u64, String> {
    match v {
        FV::Null => Ok(0),
        FV::Int(i) => Ok(*i as u64),
        FV::Ref(r) => {
            let a = addr_of[r.target].ok_or_else(|| format!("pointer to an unplaced node {}", r.target))?;
            Ok(((parts[r.target].base() as i64 + a as i64 + r.delta) as u64) | r.tag)
        }
        other => Err(format!("unresolved pointer {other:?}")),
    }
}
