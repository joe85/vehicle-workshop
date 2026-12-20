//! Port of rageconv/materials/registry.py (native GTA VI ShaderRegistry).
//!
//! The struct definitions below are shared with the writer (gta6::synth) and owned by the lead; the materials
//! port adds the behaviour (load, instantiate, set_value, ...). Field order mirrors the Python dataclasses.
use crate::pyobj;
use crate::value::Dict;
use std::sync::Arc;

pyobj! {
    pub struct ParamSchema = "ParamSchema" {
        pub hash: i64,
        /// "texture" | "value"
        pub kind: String,
        pub name: Option<String>,
        pub inferred_name: Option<String>,
        pub name_confidence: Option<String>,
        pub slot: Option<i64>,
        pub buffer: Option<i64>,
        pub offset: Option<i64>,
        pub size: Option<i64>,
        pub template: Option<Vec<u8>>,
        pub template_key: Option<String>,
        pub invariant: bool,
        pub distinct: i64,
    }
}

impl ParamSchema {
    pub fn label(&self) -> String {
        self.name
            .clone()
            .or_else(|| self.inferred_name.clone())
            .unwrap_or_else(|| format!("{:08x}", self.hash))
    }
}

pyobj! {
    /// Golden records also carry the derived `_by_hash`/`_by_label` maps; ignore them when diffing.
    pub struct ShaderSchema = "ShaderSchema" {
        pub hash: i64,
        pub name: Option<String>,
        pub name_sources: Vec<String>,
        pub descriptor: Vec<u8>,
        pub buffer_sizes: Vec<i64>,
        pub params: Vec<ParamSchema>,
        /// dict[int, int]
        pub draw_buckets: Dict,
        pub instances: i64,
        pub fragments: i64,
    }
}

impl ShaderSchema {
    pub fn label(&self) -> String {
        self.name
            .clone()
            .unwrap_or_else(|| format!("{:08x}", self.hash))
    }
    pub fn n_textures(&self) -> usize {
        self.params.iter().filter(|p| p.kind == "texture").count()
    }
    pub fn data_size(&self) -> i64 {
        8 * self.buffer_sizes.len() as i64
            + self.buffer_sizes.iter().sum::<i64>()
            + 8 * self.n_textures() as i64
            + 32
    }
    /// Lookup by hash (Python `param(int)`).
    pub fn param_by_hash(&self, h: i64) -> Option<&ParamSchema> {
        self.params.iter().find(|p| p.hash == h)
    }
    /// Lookup by label or 8-hex-digit hash, case-insensitive (Python `param(str)`).
    /// Python builds `_by_label` in parameter order, so a later parameter with the same label wins.
    pub fn param_by_label(&self, key: &str) -> Option<&ParamSchema> {
        let k = key.to_lowercase();
        self.params
            .iter()
            .rev()
            .find(|p| p.label().to_lowercase() == k || format!("{:08x}", p.hash) == k)
    }
}

pyobj! {
    /// A native VI material ready for a writer: schema + cbuffer bytes + per-slot texture dict (or None).
    pub struct MaterialInstance = "MaterialInstance" {
        pub schema: Arc<ShaderSchema>,
        pub buffers: Vec<Vec<u8>>,
        /// per slot: {"key64": int, "name_hash": int|None, "source": str, "source_texture": str, ...} or None
        pub textures: Vec<Option<Dict>>,
        pub draw_bucket: i64,
        /// param label -> provenance string
        pub provenance: Dict,
    }
}

// ---------------------------------------------------------------------------------------------------------
// Behaviour (materials area).

use crate::materials::shadergroup::ShaderRecord;
use crate::value::Value;
use std::collections::HashMap;
use std::path::Path;

/// Python `repr(str)` for the simple names used in messages.
pub(crate) fn py_repr_str(s: &str) -> String {
    if s.contains('\'') && !s.contains('"') {
        format!("\"{s}\"")
    } else {
        let mut o = String::from("'");
        for c in s.chars() {
            match c {
                '\\' => o.push_str("\\\\"),
                '\'' => o.push_str("\\'"),
                '\n' => o.push_str("\\n"),
                '\r' => o.push_str("\\r"),
                '\t' => o.push_str("\\t"),
                c => o.push(c),
            }
        }
        o.push('\'');
        o
    }
}

