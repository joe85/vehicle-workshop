//! ResourceIR: port of rageconv/ir.py (game-neutral intermediate representation).
//!
//! Arrays keep their numpy dtype (`NdArray`) because byte-exact output depends on float32 vs float64
//! arithmetic exactly as the Python code performs it. `extras` are Python-like dicts (`Dict`).
//!
//! Typed objects the Python code stores inside `extras` are lifted into typed fields here and put back in
//! front of the other extras by `to_value` (the Python code inserts them first):
//! - `Shader.extras["material"]`  -> `Shader.material`  (materials::registry::MaterialInstance)
//! - `Geometry.extras["encoded"]` -> `Geometry.encoded` (geometry::encode::EncodedGeometry)
//!
//! Ownership: lead integrator. Additive changes only; coordinate field changes.
use crate::geometry::encode::EncodedGeometry;
use crate::materials::registry::MaterialInstance;
use crate::pyobj;
use crate::pyobj::{field, obj, FromValue, NotByte, StrMap, ToValue};
use crate::value::{Dict, NdArray, Obj, Value};

pyobj! {
    /// Raw bytes parsed past but not understood.
    pub struct UnknownBlob = "UnknownBlob" {
        pub owner: String,
        pub offset: i64,
        pub data: Vec<u8>,
        pub part: String,
    }
}

pyobj! {
    #[derive(PartialEq)]
    pub struct VertexData = "VertexData" {
        pub positions: NdArray,
        pub normals: Option<NdArray>,
        pub tangents: Option<NdArray>,
        pub extra_tangents: StrMap<NdArray>,
        pub uvs: Vec<Option<NdArray>>,
        pub colors: Vec<Option<NdArray>>,
        pub blend_indices: Option<NdArray>,
        pub blend_weights: Option<NdArray>,
        pub extra_streams: StrMap<NdArray>,
    }
}

impl VertexData {
    pub fn count(&self) -> usize {
        self.positions.shape[0]
    }
}

/// `Geometry`; `encoded` is `extras["encoded"]` in Python.
#[derive(Clone, Debug, Default)]
pub struct Geometry {
    pub vertices: VertexData,
    pub indices: NdArray,
    pub shader_index: i64,
    pub bone_palette: Option<Vec<i64>>,
    pub aabb_min: Option<NdArray>,
    pub aabb_max: Option<NdArray>,
    pub encoded: Option<Box<EncodedGeometry>>,
    pub extras: Dict,
}
impl NotByte for Geometry {}

impl Geometry {
    /// Compare parsed source streams in place, before allocating any encoded geometry.
    pub fn same_source(&self, other: &Self) -> bool {
        self.shader_index == other.shader_index
            && self.indices == other.indices
            && self.bone_palette == other.bone_palette
            && self.vertices == other.vertices
            && self.aabb_min == other.aabb_min && self.aabb_max == other.aabb_max
            && self.extras == other.extras
            && self.encoded.is_none() && other.encoded.is_none()
    }
}

impl FromValue for Geometry {
    fn from_value(v: &Value) -> Result<Self, String> {
        let o = obj(v, "Geometry")?;
        let mut extras: Dict = field(o, "Geometry", "extras")?;
        let encoded = match extras.remove("encoded") {
            Some(e) => Some(Box::new(
                EncodedGeometry::from_value(&e).map_err(|e| format!("Geometry.encoded: {e}"))?,
            )),
            None => None,
        };
        Ok(Geometry {
            vertices: field(o, "Geometry", "vertices")?,
            indices: field(o, "Geometry", "indices")?,
            shader_index: field(o, "Geometry", "shader_index")?,
            bone_palette: field(o, "Geometry", "bone_palette")?,
            aabb_min: field(o, "Geometry", "aabb_min")?,
            aabb_max: field(o, "Geometry", "aabb_max")?,
            encoded,
            extras,
        })
    }
}
impl ToValue for Geometry {
    fn to_value(&self) -> Value {
        let mut extras = Dict::new();
        if let Some(e) = &self.encoded {
            extras.set("encoded", e.to_value());
        }
        for (k, v) in self.extras.iter() {
            extras.set(k.clone(), v.clone());
        }
        let mut d = Dict::new();
        d.set("vertices", self.vertices.to_value());
        d.set("indices", self.indices.to_value());
        d.set("shader_index", self.shader_index.to_value());
        d.set("bone_palette", self.bone_palette.to_value());
        d.set("aabb_min", self.aabb_min.to_value());
        d.set("aabb_max", self.aabb_max.to_value());
        d.set("extras", Value::Dict(extras));
        Value::Obj(Box::new(Obj {
            class: "Geometry".into(),
            fields: d,
        }))
    }
}

pyobj! {
    pub struct Model = "Model" {
        pub geometries: Vec<Geometry>,
        pub bone_index: i64,
        pub skinned: bool,
        pub render_mask: i64,
        pub extras: Dict,
    }
}

pyobj! {
    pub struct Lod = "Lod" {
        pub models: Vec<Model>,
        /// float (may be a numpy scalar in Python: compare with `num_lenient`)
        pub distance: f64,
        pub render_bucket_mask: i64,
    }
}

pyobj! {
    pub struct TextureRef = "TextureRef" {
        pub name: Option<String>,
        pub name_hash: Option<i64>,
        pub key64: Option<u64>,
        pub embedded: bool,
        pub extras: Dict,
    }
}

pyobj! {
    pub struct ShaderParam = "ShaderParam" {
        pub name: Option<String>,
        pub name_hash: i64,
        pub kind: String,
        /// TextureRef object, float32 ndarray, sampler byte, ...
        pub value: Value,
        pub slot: Option<i64>,
        pub extras: Dict,
    }
}

