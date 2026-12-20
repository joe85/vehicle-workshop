//! Conversions between typed Rust structs and golden `Value`s (Python objects as recorded by the tracer).
//!
//! `pyobj!` declares a struct whose fields mirror a Python dataclass, with `FromValue`/`ToValue` so golden
//! inputs load into it and its results compare against golden outputs.
use crate::value::{DType, Dict, NdArray, Obj, Value};

pub trait FromValue: Sized {
    fn from_value(v: &Value) -> Result<Self, String>;
}

pub trait ToValue {
    fn to_value(&self) -> Value;
}

impl FromValue for Value {
    fn from_value(v: &Value) -> Result<Self, String> {
        Ok(v.clone())
    }
}
impl ToValue for Value {
    fn to_value(&self) -> Value {
        self.clone()
    }
}

impl FromValue for Dict {
    fn from_value(v: &Value) -> Result<Self, String> {
        match v {
            Value::Dict(d) => Ok(d.clone()),
            Value::None => Ok(Dict::new()),
            _ => Err(format!("expected dict, got {}", v.kind())),
        }
    }
}
impl ToValue for Dict {
    fn to_value(&self) -> Value {
        Value::Dict(self.clone())
    }
}

impl FromValue for String {
    fn from_value(v: &Value) -> Result<Self, String> {
        v.as_str()
            .map(String::from)
            .ok_or_else(|| format!("expected str, got {}", v.kind()))
    }
}
impl ToValue for String {
    fn to_value(&self) -> Value {
        Value::Str(self.clone())
    }
}

impl FromValue for bool {
    fn from_value(v: &Value) -> Result<Self, String> {
        v.as_bool()
            .ok_or_else(|| format!("expected bool, got {}", v.kind()))
    }
}
impl ToValue for bool {
    fn to_value(&self) -> Value {
        Value::Bool(*self)
    }
}

impl FromValue for f64 {
    fn from_value(v: &Value) -> Result<Self, String> {
        v.as_f64()
            .ok_or_else(|| format!("expected float, got {}", v.kind()))
    }
}
impl ToValue for f64 {
    fn to_value(&self) -> Value {
        Value::Float(*self)
    }
}

macro_rules! int_conv {
    ($($t:ty),*) => {$(
        impl FromValue for $t {
            fn from_value(v: &Value) -> Result<Self, String> {
                let i = v.as_int().ok_or_else(|| format!("expected int, got {}", v.kind()))?;
                <$t>::try_from(i).map_err(|_| format!("int {i} out of range for {}", stringify!($t)))
            }
        }
        impl ToValue for $t {
            fn to_value(&self) -> Value { Value::Int(*self as i128) }
        }
    )*};
}
int_conv!(u8, u16, u32, u64, i32, i64, usize);

impl FromValue for Vec<u8> {
    fn from_value(v: &Value) -> Result<Self, String> {
        match v {
            Value::Bytes(b) => Ok(b.clone()),
            _ => Err(format!("expected bytes, got {}", v.kind())),
        }
    }
}
/// Bytes are the default `Vec<u8>` meaning; use `Vec<Value>`/`List` for int lists.
impl ToValue for Vec<u8> {
    fn to_value(&self) -> Value {
        Value::Bytes(self.clone())
    }
}

impl FromValue for NdArray {
    fn from_value(v: &Value) -> Result<Self, String> {
        match v {
            Value::Nd(a) | Value::Np(a) => Ok(a.clone()),
            _ => Err(format!("expected ndarray, got {}", v.kind())),
        }
    }
}
impl ToValue for NdArray {
    fn to_value(&self) -> Value {
        if self.shape.is_empty() {
            Value::Np(self.clone())
        } else {
            Value::Nd(self.clone())
        }
    }
}

impl<T: FromValue> FromValue for Option<T> {
    fn from_value(v: &Value) -> Result<Self, String> {
        if v.is_none() {
            Ok(None)
        } else {
            T::from_value(v).map(Some)
        }
    }
}
impl<T: ToValue> ToValue for Option<T> {
    fn to_value(&self) -> Value {
        self.as_ref().map(ToValue::to_value).unwrap_or(Value::None)
    }
}

impl<T: FromValue> FromValue for Box<T> {
    fn from_value(v: &Value) -> Result<Self, String> {
        T::from_value(v).map(Box::new)
    }
}
impl<T: ToValue> ToValue for Box<T> {
    fn to_value(&self) -> Value {
        (**self).to_value()
    }
}

impl<T: FromValue> FromValue for std::sync::Arc<T> {
    fn from_value(v: &Value) -> Result<Self, String> {
        T::from_value(v).map(std::sync::Arc::new)
    }
}
impl<T: ToValue> ToValue for std::sync::Arc<T> {
    fn to_value(&self) -> Value {
        (**self).to_value()
    }
}

/// Python list (or tuple) of T. Emits a list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct List<T>(pub Vec<T>);