/// Python `sorted(list_of_ints)` repr: `[0, 3]`.
fn py_int_list(v: &[i64]) -> String {
    format!(
        "[{}]",
        v.iter()
            .map(|x| x.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// A parameter / shader key: Python accepts an int hash or a str label/name.
#[derive(Clone, Copy, Debug)]
pub enum Key<'a> {
    Hash(i64),
    Label(&'a str),
}
impl From<i64> for Key<'_> {
    fn from(h: i64) -> Self {
        Key::Hash(h)
    }
}
impl From<u32> for Key<'_> {
    fn from(h: u32) -> Self {
        Key::Hash(h as i64)
    }
}
impl<'a> From<&'a str> for Key<'a> {
    fn from(s: &'a str) -> Self {
        Key::Label(s)
    }
}
impl<'a> From<&'a String> for Key<'a> {
    fn from(s: &'a String) -> Self {
        Key::Label(s.as_str())
    }
}

impl ShaderSchema {
    /// Python `ShaderSchema.param(key)`; error text identical to RegistryError messages.
    pub fn param<'k>(&self, key: impl Into<Key<'k>>) -> Result<&ParamSchema, String> {
        match key.into() {
            Key::Hash(h) => self
                .params
                .iter()
                .rev()
                .find(|p| p.hash == h)
                .ok_or_else(|| format!("{}: no parameter {:08x}", self.label(), h)),
            Key::Label(s) => self
                .param_by_label(s)
                .ok_or_else(|| format!("{}: no parameter {}", self.label(), py_repr_str(s))),
        }
    }

    pub fn template_buffers(&self) -> Vec<Vec<u8>> {
        let mut bufs: Vec<Vec<u8>> = self
            .buffer_sizes
            .iter()
            .map(|&n| vec![0u8; n as usize])
            .collect();
        for p in &self.params {
            if p.kind == "value" {
                if let Some(t) = &p.template {
                    let (b, o, n) = (
                        p.buffer.unwrap() as usize,
                        p.offset.unwrap() as usize,
                        p.size.unwrap() as usize,
                    );
                    // Python slice assignment with a same-length template.
                    assert_eq!(t.len(), n, "template size");
                    bufs[b][o..o + n].copy_from_slice(t);
                }
            }
        }
        bufs
    }

    /// slot -> invariant template key (None = always empty), in parameter order.
    pub fn invariant_textures(&self) -> Vec<(i64, Option<String>)> {
        let mut out: Vec<(i64, Option<String>)> = vec![];
        for p in &self.params {
            if p.kind == "texture" && p.invariant {
                let slot = p.slot.unwrap();
                if let Some(e) = out.iter_mut().find(|(s, _)| *s == slot) {
                    e.1 = p.template_key.clone();
                } else {
                    out.push((slot, p.template_key.clone()));
                }
            }
        }
        out
    }

    /// draw_buckets keys (ints) in dict order.
    pub fn draw_bucket_keys(&self) -> Vec<i64> {
        self.draw_buckets
            .iter()
            .filter_map(|(k, _)| k.as_int().map(|i| i as i64))
            .collect()
    }

    pub fn has_draw_bucket(&self, b: i64) -> bool {
        self.draw_bucket_keys().contains(&b)
    }
}

impl MaterialInstance {
    /// Python `set_value(key, values, provenance)` with a list of floats (packed as little-endian f32).
    pub fn set_value<'k>(
        &mut self,
        key: impl Into<Key<'k>>,
        values: &[f64],
        provenance: &str,
    ) -> Result<(), String> {
        let data: Vec<u8> = values
            .iter()
            .flat_map(|&v| (v as f32).to_le_bytes())
            .collect();
        self.set_value_bytes(key, &data, provenance)
    }

    /// Python `set_value(key, bytes, provenance)`.
    pub fn set_value_bytes<'k>(
        &mut self,
        key: impl Into<Key<'k>>,
        data: &[u8],
        provenance: &str,
    ) -> Result<(), String> {
        let p = self.schema.param(key)?;
        if p.kind != "value" {
            return Err(format!("{} is a texture parameter", p.label()));
        }
        let size = p.size.unwrap() as usize;
        if data.len() != size {
            return Err(format!(
                "{}: expected {} bytes, got {}",
                p.label(),
                size,
                data.len()
            ));
        }
        let (b, o) = (p.buffer.unwrap() as usize, p.offset.unwrap() as usize);
        let label = p.label();
        self.buffers[b][o..o + size].copy_from_slice(data);
        self.provenance.set(label, provenance);
        Ok(())
    }

    /// Python `set_texture(key, key64, provenance, name_hash=None)`.
    pub fn set_texture<'k>(
        &mut self,
        key: impl Into<Key<'k>>,
        key64: Option<&str>,
        provenance: &str,
        name_hash: Option<i64>,
    ) -> Result<(), String> {
        let p = self.schema.param(key)?;
        if p.kind != "texture" {
            return Err(format!("{} is a value parameter", p.label()));
        }
        let slot = p.slot.unwrap() as usize;
        let label = p.label();
        self.textures[slot] = key64.map(|k| {
            let mut d = Dict::new();
            d.set("key64", k);
            d.set(
                "name_hash",
                name_hash
                    .map(|h| Value::Int(h as i128))
                    .unwrap_or(Value::None),
            );
            d.set("source", provenance);
            d
        });
        self.provenance.set(label, provenance);
        Ok(())
    }

    /// Python `value(key)`: the parameter's floats.
    pub fn value<'k>(&self, key: impl Into<Key<'k>>) -> Result<Vec<f32>, String> {
        let p = self.schema.param(key)?;
        let (b, o, n) = (
            p.buffer.unwrap() as usize,
            p.offset.unwrap() as usize,
            p.size.unwrap() as usize,
        );
        Ok(self.buffers[b][o..o + n]
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect())
    }

    /// Texture dict bound to the slot of parameter `key` (None when the slot is empty).
    pub fn texture<'k>(&self, key: impl Into<Key<'k>>) -> Result<Option<&Dict>, String> {
        let slot = self.schema.param(key)?.slot.unwrap() as usize;
        Ok(self.textures[slot].as_ref())
    }
}