/// `Shader`; `material` is `extras["material"]` in Python.
#[derive(Clone, Debug, Default)]
pub struct Shader {
    pub name: Option<String>,
    pub name_hash: i64,
    pub params: Vec<ShaderParam>,
    pub draw_bucket: i64,
    pub render_bucket_mask: i64,
    pub preset: Option<String>,
    pub material: Option<Box<MaterialInstance>>,
    pub extras: Dict,
}
impl NotByte for Shader {}

impl FromValue for Shader {
    fn from_value(v: &Value) -> Result<Self, String> {
        let o = obj(v, "Shader")?;
        let mut extras: Dict = field(o, "Shader", "extras")?;
        let material = match extras.remove("material") {
            Some(m) => Some(Box::new(
                MaterialInstance::from_value(&m).map_err(|e| format!("Shader.material: {e}"))?,
            )),
            None => None,
        };
        Ok(Shader {
            name: field(o, "Shader", "name")?,
            name_hash: field(o, "Shader", "name_hash")?,
            params: field(o, "Shader", "params")?,
            draw_bucket: field(o, "Shader", "draw_bucket")?,
            render_bucket_mask: field(o, "Shader", "render_bucket_mask")?,
            preset: field(o, "Shader", "preset")?,
            material,
            extras,
        })
    }
}
impl ToValue for Shader {
    fn to_value(&self) -> Value {
        let mut extras = Dict::new();
        if let Some(m) = &self.material {
            extras.set("material", m.to_value());
        }
        for (k, v) in self.extras.iter() {
            extras.set(k.clone(), v.clone());
        }
        let mut d = Dict::new();
        d.set("name", self.name.to_value());
        d.set("name_hash", self.name_hash.to_value());
        d.set("params", self.params.to_value());
        d.set("draw_bucket", self.draw_bucket.to_value());
        d.set("render_bucket_mask", self.render_bucket_mask.to_value());
        d.set("preset", self.preset.to_value());
        d.set("extras", Value::Dict(extras));
        Value::Obj(Box::new(Obj {
            class: "Shader".into(),
            fields: d,
        }))
    }
}

pyobj! {
    pub struct Bone = "Bone" {
        pub name: String,
        pub name_hash: i64,
        pub tag: i64,
        pub parent: i64,
        pub translation: NdArray,
        pub rotation: NdArray,
        pub scale: NdArray,
        pub flags: i64,
        pub inverse_bind: Option<NdArray>,
        pub extras: Dict,
    }
}

pyobj! {
    pub struct Skeleton = "Skeleton" {
        pub bones: Vec<Bone>,
        pub extras: Dict,
    }
}

pyobj! {
    #[derive(PartialEq)]
    pub struct Texture = "Texture" {
        pub name: Option<String>,
        pub width: i64,
        pub height: i64,
        pub mip_count: i64,
        pub dxgi_format: i64,
        pub depth: i64,
        pub dimension: i64,
        pub mips: crate::textures::mips::Mips,
        pub key64: Option<u64>,
        pub name_hash: Option<i64>,
        pub extras: Dict,
    }
}

pyobj! {
    pub struct Drawable = "Drawable" {
        pub name: Option<String>,
        pub shaders: Vec<Shader>,
        pub lods: Vec<Option<Lod>>,
        pub skeleton: Option<Skeleton>,
        pub bounding_sphere: Option<NdArray>,
        pub bbox_min: Option<NdArray>,
        pub bbox_max: Option<NdArray>,
        pub embedded_textures: Vec<Texture>,
        pub unknown: Vec<UnknownBlob>,
        pub extras: Dict,
    }
}

pyobj! {
    pub struct Bound = "Bound" {
        pub kind: String,
        pub extras: Dict,
        pub children: Vec<Bound>,
        pub transforms: Vec<NdArray>,
    }
}

pyobj! {
    pub struct FragmentChild = "FragmentChild" {
        pub bone_tag: i64,
        pub group_index: i64,
        pub mass: f64,
        pub damaged_mass: f64,
        pub drawable: Option<Drawable>,
        pub damaged_drawable: Option<Drawable>,
        pub extras: Dict,
    }
}

pyobj! {
    pub struct FragmentGroup = "FragmentGroup" {
        pub name: Option<String>,
        pub parent_index: i64,
        pub child_index: i64,
        pub child_count: i64,
        pub extras: Dict,
    }
}

pyobj! {
    pub struct Fragment = "Fragment" {
        pub name: Option<String>,
        pub drawable: Drawable,
        pub extra_drawables: Vec<Drawable>,
        pub children: Vec<FragmentChild>,
        pub groups: Vec<FragmentGroup>,
        pub bound: Option<Bound>,
        pub archetype: Dict,
        pub physics_lods: Vec<Value>,
        pub lights: Vec<Value>,
        pub glass_windows: Vec<Value>,
        pub vehicle_glass_windows: Vec<Value>,
        pub unknown: Vec<UnknownBlob>,
        pub extras: Dict,
    }
}

pyobj! {
    pub struct ReportItem = "ReportItem" {
        pub severity: String,
        pub subsystem: String,
        pub message: String,
    }
}

pyobj! {
    pub struct ConversionReport = "ConversionReport" {
        pub items: Vec<ReportItem>,
    }
}

impl ConversionReport {
    pub fn add(&mut self, severity: &str, subsystem: &str, message: impl Into<String>) {
        self.items.push(ReportItem {
            severity: severity.into(),
            subsystem: subsystem.into(),
            message: message.into(),
        });
    }
}

/// Keep the unused-import lint quiet for helpers some builds do not use.
#[allow(dead_code)]
fn _uses(_: StrMap<Value>) {}