impl<T: FromValue> FromValue for Vec<T>
where
    T: NotByte,
{
    fn from_value(v: &Value) -> Result<Self, String> {
        let s = v
            .as_seq()
            .ok_or_else(|| format!("expected list, got {}", v.kind()))?;
        s.iter()
            .enumerate()
            .map(|(i, x)| T::from_value(x).map_err(|e| format!("[{i}]: {e}")))
            .collect()
    }
}
impl<T: ToValue> ToValue for Vec<T>
where
    T: NotByte,
{
    fn to_value(&self) -> Value {
        Value::List(self.iter().map(ToValue::to_value).collect())
    }
}

/// Marker so `Vec<u8>` keeps its bytes meaning.
pub trait NotByte {}
impl NotByte for Value {}
impl NotByte for NdArray {}
impl NotByte for Dict {}
impl NotByte for String {}
impl NotByte for bool {}
impl NotByte for f64 {}
impl NotByte for u16 {}
impl NotByte for u32 {}
impl NotByte for u64 {}
impl NotByte for i32 {}
impl NotByte for i64 {}
impl NotByte for usize {}
impl NotByte for Vec<u8> {}
impl<T> NotByte for Option<T> {}
impl<T> NotByte for Vec<T> where T: NotByte {}
impl<T> NotByte for Box<T> {}
impl<T> NotByte for std::sync::Arc<T> {}

/// An insertion-ordered str-keyed dict of T (Python `dict[str, T]`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StrMap<T>(pub Vec<(String, T)>);

impl<T> StrMap<T> {
    pub fn get(&self, k: &str) -> Option<&T> {
        self.0.iter().find(|(x, _)| x == k).map(|(_, v)| v)
    }
    pub fn insert(&mut self, k: impl Into<String>, v: T) {
        let k = k.into();
        if let Some(slot) = self.0.iter_mut().find(|(x, _)| *x == k) {
            slot.1 = v;
        } else {
            self.0.push((k, v));
        }
    }
    pub fn iter(&self) -> impl Iterator<Item = (&String, &T)> {
        self.0.iter().map(|(k, v)| (k, v))
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
impl<T> NotByte for StrMap<T> {}
impl<T: FromValue> FromValue for StrMap<T> {
    fn from_value(v: &Value) -> Result<Self, String> {
        let d = match v {
            Value::Dict(d) => d,
            Value::None => return Ok(StrMap(vec![])),
            _ => return Err(format!("expected dict, got {}", v.kind())),
        };
        d.iter()
            .map(|(k, x)| {
                let k = k.as_str().ok_or("non-str key")?.to_string();
                let x = T::from_value(x).map_err(|e| format!("[{k}]: {e}"))?;
                Ok((k, x))
            })
            .collect::<Result<_, String>>()
            .map(StrMap)
    }
}
impl<T: ToValue> ToValue for StrMap<T> {
    fn to_value(&self) -> Value {
        Value::Dict(Dict(
            self.0
                .iter()
                .map(|(k, v)| (Value::Str(k.clone()), v.to_value()))
                .collect(),
        ))
    }
}

/// Helper used by `pyobj!`.
pub fn field<T: FromValue>(o: &Obj, class: &str, name: &str) -> Result<T, String> {
    let v = o.fields.get(name).unwrap_or(&Value::None);
    T::from_value(v).map_err(|e| format!("{class}.{name}: {e}"))
}

pub fn obj<'a>(v: &'a Value, class: &str) -> Result<&'a Obj, String> {
    v.as_obj()
        .ok_or_else(|| format!("expected {class} object, got {}", v.kind()))
}

/// Declare a struct mirroring a Python dataclass (fields in Python definition order).
#[macro_export]
macro_rules! pyobj {
    ($(#[$m:meta])* pub struct $name:ident = $class:literal { $( $(#[$fm:meta])* pub $f:ident : $t:ty ),* $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Debug, Default)]
        pub struct $name { $( $(#[$fm])* pub $f: $t ),* }
        impl $crate::pyobj::FromValue for $name {
            fn from_value(v: &$crate::value::Value) -> Result<Self, String> {
                let o = $crate::pyobj::obj(v, $class)?;
                Ok($name { $( $f: $crate::pyobj::field(o, $class, stringify!($f))? ),* })
            }
        }
        impl $crate::pyobj::ToValue for $name {
            fn to_value(&self) -> $crate::value::Value {
                let mut d = $crate::value::Dict::new();
                $( d.set(stringify!($f), $crate::pyobj::ToValue::to_value(&self.$f)); )*
                $crate::value::Value::Obj(Box::new($crate::value::Obj { class: $class.into(), fields: d }))
            }
        }
        impl $crate::pyobj::NotByte for $name {}
    };
}

/// Convenience: f32 array of shape (n, k) from rows.
pub fn f32_rows<const K: usize>(rows: &[[f32; K]]) -> NdArray {
    let flat: Vec<f32> = rows.iter().flatten().copied().collect();
    NdArray::from_f32(vec![rows.len(), K], &flat)
}

/// Convenience: rows of a 2-D f32 array.
pub fn rows_f32<const K: usize>(a: &NdArray) -> Vec<[f32; K]> {
    assert_eq!(a.dtype, DType::F32);
    assert_eq!(a.shape.get(1).copied().unwrap_or(1), K);
    a.to_f32()
        .chunks_exact(K)
        .map(|c| c.try_into().unwrap())
        .collect()
}