/// Native GTA VI shader registry (Python `ShaderRegistry`). `schemas` keeps the Python dict order
/// (hash -> schema); use `schema(hash)` for lookups.
#[derive(Clone, Debug, Default)]
pub struct ShaderRegistry {
    pub schemas: Vec<Arc<ShaderSchema>>,
    by_hash: HashMap<i64, usize>,
    by_name: HashMap<String, usize>,
}

/// Python's json module writes NaN/Infinity/-Infinity tokens (here only in informational float lists);
/// map them to null outside strings so serde_json accepts the file.
pub(crate) fn py_json_compat(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let (mut i, mut start, mut in_str) = (0usize, 0usize, false);
    while i < b.len() {
        let c = b[i];
        if in_str {
            if c == b'\\' {
                i += 2;
                continue;
            }
            if c == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == b'"' {
            in_str = true;
            i += 1;
            continue;
        }
        let tok = ["-Infinity", "Infinity", "NaN"]
            .into_iter()
            .find(|t| b[i..].starts_with(t.as_bytes()));
        if let Some(t) = tok {
            out.push_str(&text[start..i]);
            out.push_str("null");
            i += t.len();
            start = i;
            continue;
        }
        i += 1;
    }
    out.push_str(&text[start..]);
    out
}

fn jget<'a>(o: &'a serde_json::Value, k: &str) -> Result<&'a serde_json::Value, String> {
    o.get(k)
        .ok_or_else(|| format!("registry JSON: missing key {k:?}"))
}
fn jstr_opt(o: &serde_json::Value, k: &str) -> Option<String> {
    o.get(k).and_then(|v| v.as_str()).map(String::from)
}
fn ji(v: &serde_json::Value) -> Result<i64, String> {
    v.as_i64()
        .ok_or_else(|| format!("registry JSON: expected int, got {v}"))
}
fn hex_i64(v: &serde_json::Value) -> Result<i64, String> {
    let s = v.as_str().ok_or("registry JSON: hash not a string")?;
    i64::from_str_radix(s, 16).map_err(|e| format!("registry JSON: bad hash {s}: {e}"))
}

impl ShaderRegistry {
    pub fn new(schemas: Vec<ShaderSchema>) -> ShaderRegistry {
        let mut r = ShaderRegistry::default();
        for s in schemas {
            // Python dict assignment: a repeated hash replaces the value in place.
            if let Some(&i) = r.by_hash.get(&s.hash) {
                r.schemas[i] = Arc::new(s);
            } else {
                r.by_hash.insert(s.hash, r.schemas.len());
                r.schemas.push(Arc::new(s));
            }
        }
        for (i, s) in r.schemas.iter().enumerate() {
            if let Some(n) = &s.name {
                r.by_name.insert(n.to_lowercase(), i);
            }
        }
        r
    }

    /// Python `ShaderRegistry.load(path=None)` (default rageconv/materials/data/gta6_materials.json).
    pub fn load_from(path: Option<&Path>) -> Result<ShaderRegistry, String> {
        let p = path
            .map(Path::to_path_buf)
            .unwrap_or_else(|| crate::paths::data("rageconv/materials/data/gta6_materials.json"));
        let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        let db: serde_json::Value =
            serde_json::from_str(&py_json_compat(&text)).map_err(|e| e.to_string())?;
        if db.get("game").and_then(|g| g.as_str()) != Some("gta6") {
            return Err("registry must be built from the GTA VI material database".into());
        }
        let mut out = vec![];
        for e in jget(&db, "shaders")?
            .as_array()
            .ok_or("shaders not a list")?
        {
            if !e
                .get("descriptor_invariant")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                return Err(format!(
                    "shader {} has {} descriptor variants; descriptor invariance does not hold, refusing to build a registry entry",
                    jget(e, "hash")?.as_str().unwrap_or(""),
                    jget(e, "descriptor_variants")?
                ));
            }
            let mut params = vec![];
            for p in jget(e, "params")?.as_array().ok_or("params not a list")? {
                let kind = jget(p, "kind")?.as_str().unwrap_or("").to_string();
                let mut ps = ParamSchema {
                    hash: hex_i64(jget(p, "hash")?)?,
                    kind: kind.clone(),
                    name: jstr_opt(p, "name"),
                    inferred_name: jstr_opt(p, "inferred_name"),
                    name_confidence: jstr_opt(p, "name_confidence"),
                    ..Default::default()
                };
                if kind == "texture" {
                    ps.slot = Some(ji(jget(p, "slot")?)?);
                    let top = jget(&jget(p, "textures_seen")?[0], "texture")?;
                    ps.template_key = match top.as_str() {
                        Some("<empty>") | None => None,
                        Some(s) => Some(s.to_string()),
                    };
                    ps.distinct = ji(jget(p, "distinct_textures")?)?;
                    ps.invariant = ps.distinct == 1;
                } else if kind == "value" {
                    ps.buffer = Some(ji(jget(p, "buffer")?)?);
                    ps.offset = Some(ji(jget(p, "offset")?)?);
                    ps.size = Some(ji(jget(p, "size")?)?);
                    let mut t = vec![];
                    for v in jget(p, "modal_value_u32")?
                        .as_array()
                        .ok_or("modal_value_u32")?
                    {
                        let x = v.as_u64().ok_or("modal_value_u32 item")? as u32;
                        t.extend_from_slice(&x.to_le_bytes());
                    }
                    ps.template = Some(t);
                    ps.distinct = ji(jget(p, "distinct_values")?)?;
                    ps.invariant = ps.distinct == 1;
                }
                params.push(ps);
            }
            let hex = jget(e, "descriptor_hex")?
                .as_str()
                .ok_or("descriptor_hex")?;
            let descriptor = (0..hex.len() / 2)
                .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|e| e.to_string()))
                .collect::<Result<Vec<u8>, String>>()?;
            let mut buckets = Dict::new();
            for (k, v) in jget(e, "draw_buckets")?.as_object().ok_or("draw_buckets")? {
                let k: i64 = k.parse().map_err(|_| format!("bad bucket {k}"))?;
                buckets.set(Value::Int(k as i128), Value::Int(ji(v)? as i128));
            }
            let name_sources = e
                .get("name_sources")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            out.push(ShaderSchema {
                hash: hex_i64(jget(e, "hash")?)?,
                name: jstr_opt(e, "name"),
                name_sources,
                descriptor,
                buffer_sizes: jget(e, "buffer_sizes")?
                    .as_array()
                    .ok_or("buffer_sizes")?
                    .iter()
                    .map(ji)
                    .collect::<Result<_, _>>()?,
                params,
                draw_buckets: buckets,
                instances: ji(jget(e, "instances")?)?,
                fragments: ji(jget(e, "fragments")?)?,
            });
        }
        Ok(ShaderRegistry::new(out))
    }

    /// Python `ShaderRegistry.load()`.
    pub fn load() -> Result<ShaderRegistry, String> {
        Self::load_from(None)
    }

    /// Python `registry.schemas[hash]`.
    pub fn schema(&self, hash: i64) -> Option<&Arc<ShaderSchema>> {
        self.by_hash.get(&hash).map(|&i| &self.schemas[i])
    }

    /// Python `ShaderRegistry.get(key)`.
    pub fn get<'k>(&self, key: impl Into<Key<'k>>) -> Result<&Arc<ShaderSchema>, String> {
        match key.into() {
            Key::Hash(h) => self.schema(h).ok_or_else(|| {
                format!("shader {h:08x} is not in the native registry (no fixture sample)")
            }),
            Key::Label(s) => self
                .by_name
                .get(&s.to_lowercase())
                .map(|&i| &self.schemas[i])
                .ok_or_else(|| {
                    format!(
                        "shader {} is not in the native registry (no fixture sample)",
                        py_repr_str(s)
                    )
                }),
        }
    }

    /// Python `key in registry`.
    pub fn contains<'k>(&self, key: impl Into<Key<'k>>) -> bool {
        self.get(key).is_ok()
    }

    /// Python `ShaderRegistry.validate(rec)`: problems (empty = consistent with the native schema).
    pub fn validate(&self, rec: &ShaderRecord) -> Vec<String> {
        let mut errs = vec![];
        let s = match self.schema(rec.name_hash) {
            Some(s) => s,
            None => {
                return vec![format!(
                    "shader {:08x}: not a registered native shader",
                    rec.name_hash
                )]
            }
        };
        let l = s.label();
        if rec.descriptor.raw != s.descriptor {
            errs.push(format!(
                "{l}: descriptor differs from the native descriptor"
            ));
        }
        let sizes: Vec<i64> = rec.buffers.iter().map(|b| b.len() as i64).collect();
        if sizes != s.buffer_sizes {
            errs.push(format!(
                "{l}: cbuffer sizes {} != {}",
                py_int_list(&sizes),
                py_int_list(&s.buffer_sizes)
            ));
        }
        if rec.textures.len() != s.n_textures() {
            errs.push(format!(
                "{l}: {} texture slots != {}",
                rec.textures.len(),
                s.n_textures()
            ));
        }
        if rec.data_size != s.data_size() {
            errs.push(format!(
                "{l}: data size {} != {}",
                rec.data_size,
                s.data_size()
            ));
        }
        if rec.render_bucket_mask != (0xFF00 | (1i64 << rec.draw_bucket)) {
            errs.push(format!(
                "{l}: render bucket mask inconsistent with draw bucket"
            ));
        }
        if !s.has_draw_bucket(rec.draw_bucket) {
            let mut b = s.draw_bucket_keys();
            b.sort();
            errs.push(format!(
                "{l}: draw bucket {} never seen natively ({})",
                rec.draw_bucket,
                py_int_list(&b)
            ));
        }
        for t in rec.textures.iter().flatten() {
            if t.key64.is_none() && !t.embedded {
                errs.push(format!("{l}: slot {} reference has no 64-bit key", t.slot));
            }
        }
        errs
    }

    /// Python `ShaderRegistry.instantiate(key, draw_bucket=None)`.
    pub fn instantiate<'k>(
        &self,
        key: impl Into<Key<'k>>,
        draw_bucket: Option<i64>,
    ) -> Result<MaterialInstance, String> {
        let s = self.get(key)?.clone();
        let bucket = match draw_bucket {
            None => {
                // max(d, key=d.get): first key with the largest count
                let mut best: Option<(i64, i128)> = None;
                for (k, v) in s.draw_buckets.iter() {
                    let (k, v) = (k.as_int().unwrap() as i64, v.as_int().unwrap());
                    if best.map_or(true, |(_, bv)| v > bv) {
                        best = Some((k, v));
                    }
                }
                best.ok_or_else(|| format!("{}: no draw buckets", s.label()))?
                    .0
            }
            Some(b) => {
                if !s.has_draw_bucket(b) {
                    let mut ks = s.draw_bucket_keys();
                    ks.sort();
                    return Err(format!(
                        "{}: draw bucket {} never observed natively ({})",
                        s.label(),
                        b,
                        py_int_list(&ks)
                    ));
                }
                b
            }
        };
        let mut tex: Vec<Option<Dict>> = vec![None; s.n_textures()];
        let mut prov = Dict::new();
        for p in &s.params {
            if p.kind == "texture" && p.invariant && p.template_key.is_some() {
                let mut d = Dict::new();
                d.set("key64", p.template_key.clone().unwrap());
                d.set("name_hash", Value::None);
                d.set("source", "native-invariant");
                tex[p.slot.unwrap() as usize] = Some(d);
                prov.set(p.label(), "native-invariant texture");
            } else if p.kind == "value" {
                prov.set(
                    p.label(),
                    if p.invariant {
                        "native-invariant value"
                    } else {
                        "native modal value"
                    },
                );
            }
        }
        Ok(MaterialInstance {
            buffers: s.template_buffers(),
            schema: s,
            textures: tex,
            draw_bucket: bucket,
            provenance: prov,
        })
    }
}
