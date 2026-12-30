//! Port of rageconv/materials/mapping.py: GTA V (gen9 / legacy) -> GTA VI material translation.
//!
//! Main entry: `translate(rec, names, registry, lowest_detail, available_textures, skins, tank, alpha_badges)`.
//! Rule tables are generated verbatim from the Python module (same order, same evidence text).
use crate::hashes::joaat;
use crate::ir;
use crate::materials::registry::{MaterialInstance, ShaderRegistry};
use crate::materials::shadergroup::ShaderRecord;
use crate::pyobj;
use crate::pyobj::{FromValue, NotByte, ToValue};
use crate::textures::material_colour::source_name;
use crate::value::{Dict, Value};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
mod matcher;

/// Shader-level rule (Python `ShaderRule`).
#[derive(Clone, Debug, Default)]
pub struct ShaderRule {
    pub pattern: String,
    pub target: Option<String>,
    pub bucket: Option<i64>,
    pub confidence: String,
    pub evidence: String,
    pub alternatives: Vec<String>,
    pub missing: Option<String>,
    pub lod_target: Option<String>,
}

impl ShaderRule {
    fn simple(
        pattern: &str,
        target: Option<&str>,
        bucket: Option<i64>,
        confidence: &str,
        evidence: &str,
    ) -> Self {
        ShaderRule {
            pattern: pattern.into(),
            target: target.map(String::from),
            bucket,
            confidence: confidence.into(),
            evidence: evidence.into(),
            ..Default::default()
        }
    }
}

/// Parameter rule (Python `ParamRule`; `transform` is never set).
#[derive(Clone, Debug)]
pub struct ParamRule {
    pub action: String,
    pub target: Option<String>,
    pub confidence: String,
    pub evidence: String,
}
type P = ParamRule;
impl ParamRule {
    fn new(action: &str, target: Option<&str>, confidence: &str, evidence: &str) -> Self {
        ParamRule {
            action: action.into(),
            target: target.map(String::from),
            confidence: confidence.into(),
            evidence: evidence.into(),
        }
    }
}

fn shader_rules() -> Vec<ShaderRule> {
    vec![
        ShaderRule { pattern: "^vehicle_paint\\d+(_enveff|_lvr|_emissive)?$".into(), target: Some("standard_vehicle_2lyr").map(String::from), bucket: Some(0), confidence: "SI".into(), evidence: "VI banshee body panels: standard_vehicle_2lyr (246 instances in _hi/_mid/parts), standard_vehicle_2lyr_lod (198, lowest-detail resources) [VN usage]; paint colour comes from the 8-slice 128x256 palette FBC2B8D31C2F4684 bound at slot 9 in every instance [VN] and is indexed by per-instance runtime records (shader_formats.md, SA-published, not re-verified)".into(), alternatives: vec![], missing: None, lod_target: Some("standard_vehicle_2lyr_lod").map(String::from) },
        ShaderRule { pattern: "^vehicle_(mesh|mesh_enveff|mesh2_enveff|shuts|interior|interior2|detail|detail2|generic|basic|cloth|cloth2)$".into(), target: Some("standard_vehicle_2lyr").map(String::from), bucket: Some(0), confidence: "SI".into(), evidence: "VI uses the 2lyr family for body, trim and interior (all 2lyr instances bind the palette; DiffuseTex (verified name, slot 2) carries real colour textures in 2lyr_cutout instances, e.g. 791610A0630895EB) [VN usage]; non-paint V materials keep their colour via DiffuseTex".into(), alternatives: vec!["standard_vehicle (non-2lyr; has DiffuseTex/SpecularTex/BumpTex/fresnel/specMapIntMask; only bucket-3 instances in fixtures)".into(), "standard_vehicle_interior_2lyr (runtime name; no native sample)".into()], missing: None, lod_target: Some("standard_vehicle_2lyr_lod").map(String::from) },
        ShaderRule { pattern: "^vehicle_cutout$".into(), target: Some("standard_vehicle_2lyr_cutout").map(String::from), bucket: Some(3), confidence: "SI".into(), evidence: "name + bucket 3 (cutout) on all 13 VI instances [VN]".into(), alternatives: vec![], missing: None, lod_target: None },
        ShaderRule { pattern: "^vehicle_(decal|decal2|badges)$".into(), target: Some("standard_vehicle_2lyr_decal").map(String::from), bucket: Some(2), confidence: "HY".into(), evidence: "name 'decal' + bucket 2 on VI instances [VN]; V badges/decals are alpha (bucket 1) overlays".into(), alternatives: vec!["standard_vehicle_alpha (bucket 1; has DiffuseTex/SpecularTex/BumpTex/bumpiness)".into()], missing: None, lod_target: None },
        ShaderRule { pattern: "^vehicle_vehglass(_inner)?$".into(), target: Some("standard_vehicle_glass").map(String::from), bucket: Some(1), confidence: "SI".into(), evidence: "name + bucket 1 on all 6 VI instances; VI glass schema contains DiffuseTex/SpecularTex/BumpTex and TintOverride whose native value (1,1,1,0) equals V DiffuseColorTint's (1,1,1,0) [VN values]".into(), alternatives: vec!["standard_vehicle_glass_windshield (runtime name; no native sample)".into()], missing: None, lod_target: None },
        ShaderRule { pattern: "^vehicle_(lightsemissive|lightsemissive_siren|emissive_opaque|emissive_alpha|dash_emissive|dash_emissive_opaque)$".into(), target: Some("standard_vehicle_emissive_layer").map(String::from), bucket: None, confidence: "HY".into(), evidence: "VI emissive_layer schema contains DiffuseTex, SpecularTex, BumpTex, EmissiveTex and emissivemultiplier (all names verified by dictionary) [VN schema]; which VI geometry is the light lens is not yet established".into(), alternatives: vec!["standard_vehicle_alpha (bucket 1 lens-like transparency)".into(), "standard_vehicle_emissive_animated_bones (dash needles?)".into()], missing: None, lod_target: None },
        ShaderRule { pattern: "^vehicle_tire(_emissive)?$".into(), target: None, bucket: None, confidence: "SI".into(), evidence: "VI tyres are separate resources using standard_vehicle_2lyr_tyre_inst (0x99ad6fc9, name verified by runtime names); no native sample in the fixtures".into(), alternatives: vec![], missing: Some("levels.rpf/levels/americas/vehicles/vehicles_wheels.rpf: one tyre_*_hi.zdr referenced by the Banshee base-spec preset (tyres slot) — needed for the tyre_inst descriptor/defaults").map(String::from), lod_target: None },
        ShaderRule { pattern: "^vehicle_licenseplate$".into(), target: None, bucket: None, confidence: "SI".into(), evidence: "VI has standard_vehicle_2lyr_licenseplate (runtime name) but no native sample in the fixtures".into(), alternatives: vec![], missing: Some("any VI vehicle resource using standard_vehicle_2lyr_licenseplate (plate mod drawable)").map(String::from), lod_target: None },
        ShaderRule { pattern: "^vehicle_(track|track2|track_ammo|track_emissive|track_siren|track2_emissive|blurredrotor|blurredrotor_emissive)$".into(), target: None, bucket: None, confidence: "UN".into(), evidence: "no VI counterpart identified".into(), alternatives: vec![], missing: None, lod_target: None },
    ]
}

fn param_rules() -> Vec<(&'static str, ParamRule)> {
    vec![
        ("boundradius", P::new("engine", None, "SI", "V damage/deformation uniforms set at runtime (zero in every fixture instance); VI vehicle damage material path not identified")),
        ("damagemultiplier", P::new("engine", None, "SI", "V damage/deformation uniforms set at runtime (zero in every fixture instance); VI vehicle damage material path not identified")),
        ("damagetextureoffset", P::new("engine", None, "SI", "V damage/deformation uniforms set at runtime (zero in every fixture instance); VI vehicle damage material path not identified")),
        ("damagedwheeloffsets", P::new("engine", None, "SI", "V damage/deformation uniforms set at runtime (zero in every fixture instance); VI vehicle damage material path not identified")),
        ("bdebugdisplaydamagemap", P::new("engine", None, "SI", "V damage/deformation uniforms set at runtime (zero in every fixture instance); VI vehicle damage material path not identified")),
        ("bdebugdisplaydamagescale", P::new("engine", None, "SI", "V damage/deformation uniforms set at runtime (zero in every fixture instance); VI vehicle damage material path not identified")),
        ("damagetexture", P::new("engine", None, "SI", "engine-bound damage texture (empty slot in every V instance)")),
        ("depthbuffertex", P::new("engine", None, "VN", "engine-bound depth buffer (empty slot in every V instance)")),
        ("diffusetex", P::new("texture", Some("DiffuseTex"), "SI", "same parameter name in both games (joaat c8e8c282, dictionary-verified); VI 2lyr instances bind givemechecker (white) for painted parts and real colour textures for unpainted parts")),
        ("bumptex", P::new("texture", Some("BumpTex"), "SI", "same name/hash 1e77bf4c in V and VI schemas (glass, alpha, emissive_layer, standard_vehicle). 2lyr has no BumpTex: see 2lyr override")),
        ("speculartex", P::new("texture", Some("SpecularTex"), "HY", "same name/hash c6f46e79; channel semantics differ (V: Blinn-Phong intensity mask; VI: unknown) — channel transform unresolved")),
        ("dirttex", P::new("native", Some("dirtdiffusetex"), "HY", "VI dirt is driven by native generic textures (slot 'dirtdiffusetex' inferred name, invariant key C9490FAC736FFB5A; dirt pattern A30A0BF9B5171DAE); V generic mud texture is replaced by the native set")),
        ("dirtlevelmod", P::new("native", None, "HY", "V dirt level modifier (1,1,1,1 in all instances); VI dirt level is per-instance runtime data (shader_formats.md); VI 'maxdirtintensity' kept native")),
        ("dirtcolor", P::new("native", None, "HY", "V dirt colour; VI dirt colour is taken from the palette (slot 15 R = dirt palette x, SA-published) — no material constant")),
        ("diffusecolor", P::new("unsupported", None, "HY", "V paint selector/tint (values (2,1,1),(2,2,2),(2,5,5),(1,1,1) in fixture). (2,y,z) is the GTA V paint-slot convention (community knowledge, not verified here). VI selects paint per instance record indexed by the vertex joint byte (SA-published) — no material field")),
        ("diffusecolor2", P::new("unsupported", None, "HY", "secondary tint (1,1,1,1 identity in all instances)")),
        ("diffusecolortint", P::new("copy", Some("TintOverride"), "HY", "V glass tint (1,1,1,0) and VI TintOverride (1,1,1,0) share the same native value; TintOverride is a dictionary-verified name")),
        ("matdiffusespecularrampenabled", P::new("unsupported", None, "HY", "V pearlescent/iridescent ramp switch (-1 = off in all instances)")),
        ("diffuseramptexture", P::new("unsupported", None, "HY", "V ramp texture (empty in all instances)")),
        ("specularramptexture", P::new("unsupported", None, "HY", "V ramp texture (empty in all instances)")),
        ("fresnel", P::new("copy", Some("fresnel"), "HY", "same name (b5fe3acb) in V and VI non-2lyr schemas; V Blinn-Phong vs VI PBR use not verified")),
        ("specular", P::new("unsupported", None, "HY", "V specular falloff (Blinn-Phong exponent); VI roughness source is the detail/material maps — gloss->roughness transform unresolved")),
        ("specularcolor", P::new("unsupported", None, "HY", "V specular intensity; no verified VI counterpart")),
        ("specularmapintensitymask", P::new("copy", Some("specMapIntMask"), "SI", "legacy V name of this parameter is specMapIntMask (CodeWalker 'old' name) = VI dictionary-verified hash ff11711d; both (1,0,0) natively")),
        ("specular2color", P::new("unsupported", None, "HY", "V second specular lobe / paint lerp (0,0.5,0,0)")),
        ("reflectivity", P::new("unsupported", None, "HY", "V reflective power; VI reflection is PBR/environment driven")),
        ("enveffthickness0", P::new("unsupported", None, "HY", "V environment-effect (snow/mud accumulation) uniforms; values are the V defaults (25, (1,0.001), 8) in all instances; no VI counterpart identified")),
        ("enveffscale0", P::new("unsupported", None, "HY", "V environment-effect (snow/mud accumulation) uniforms; values are the V defaults (25, (1,0.001), 8) in all instances; no VI counterpart identified")),
        ("envefftextileuv", P::new("unsupported", None, "HY", "V environment-effect (snow/mud accumulation) uniforms; values are the V defaults (25, (1,0.001), 8) in all instances; no VI counterpart identified")),
        ("snowtex0", P::new("unsupported", None, "HY", "V environment-effect (snow/mud accumulation) uniforms; values are the V defaults (25, (1,0.001), 8) in all instances; no VI counterpart identified")),
        ("snowtex1", P::new("unsupported", None, "HY", "V environment-effect (snow/mud accumulation) uniforms; values are the V defaults (25, (1,0.001), 8) in all instances; no VI counterpart identified")),
        ("emissivemultiplier", P::new("copy", Some("emissivemultiplier"), "SI", "same dictionary-verified name 5eebed48 in V vehicle_lightsemissive and VI emissive schemas")),
        ("dimmersetpacked", P::new("unsupported", None, "HY", "V light dimmer set (runtime-packed, zero in files)")),
        ("bumpiness", P::new("copy", Some("bumpiness"), "SI", "same dictionary-verified name f6712b81 in both games")),
        ("detailtex", P::new("unsupported", None, "HY", "V detail normal; VI 2lyr slots 0/8 hold packed detail maps (SA-published) — packing transform unresolved")),
        ("detailsettings", P::new("unsupported", None, "HY", "V detail tiling (1.5,1.5,13,13)")),
        ("tyredeformparams", P::new("unsupported", None, "SI", "tyre deformation; target tyre_inst not available")),
        ("tyredeformparams2", P::new("unsupported", None, "SI", "tyre deformation; target tyre_inst not available")),
        ("matwheelworld0", P::new("engine", None, "SI", "runtime wheel matrix (zero in file)")),
        ("matworldviewproj0", P::new("engine", None, "SI", "runtime matrix (zero in file)")),
        ("matwheelprevworldviewproj0", P::new("engine", None, "SI", "runtime matrix (zero in file)")),
        ("platebgtex", P::new("unsupported", None, "SI", "licence-plate parameter; VI plate shader has no native sample")),
        ("platebgbumptex", P::new("unsupported", None, "SI", "licence-plate parameter; VI plate shader has no native sample")),
        ("fonttexture", P::new("unsupported", None, "SI", "licence-plate parameter; VI plate shader has no native sample")),
        ("fontnormalmap", P::new("unsupported", None, "SI", "licence-plate parameter; VI plate shader has no native sample")),
        ("letterindex1", P::new("unsupported", None, "SI", "licence-plate parameter; VI plate shader has no native sample")),
        ("letterindex2", P::new("unsupported", None, "SI", "licence-plate parameter; VI plate shader has no native sample")),
        ("lettersize", P::new("unsupported", None, "SI", "licence-plate parameter; VI plate shader has no native sample")),
        ("numletters", P::new("unsupported", None, "SI", "licence-plate parameter; VI plate shader has no native sample")),
        ("licenseplatefontextents", P::new("unsupported", None, "SI", "licence-plate parameter; VI plate shader has no native sample")),
        ("licenseplatefonttint", P::new("unsupported", None, "SI", "licence-plate parameter; VI plate shader has no native sample")),
        ("fontnormalscale", P::new("unsupported", None, "SI", "licence-plate parameter; VI plate shader has no native sample")),
        ("distmapcenterval", P::new("unsupported", None, "SI", "licence-plate parameter; VI plate shader has no native sample")),
        ("distepsilonscalemin", P::new("unsupported", None, "SI", "licence-plate parameter; VI plate shader has no native sample")),
        ("fontoutlineminmaxdepthenabled", P::new("unsupported", None, "SI", "licence-plate parameter; VI plate shader has no native sample")),
        ("fontoutlinecolor", P::new("unsupported", None, "SI", "licence-plate parameter; VI plate shader has no native sample")),
    ]
}

fn target_overrides() -> Vec<(&'static str, Vec<(&'static str, ParamRule)>)> {
    vec![
        ("standard_vehicle_2lyr", vec![
            ("bumptex", P::new("texture", Some("fa0446c7"), "HY", "2lyr slot 12 = normal map per published RDNA2 analysis (shader_formats.md); native key is a flat 4x4 normal in all instances [VN]")),
            ("speculartex", P::new("unsupported", None, "HY", "2lyr has no SpecularTex; V spec mask has no verified 2lyr slot")),
            ("bumpiness", P::new("unsupported", None, "HY", "2lyr has no bumpiness parameter")),
            ("fresnel", P::new("unsupported", None, "HY", "2lyr has no fresnel parameter")),
            ("specularmapintensitymask", P::new("unsupported", None, "HY", "2lyr has no specMapIntMask parameter")),
        ]),
        ("standard_vehicle_2lyr_lod", vec![
            ("bumptex", P::new("texture", Some("fa0446c7"), "HY", "2lyr slot 12 = normal map per published RDNA2 analysis (shader_formats.md); native key is a flat 4x4 normal in all instances [VN]")),
            ("speculartex", P::new("unsupported", None, "HY", "2lyr has no SpecularTex; V spec mask has no verified 2lyr slot")),
            ("bumpiness", P::new("unsupported", None, "HY", "2lyr has no bumpiness parameter")),
            ("fresnel", P::new("unsupported", None, "HY", "2lyr has no fresnel parameter")),
            ("specularmapintensitymask", P::new("unsupported", None, "HY", "2lyr has no specMapIntMask parameter")),
        ]),
        ("standard_vehicle_2lyr_cutout", vec![
            ("bumptex", P::new("texture", Some("fa0446c7"), "HY", "2lyr slot 12 = normal map per published RDNA2 analysis (shader_formats.md); native key is a flat 4x4 normal in all instances [VN]")),
            ("speculartex", P::new("unsupported", None, "HY", "2lyr has no SpecularTex; V spec mask has no verified 2lyr slot")),
            ("bumpiness", P::new("unsupported", None, "HY", "2lyr has no bumpiness parameter")),
            ("fresnel", P::new("unsupported", None, "HY", "2lyr has no fresnel parameter")),
            ("specularmapintensitymask", P::new("unsupported", None, "HY", "2lyr has no specMapIntMask parameter")),
        ]),
        ("standard_vehicle_2lyr_reflector", vec![
            ("bumptex", P::new("texture", Some("fa0446c7"), "HY", "2lyr slot 12 = normal map per published RDNA2 analysis (shader_formats.md); native key is a flat 4x4 normal in all instances [VN]")),
            ("speculartex", P::new("unsupported", None, "HY", "2lyr has no SpecularTex; V spec mask has no verified 2lyr slot")),
            ("bumpiness", P::new("unsupported", None, "HY", "2lyr has no bumpiness parameter")),
            ("fresnel", P::new("unsupported", None, "HY", "2lyr has no fresnel parameter")),
            ("specularmapintensitymask", P::new("unsupported", None, "HY", "2lyr has no specMapIntMask parameter")),
        ]),
        ("standard_vehicle_2lyr_decal", vec![
            ("speculartex", P::new("unsupported", None, "HY", "2lyr has no SpecularTex; V spec mask has no verified 2lyr slot")),
            ("bumpiness", P::new("unsupported", None, "HY", "2lyr has no bumpiness parameter")),
            ("fresnel", P::new("unsupported", None, "HY", "2lyr has no fresnel parameter")),
            ("specularmapintensitymask", P::new("unsupported", None, "HY", "2lyr has no specMapIntMask parameter")),
            ("bumptex", P::new("texture", Some("fa0446c7"), "HY", "same normal hash and flat normal key as 2lyr, at decal slot 11")),
        ]),
    ]
}

struct Tables {
    shader_rules: Vec<(Regex, ShaderRule)>,
    param_rules: HashMap<&'static str, ParamRule>,
    target_overrides: HashMap<&'static str, HashMap<&'static str, ParamRule>>,
    generic: Regex,
    lantern: Regex,
    decoration: Regex,
    sign: Regex,
}

fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(|| Tables {
        shader_rules: shader_rules()
            .into_iter()
            .map(|r| (Regex::new(&r.pattern).unwrap(), r))
            .collect(),
        param_rules: param_rules().into_iter().collect(),
        target_overrides: target_overrides()
            .into_iter()
            .map(|(t, v)| (t, v.into_iter().collect()))
            .collect(),
        generic: Regex::new(
            r"^(vehicle_generic|vehicle_genericmud|blank_|black$|white$|generic_|dinghyblack)",
        )
        .unwrap(),
        lantern: Regex::new(r"(?:^|[_-])(?:lantglass|lantern(?:[_-]?glass)?)(?:$|[_-])").unwrap(),
        decoration: Regex::new(r"(?:^|[_-])(?:glow|flames?|lantern|markers?)$").unwrap(),
        sign: Regex::new(r"_sign_\d+$").unwrap(),
    })
}

/// Python `GENERIC_V_TEXTURE.match(name)`.
pub fn generic_v_texture(name: &str) -> bool {
    tables().generic.is_match(name)
}

pub fn find_shader_rule(v_name: Option<&str>) -> Option<ShaderRule> {
    let n = v_name.unwrap_or("");
    tables()
        .shader_rules
        .iter()
        .find(|(re, _)| re.is_match(n))
        .map(|(_, r)| r.clone())
}

/// A Python tuple of strings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StrTuple(pub Vec<String>);
impl NotByte for StrTuple {}
impl FromValue for StrTuple {
    fn from_value(v: &Value) -> Result<Self, String> {
        Vec::<String>::from_value(v).map(StrTuple)
    }
}
impl ToValue for StrTuple {
    fn to_value(&self) -> Value {
        Value::Tuple(self.0.iter().map(|s| Value::Str(s.clone())).collect())
    }
}

pyobj! {
    pub struct ParamAction = "ParamAction" {
        pub source: String,
        pub kind: String,
        pub action: String,
        pub target: Option<String>,
        pub confidence: String,
        pub evidence: String,
        /// None | str | list[float]
        pub source_value: Value,
        /// None | str | list[float] | dict
        pub result: Value,
    }
}

pyobj! {
    pub struct MaterialPlan = "MaterialPlan" {
        pub v_shader: String,
        pub v_hash: i64,
        pub target: Option<String>,
        pub confidence: String,
        pub evidence: String,
        pub alternatives: StrTuple,
        pub material: Option<MaterialInstance>,
        pub actions: Vec<ParamAction>,
        pub unsupported: Vec<String>,
        pub approximations: Vec<String>,
        pub missing: Option<String>,
    }
}

impl MaterialPlan {
    /// Palette paint using the game's neutral base. An imported texture with
    /// the same name has a texture action and must keep its authored inputs.
    pub(crate) fn native_paint_base(&self) -> bool {
        self.v_shader.starts_with("vehicle_paint")
            && self.actions.iter().any(|a| {
                (a.source.eq_ignore_ascii_case("DiffuseTex")
                    || a.source.eq_ignore_ascii_case("DiffuseSampler"))
                    && (a.action == "neutral_base" || (a.action == "native"
                        && a.source_value.as_str().is_some_and(|name| {
                            name.eq_ignore_ascii_case("vehicle_generic_smallspecmap")
                        })))
            })
    }
}

impl ParamAction {
    /// Python `source_value` as a list of floats (value parameters), else None.
    pub fn source_floats(&self) -> Option<Vec<f64>> {
        self.source_value
            .as_seq()
            .map(|s| s.iter().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect())
    }
}

fn rule_for(param: &str, target: Option<&str>) -> ParamRule {
    let k = param.to_lowercase();
    if target == Some("standard_vehicle") {
        match k.as_str() {
            "platebgtex" => return P::new("texture", Some("DiffuseTex"), "HY", "static plate background without runtime lettering"),
            "platebgbumptex" => return P::new("texture", Some("BumpTex"), "HY", "static plate background normal"),
            _ => {}
        }
    }
    if k == "emissivetex" && target == Some("standard_vehicle_emissive_layer") {
        return P::new("texture", Some("EmissiveTex"), "SI", "native emission map");
    }
    let t = tables();
    if let Some(ov) = target.and_then(|t_| t.target_overrides.get(t_)) {
        if let Some(r) = ov.get(k.as_str()) {
            return r.clone();
        }
    }
    t.param_rules
        .get(k.as_str())
        .cloned()
        .unwrap_or_else(|| P::new("unsupported", None, "UN", "no rule for this V parameter"))
}

/// Shared TTDB references on the outward-facing surface of banshee_bonnet_01.
const PANEL_TEXTURES: &[(&[i64], &str, i64)] = &[
    (&[0, 8], "791610A0630895EB", 0xF557773D),
    (&[2], "5D7A3A87CC19967D", 0x5C74C225),
    (&[3, 18], "C519947BDA597C29", 0xF16081FC),
    (&[6], "8C2357FDD6632EFA", 0xC9B84A7A),
    (&[7, 20], "B779C132FE254F7D", 0x52F993F3),
    (&[9], "FBC2B8D31C2F4684", 0x9A6E4064),
    (&[10], "A30A0BF9B5171DAE", 0xD252767D),
    (&[11], "3EFCDAA9ED559FE6", 0x58033568),
    (&[12, 14], "2A56E284D28087E1", 0x56A14C7C),
    (&[13, 21], "AD54F974B44DD962", 0x89AE2DD8),
    (&[15], "C9490FAC736FFB5A", 0x05EE120C),
    (&[17], "EEC71C7E36E5F055", 0x448935D4),
    (&[19], "A3F01A6695BBAF51", 0x653BCA2C),
    (&[22], "C526CA4DFEACE569", 0xCE1D9C0E),
];

/// Python `_panel_defaults(mat)`.
pub fn _panel_defaults(mat: &mut MaterialInstance) -> Result<(), String> {
    let source = "native exterior panel approximation";
    // {slot: hash}: a later parameter with the same slot wins
    let mut params: HashMap<i64, i64> = HashMap::new();
    for p in mat.schema.params.iter().filter(|p| p.kind == "texture") {
        params.insert(p.slot.unwrap(), p.hash);
    }
    for (slots, key, name_hash) in PANEL_TEXTURES {
        for slot in slots.iter() {
            let h = *params
                .get(slot)
                .ok_or_else(|| format!("KeyError: {slot}"))?;
            mat.set_texture(h, Some(key), source, Some(*name_hash))?;
        }
    }
    mat.set_value(0x5C42CDA8i64, &[3.5], source)?;
    mat.set_value(0xC58720B3i64, &[2.5], source)?;
    Ok(())
}

fn supplied_has(supplied: Option<&HashSet<String>>, name: &str) -> bool {
    supplied.map_or(false, |s| s.contains(name))
}

// Some V exporters write a literal "None" for an unused sampler. Treat it
// like a null slot only when the texture inventory rules out a real asset.
fn placeholder_texture(name: &str, supplied: Option<&HashSet<String>>) -> bool {
    name.eq_ignore_ascii_case("none") && supplied.is_some_and(|names| !names.contains("none"))
}

#[test]
fn none_sampler_requires_a_known_inventory_without_a_matching_texture() {
    let mut names = HashSet::new();
    assert!(placeholder_texture("None", Some(&names)));
    assert!(!placeholder_texture("None", None));
    assert!(!placeholder_texture("leds", Some(&names)));
    assert!(!placeholder_texture("none_spec", Some(&names)));
    names.insert("none".to_string());
    assert!(!placeholder_texture("None", Some(&names)));
}

// Shared-name conventions are a fallback for unresolved references only.
fn use_shared_texture(name: &str, supplied: Option<&HashSet<String>>) -> bool {
    !supplied_has(supplied, name) && generic_v_texture(name)
}

#[test]
fn exact_local_names_override_every_shared_prefix() {
    let supplied: HashSet<_> = [
        "generic_glass", "generic_fabric", "vehicle_generic_smallspecmap",
        "vehicle_genericmud", "blank_normal", "black", "white", "dinghyblack",
    ].into_iter().map(String::from).collect();
    for key in &supplied {
        assert!(use_shared_texture(key, None), "{key}");
        assert!(!use_shared_texture(key, Some(&supplied)), "{key}");
    }
    assert!(use_shared_texture("generic_fabric_2", Some(&supplied)));
}

/// Python `textured_shut(diffuse, supplied, selector)`.
pub fn textured_shut(
    diffuse: Option<&str>,
    supplied: Option<&HashSet<String>>,
    selector: &[f64],
) -> bool {
    match diffuse {
        Some(d) if !d.is_empty() => {
            supplied_has(supplied, d)
                && selector.len() >= 3
                && selector[0] == 2.0
                && selector[1] == 5.0
                && selector[2] == 5.0
        }
        _ => false,
    }
}

fn unpack_f32(b: &[u8]) -> Vec<f64> {
    b.chunks_exact(4)
        .map(|c| f32::from_le_bytes(c.try_into().unwrap()) as f64)
        .collect()
}

fn tex_name_lower(rec: &ShaderRecord, slot: usize) -> Option<String> {
    rec.textures[slot]
        .as_ref()
        .map(|t| t.name.clone().unwrap_or_default().to_lowercase())
}

// Local overlays include decals, tinted lenses and night-lit window strips.
fn overlay_shader(name: Option<&str>) -> bool {
    matches!(name, Some("vehicle_badges" | "vehicle_decal" | "vehicle_decal2" | "emissivenight"))
}

pub(crate) fn masked_overlay(
    shader: &ir::Shader,
    assets: Option<&HashMap<String, ir::Texture>>,
    decode: DecodeRgba,
) -> bool {
    if !overlay_shader(shader.name.as_deref()) {
        return false;
    }
    let Some(tex) = shader.params.iter()
        .find(|p| p.name.as_deref() == Some("DiffuseSampler"))
        .and_then(|p| p.value.get("name")?.as_str())
        .and_then(|name| assets?.get(&name.to_lowercase()))
    else { return false };
    tex.mips.first().and_then(|mip| decode(mip, tex.width, tex.height, tex.dxgi_format).ok())
        .is_some_and(|rgba| needs_overlay_alpha(&rgba))
}

/// Whether a decoded RGBA texture carries a usable transparency mask.
pub fn needs_overlay_alpha(rgba: &[u8]) -> bool {
    let mut alpha = rgba.chunks_exact(4).map(|p| p[3]);
    // Fully clear, opaque, and single-step compression noise are not masks.
    alpha.clone().any(|a| a < 254) && alpha.any(|a| a > 1)
}

#[test]
fn overlay_accepts_cutouts_and_uniform_translucent_lenses() {
    assert!(needs_overlay_alpha(&[255,255,255,0, 255,255,255,255]));
    assert!(needs_overlay_alpha(&[0,0,0,111]));
    assert!(needs_overlay_alpha(&[250,12,0,126]));
    assert!(!needs_overlay_alpha(&[255,255,255,0]));
    assert!(!needs_overlay_alpha(&[255,255,255,255]));
    assert!(!needs_overlay_alpha(&[255,255,255,0, 0,0,0,1]));
}

// A plain GTA V "default" surface has no vehicle paint selector. Both
// paths require an actual local colour map (checked by _textured_trim).
fn diffuse_only_mesh(shader: &str, maps: &[(String, String)], selector: &[f64]) -> bool {
    (shader == "default" || (shader == "vehicle_mesh" && selector.starts_with(&[2., 5., 5.])))
        && maps.len() == 1 && maps[0].0 == "diffusetex"
        && !maps[0].1.is_empty()
}

#[test]
fn diffuse_atlas_preserves_paint_chrome_and_normal_map_exceptions() {
    let mut maps = vec![("diffusetex".to_string(), "equipment".to_string())];
    let trim = [2., 5., 5.];
    assert!(diffuse_only_mesh("vehicle_mesh", &maps, &trim));
    assert!(diffuse_only_mesh("default", &maps, &[]));
    assert!(!diffuse_only_mesh("default", &[], &[]));
    assert!(!diffuse_only_mesh("vehicle_paint1", &maps, &trim));
    assert!(!diffuse_only_mesh("vehicle_mesh", &maps, &[2., 1., 1.]));
    maps[0].1 = "vehicle_generic_chrome_colour".into();
    assert!(diffuse_only_mesh("vehicle_mesh", &maps, &trim));
    maps[0].1 = "equipment".into();
    maps.push(("bumptex".into(), "normal".into()));
    assert!(!diffuse_only_mesh("default", &maps, &[]));
    assert!(!diffuse_only_mesh("vehicle_mesh", &maps, &trim));
}

// A shared black base often has no entry in the vehicle dictionary.
// Its independent specular map still defines the finish on the trim.
pub const TRIM_BLACK: [u8; 3] = [10; 3];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrimFinish {
    Textured,
    Chrome,
}

// Black can be the base of a mirror finish. Only infer it from a dedicated,
// solid swatch. R carries strength and G gloss. Neutral greys and packed
// high-gloss maps both occur, but a bright G alone also occurs on plastic.
fn chrome_swatch(name: &str, tex: &ir::Texture) -> bool {
    if generic_v_texture(name) || !(1..=64).contains(&tex.width)
        || !(1..=64).contains(&tex.height) || tex.depth > 1
    {
        return false;
    }
    let Some(mip) = tex.mips.first() else { return false };
    let Ok(rgba) = crate::textures::decode::decode_rgba(
        mip, tex.width as usize, tex.height as usize, tex.dxgi_format,
    ) else { return false };
    let Some(pixel @ &[r, g, b, 255]) = rgba.data.first_chunk::<4>() else { return false };
    let neutral = r >= 200 && r.abs_diff(g) <= 5;
    let polished = r >= 120 && g >= 250;
    r.abs_diff(b) <= 5 && (neutral || polished)
        && rgba.data.chunks_exact(4).all(|p| p == pixel)
}

#[test]
fn chrome_requires_a_dedicated_opaque_uniform_specular_swatch() {
    let swatch = |pixel: [u8; 4]| ir::Texture {
        width: 4, height: 4, dxgi_format: 28, mips: vec![pixel.repeat(16)],
        ..Default::default()
    };
    assert!(chrome_swatch("polish", &swatch([216, 216, 216, 255])));
    assert!(chrome_swatch("polish", &swatch([126, 255, 126, 255])));
    assert!(!chrome_swatch("vehicle_generic_smallspecmap", &swatch([255; 4])));
    for pixel in [[90, 204, 90, 255], [255, 211, 24, 255], [99, 97, 99, 255], [216, 216, 216, 0]] {
        assert!(!chrome_swatch("polish", &swatch(pixel)));
    }
    let mut map = swatch([216, 216, 216, 255]);
    *map.mips[0].last_mut().unwrap() = 0;
    assert!(!chrome_swatch("polish", &map));
    map.mips.clear();
    assert!(!chrome_swatch("polish", &map));
}

// Require actual uniform pixels, not a colour inferred from a filename.
fn uniform_pixel(t: &ir::Texture) -> Option<[u8; 4]> {
    if !(1..=64).contains(&t.width) || !(1..=64).contains(&t.height) || t.depth > 1 { return None; }
    let rgba = crate::textures::decode::decode_rgba(t.mips.first()?, t.width as usize,
        t.height as usize, t.dxgi_format).ok()?.data;
    let pixel = *rgba.first_chunk::<4>()?;
    rgba.chunks_exact(4).all(|p| p == pixel).then_some(pixel)
}

// Enhanced shaders can also contain a non-texture called DiffuseSampler.
// Match the parameter type as well as the Legacy or Enhanced name.
pub(crate) fn mesh_slot(s: &ir::Shader, key: &str) -> Option<usize> {
    let enhanced = match key {
        "DiffuseSampler" => "DiffuseTex",
        "SpecSampler" => "SpecularTex",
        "BumpSampler" => "BumpTex",
        "DirtSampler" => "DirtTex",
        _ => return None,
    };
    s.params.iter().position(|p| p.name.as_deref().is_some_and(|n| n == key || n == enhanced)
        && p.value.get("name").and_then(|v| v.as_str()).is_some())
}

pub fn mesh_texture<'a>(s: &'a ir::Shader, key: &str) -> Option<&'a str> {
    s.params[mesh_slot(s, key)?].value.get("name")?.as_str()
}

pub(crate) fn mesh_selector(s: &ir::Shader) -> Option<Vec<f64>> {
    s.params.iter().find_map(|p| match p.name.as_deref()? {
        "matDiffuseColor" | "DiffuseColor" => Some(p.value.as_nd()?.as_f64_vec()),
        _ => None,
    })
}

pub fn polished_hardware(s: &ir::Shader, assets: &HashMap<String, ir::Texture>) -> bool {
    if s.name.as_deref() != Some("vehicle_mesh") || s.draw_bucket != 0 { return false; }
    let name = |key: &str| mesh_texture(s, key).map(str::to_lowercase);
    let pixel = |key| uniform_pixel(assets.get(&name(key)?)?);
    if !mesh_selector(s).is_some_and(|v| v.starts_with(&[2., 5., 5.]))
        || name("SpecSampler").as_deref() != Some("vehicle_generic_smallspecmap")
        || assets.contains_key("vehicle_generic_smallspecmap")
    {
        return false;
    }
    let shared_flat = name("BumpSampler").as_deref() == Some("blank_normal")
        && !assets.contains_key("blank_normal");
    match pixel("DiffuseSampler") {
        // GTA V chrome can use a black base with the default car dirt and
        // shared specular map. Allow a flat normal quantized by BC compression.
        Some([0, 0, 0, 255]) =>
            name("DirtSampler").as_deref() == Some("vehicle_genericmud_car")
                && (shared_flat || matches!(pixel("BumpSampler"), Some([124..=132, 124..=132, 255, 255]))),
        // Neutral metal hardware with a disabled dirt mask.
        Some([r @ 64..=192, g, b, 255]) if r == g && g == b =>
            pixel("DirtSampler") == Some([0, 0, 0, 255])
                && (shared_flat || matches!(pixel("BumpSampler"), Some([126..=130, 126..=130, 255, 255]))),
        _ => false,
    }
}

// Some authors use a translucent badge as the lens and a flake normal
// for sparkle. The alpha shader exaggerates that grain into ripples.
pub fn flake_lens(s: &ir::Shader, assets: &HashMap<String, ir::Texture>) -> bool {
    if s.name.as_deref() != Some("vehicle_badges") { return false; }
    let name = |key: &str| s.params.iter().find(|p| p.name.as_deref() == Some(key))?
        .value.get("name")?.as_str().map(str::to_lowercase);
    name("BumpSampler").is_some_and(|n| n.contains("flake"))
        && name("DiffuseSampler").is_some_and(|n| {
            (n.contains("glass") || n.contains("lens"))
                && matches!(assets.get(&n).and_then(uniform_pixel), Some([_, _, _, 1..=254]))
        })
}

#[test]
fn hardware_and_lenses_require_specific_sampler_combinations() {
    use crate::value::{Dict, NdArray, Value};
    let sampler = |key: &str, name: &str| {
        let mut data = Dict::new();
        data.set("name", name);
        ir::ShaderParam { name: Some(key.into()), value: Value::Dict(data), ..Default::default() }
    };
    let swatch = |pixel: [u8; 4]| ir::Texture {
        width: 4, height: 4, dxgi_format: 28, mips: vec![pixel.repeat(16)], ..Default::default()
    };
    let mut assets = HashMap::from([
        ("grey".into(), swatch([90, 90, 90, 255])),
        ("clean".into(), swatch([0, 0, 0, 255])),
        ("flat".into(), swatch([128, 128, 255, 255])),
        ("glass".into(), swatch([0, 0, 0, 140])),
    ]);
    let mesh = ir::Shader { name: Some("vehicle_mesh".into()), draw_bucket: 0, params: vec![
        sampler("DiffuseSampler", "grey"), sampler("SpecSampler", "vehicle_generic_smallspecmap"),
        sampler("DirtSampler", "clean"), sampler("BumpSampler", "flat"),
        ir::ShaderParam { name: Some("matDiffuseColor".into()),
            value: Value::Nd(NdArray::from_f32(vec![3], &[2., 5., 5.])), ..Default::default() }
    ], ..Default::default() };
    assert!(polished_hardware(&mesh, &assets));
    assets.insert("vehicle_generic_smallspecmap".into(), swatch([255; 4]));
    assert!(!polished_hardware(&mesh, &assets));
    assets.remove("vehicle_generic_smallspecmap");
    assets.get_mut("grey").unwrap().mips[0][0] = 0;
    assert!(!polished_hardware(&mesh, &assets));
    assets.insert("grey".into(), swatch([0, 0, 0, 255]));
    assert!(!polished_hardware(&mesh, &assets));

    let mut ring = mesh;
    ring.params[2] = sampler("DirtSampler", "vehicle_genericmud_car");
    assets.insert("flat".into(), swatch([132, 125, 255, 255]));
    assert!(polished_hardware(&ring, &assets));
    let mut shared = ring.clone();
    shared.params[3] = sampler("BumpSampler", "blank_normal");
    assert!(polished_hardware(&shared, &assets));
    assets.insert("blank_normal".into(), swatch([40, 100, 255, 255]));
    assert!(!polished_hardware(&shared, &assets));
    assets.remove("blank_normal");
    shared.params[3] = sampler("BumpSampler", "missing");
    assert!(!polished_hardware(&shared, &assets));
    shared.params[3] = sampler("BumpTex", "blank_normal");
    shared.params[0] = sampler("DiffuseTex", "grey");
    shared.params[1] = sampler("SpecularTex", "vehicle_generic_smallspecmap");
    shared.params[2] = sampler("DirtTex", "vehicle_genericmud_car");
    shared.params[4].name = Some("DiffuseColor".into());
    assert!(polished_hardware(&shared, &assets));
    shared.params[4].value = Value::Nd(NdArray::from_f32(vec![3], &[2., 1., 1.]));
    assert!(!polished_hardware(&shared, &assets));
    assets.insert("vehicle_generic_smallspecmap".into(), swatch([255; 4]));
    assert!(!polished_hardware(&ring, &assets));
    assets.remove("vehicle_generic_smallspecmap");
    ring.params[1] = sampler("SpecSampler", "mesh_spec");
    assert!(!polished_hardware(&ring, &assets));
    ring.params[1] = sampler("SpecSampler", "vehicle_generic_smallspecmap");
    assets.get_mut("flat").unwrap().mips[0][0] = 128;
    assert!(!polished_hardware(&ring, &assets));
    assets.insert("flat".into(), swatch([128, 128, 255, 255]));
    assets.get_mut("grey").unwrap().mips[0][0] = 1;
    assert!(!polished_hardware(&ring, &assets));

    let lens = ir::Shader { name: Some("vehicle_badges".into()), params: vec![
        sampler("DiffuseSampler", "glass"), sampler("BumpSampler", "paint_flake")
    ], ..Default::default() };
    assert!(flake_lens(&lens, &assets));
    assets.get_mut("glass").unwrap().mips[0][3] = 0;
    assert!(!flake_lens(&lens, &assets));
}

pub fn shared_black_trim(
    shader: &ir::Shader,
    assets: &HashMap<String, ir::Texture>,
) -> Option<TrimFinish> {
    let (base, finish) = shared_solid_trim(shader, |n| assets.get(n))?;
    (base == "black").then_some(finish)
}

/// Inspect the original samplers before adding any stand-ins. A black base
/// with a mirror swatch must still select the native chrome material.
pub(crate) fn shared_solid_trim<'a>(
    shader: &ir::Shader,
    lookup: impl Fn(&str) -> Option<&'a ir::Texture>,
) -> Option<(String, TrimFinish)> {
    if shader.name.as_deref() != Some("vehicle_mesh") {
        return None;
    }
    let sampler = |key: &str| mesh_texture(shader, key);
    let base = sampler("DiffuseSampler")?.to_ascii_lowercase();
    if crate::textures::solid::solid_colour(&base).is_none() || lookup(&base).is_some()
        || !texture_driven(&mesh_selector(shader)?)
    {
        return None;
    }
    let name = sampler("SpecSampler")?.to_lowercase();
    let spec = lookup(&name)?;
    let flat = sampler("BumpSampler").is_none_or(|b| {
        b.eq_ignore_ascii_case("blank_normal") && lookup("blank_normal").is_none()
    });
    let finish = if base == "black" && flat && chrome_swatch(&name, spec) {
        TrimFinish::Chrome
    } else {
        TrimFinish::Textured
    };
    Some((base, finish))
}

// A flat normal doesn't imply matte trim. The two-layer shader has no
// SpecularTex slot, so keep authored colour and specular maps together.
fn specular_trim(
    shader: &str,
    diffuse: &str,
    specular: Option<&str>,
    selector: &[f64],
    supplied: &HashSet<String>,
) -> bool {
    if !matches!(
        shader,
        "vehicle_mesh" | "vehicle_mesh_enveff" | "vehicle_mesh2_enveff"
            | "vehicle_generic" | "vehicle_basic"
    ) {
        return false;
    }
    // Preserve palette-driven paint and unknown palette selectors.
    if selector.first() == Some(&2.0)
        && !selector.starts_with(&[2., 5., 5.])
        && !selector.starts_with(&[2., 6., 6.])
    {
        return false;
    }
    let local = |name: &str| {
        !name.is_empty() && supplied.contains(name)
    };
    local(diffuse) && specular.is_some_and(local)
}

#[test]
fn specular_trim_requires_two_local_maps_and_preserves_special_materials() {
    let supplied = ["finish", "polish", "vehicle_generic_chrome_colour", "vehicle_generic_smallspecmap"]
        .map(String::from)
        .into_iter()
        .collect();
    let trim = [2., 5., 5.];
    let applies = |shader, colour, spec, selector: &[f64]| {
        specular_trim(shader, colour, spec, selector, &supplied)
    };
    assert!(applies("vehicle_mesh", "finish", Some("polish"), &trim));
    assert!(applies("vehicle_mesh_enveff", "finish", Some("polish"), &[]));
    for shader in ["vehicle_paint1", "vehicle_vehglass", "vehicle_lightsemissive", "vehicle_decal"] {
        assert!(!applies(shader, "finish", Some("polish"), &trim));
    }
    for selector in [[2., 1., 1.], [2., 2., 2.]] {
        assert!(!applies("vehicle_mesh", "finish", Some("polish"), &selector));
    }
    assert!(applies("vehicle_mesh", "finish", Some("vehicle_generic_smallspecmap"), &trim));
    assert!(applies("vehicle_mesh", "vehicle_generic_chrome_colour", Some("polish"), &trim));
    for spec in [None, Some("missing")] {
        assert!(!applies("vehicle_mesh", "finish", spec, &trim));
    }
    assert!(!applies("vehicle_mesh", "missing", Some("polish"), &trim));
}

fn _textured_trim(
    rec: &ShaderRecord,
    names: &HashMap<u32, String>,
    shader: Option<&str>,
    supplied: Option<&HashSet<String>>,
    tank: bool,
) -> bool {
    let shader = match shader {
        Some(s) if !s.is_empty() => s,
        _ => return false,
    };
    let Some(available) = supplied.filter(|s| !s.is_empty()) else {
        return false;
    };
    let mut maps: Vec<(String, String)> = vec![];
    let mut selector = Vec::new();
    for p in &rec.descriptor.params {
        if p.kind() == 3 && names.get(&p.hash).is_some_and(|n| n.eq_ignore_ascii_case("DiffuseColor")) {
            selector = unpack_f32(rec.value(p));
        } else if p.kind() == 0 {
            if let Some(n) = tex_name_lower(rec, p.index()) {
                let k = names
                    .get(&p.hash)
                    .cloned()
                    .unwrap_or_default()
                    .to_lowercase();
                if let Some(e) = maps.iter_mut().find(|(x, _)| *x == k) {
                    e.1 = n;
                } else {
                    maps.push((k, n));
                }
            }
        }
    }
    let get = |k: &str| maps.iter().find(|(x, _)| x == k).map(|(_, v)| v.as_str());
    let diffuse = get("diffusetex");
    if shader == "vehicle_shuts" {
        return textured_shut(diffuse, supplied, &selector);
    }
    let d = match diffuse {
        Some(d) if !d.is_empty() => d,
        _ => return false,
    };
    if !supplied_has(supplied, d) {
        return false;
    }
    if shader == "vehicle_track" || shader == "vehicle_track2" || (tank && shader == "vehicle_tire")
    {
        return true;
    }
    if diffuse_only_mesh(shader, &maps, &selector)
        || specular_trim(shader, d, get("speculartex"), &selector, available)
    {
        return true;
    }
    let bump = get("bumptex");
    let dirt = get("dirttex");
    let trim_selector = selector.starts_with(&[2., 5., 5.]) || selector.starts_with(&[2., 6., 6.]);
    matches!(
        shader,
        "vehicle_interior"
            | "vehicle_interior2"
            | "vehicle_detail"
            | "vehicle_detail2"
            | "vehicle_cloth"
            | "vehicle_cloth2"
    ) || (shader == "vehicle_mesh"
        && (bump.is_some_and(|b| supplied_has(supplied, b))
            || (trim_selector
                && bump.is_none_or(|b| b == "blank_normal" || generic_v_texture(b)))
            || (matches!(dirt, Some("no_dirt") | Some("nodirt")) && bump == Some("blank_normal"))
            || (matches!(
                dirt,
                Some("black") | Some("dinghyblack") | Some("vehicle_generic_black_plastic")
            ) && (bump == Some("blank_normal") || generic_v_texture(bump.unwrap_or(""))))))
}

fn shared_black_trim_fallback(
    rec: &ShaderRecord,
    names: &HashMap<u32, String>,
    shader: Option<&str>,
    supplied: Option<&HashSet<String>>,
) -> bool {
    if shader != Some("vehicle_mesh") || supplied.is_none_or(|s| s.is_empty() || supplied_has(supplied, "black")) {
        return false;
    }
    let mut diffuse = None;
    let mut bump = None;
    let mut selector = Vec::new();
    for p in &rec.descriptor.params {
        let k = names.get(&p.hash).map(|s| s.to_ascii_lowercase());
        match (p.kind(), k.as_deref()) {
            (3, Some("diffusecolor")) => selector = unpack_f32(rec.value(p)),
            (0, Some("diffusetex")) => diffuse = tex_name_lower(rec, p.index()),
            (0, Some("bumptex")) => bump = tex_name_lower(rec, p.index()),
            _ => {}
        }
    }
    matches!(
        diffuse.as_deref(),
        Some("black" | "dinghyblack" | "vehicle_generic_black_plastic")
    ) && (selector.starts_with(&[2., 5., 5.]) || selector.starts_with(&[2., 6., 6.]))
        && bump.as_deref().is_none_or(|b| b == "blank_normal")
}

/// Python `lantern_glass(diffuse, supplied)`.
pub fn lantern_glass(diffuse: &str, supplied: Option<&HashSet<String>>) -> bool {
    supplied.map_or(false, |s| !s.is_empty())
        && supplied_has(supplied, diffuse)
        && tables().lantern.is_match(diffuse)
}

/// Some exports put the entire body on a lamp shader. Require matching
/// PBR textures, untagged vertex alpha and a majority of the main mesh.
pub fn emissive_body_atlas(
    d: &ir::Drawable,
    index: usize,
    assets: &HashMap<String, ir::Texture>,
) -> bool {
    let Some(s) = d.shaders.get(index) else { return false };
    if s.name.as_deref() != Some("vehicle_lightsemissive") || s.draw_bucket != 1 {
        return false;
    }
    let texture = |param: &str| {
        s.params.iter().find(|p| p.name.as_deref() == Some(param))
            .and_then(|p| p.value.get("name")?.as_str())
            .map(str::to_ascii_lowercase)
    };
    let Some(diffuse) = texture("DiffuseSampler") else { return false };
    let Some(prefix) = source_name(&diffuse).strip_suffix("_basecolor") else { return false };
    let metal = format!("{prefix}_metallic");
    if texture("SpecSampler").as_ref() != Some(&metal)
        || !assets.contains_key(&diffuse) || !assets.contains_key(&metal)
    {
        return false;
    }
    let Some(lod) = d.lods.iter().flatten().find(|l| !l.models.is_empty()) else {
        return false;
    };
    let mut body = 0;
    let mut total = 0;
    for g in lod.models.iter().flat_map(|m| &m.geometries) {
        total += g.indices.size();
        if g.shader_index == index as i64 {
            let Some(Some(c)) = g.vertices.colors.first() else { return false };
            if c.shape != [g.vertices.count(), 4] || c.data.chunks_exact(4).any(|p| p[3] != 255) {
                return false;
            }
            body += g.indices.size();
        }
    }
    body > total / 2
}

#[test]
fn body_atlas_requires_paired_maps_untagged_alpha_and_mesh_majority() {
    use crate::value::NdArray;
    let sampler = |param: &str, name: &str| {
        let mut fields = Dict::new();
        fields.set("name", name);
        ir::ShaderParam {
            name: Some(param.into()), value: Value::Dict(fields), ..Default::default()
        }
    };
    let shader = ir::Shader {
        name: Some("vehicle_lightsemissive".into()),
        draw_bucket: 1,
        params: vec![
            sampler("DiffuseSampler", "Body_BaseColor"),
            sampler("SpecSampler", "Body_Metallic"),
        ],
        ..Default::default()
    };
    let mut assets = HashMap::from([("body_basecolor".into(), ir::Texture::default())]);
    let check = |shader: &ir::Shader, assets: &HashMap<String, ir::Texture>, alpha: u8, other: usize| {
        let mesh = ir::Geometry {
            vertices: ir::VertexData {
                positions: NdArray::from_f32(vec![3, 3], &[0.; 9]),
                colors: vec![Some(NdArray::from_u8(vec![3, 4], &[255, 255, 255, alpha].repeat(3)))],
                ..Default::default()
            },
            indices: NdArray::from_i64(vec![2, 3], &[0, 1, 2, 0, 2, 1]),
            shader_index: 0,
            ..Default::default()
        };
        let other = ir::Geometry {
            shader_index: 1,
            indices: NdArray::from_i64(vec![other, 3], &[0, 1, 2].repeat(other)),
            ..Default::default()
        };
        let model = ir::Model { geometries: vec![mesh, other], ..Default::default() };
        let d = ir::Drawable {
            shaders: vec![shader.clone()],
            lods: vec![Some(ir::Lod { models: vec![model], ..Default::default() })],
            ..Default::default()
        };
        emissive_body_atlas(&d, 0, assets)
    };
    assert!(!check(&shader, &assets, 255, 1));
    assets.insert("body_metallic".into(), ir::Texture::default());
    assert!(check(&shader, &assets, 255, 1));
    assert!(!check(&shader, &assets, 255, 2));
    assert!(!check(&shader, &assets, 5, 1));
    // A copy in the material's own colour still counts as the body's picture.
    let copy = "body_basecolor_rvc_times_cc0000";
    let mut tinted = shader.clone();
    tinted.params[0] = sampler("DiffuseSampler", copy);
    assert!(!check(&tinted, &assets, 255, 1));
    assets.insert(copy.into(), ir::Texture::default());
    assert!(check(&tinted, &assets, 255, 1));
}

#[test]
fn a_coloured_copy_follows_the_rules_for_its_picture() {
    let copy = |picture: &str| format!("{picture}_rvc_times_cc0000");
    assert!(tables().decoration.is_match(source_name(&copy("side_markers"))));
    let glass = copy("lantglass");
    assert!(lantern_glass(&glass, Some(&HashSet::from([glass.clone()]))));
}

fn _rotor_layer(shader: Option<&str>, diffuse: &str) -> bool {
    if matches!(
        shader,
        Some("vehicle_blurredrotor") | Some("vehicle_blurredrotor_emissive")
    ) {
        return true;
    }
    shader == Some("vehicle_lightsemissive")
        && diffuse.contains("glow")
        && ["blade", "rotor", "prop_"]
            .iter()
            .any(|t| diffuse.contains(t))
}

/// Shared picture of the stock lamps with metal and roughness: key, name hash and label.
const LAMP_SPECULAR: (&str, i64, &str) = ("C519947BDA597C29", 0xF16081FC, "native specular");

/// Gen9 texture hashes corresponding to DiffuseSampler2 and BumpSampler2.
pub const SECOND_DIFFUSE: u32 = 0x0DF47048;
pub const SECOND_NORMAL: u32 = 0xCC226BC0;

/// `rageconv.textures.decode.decode_rgba(data, width, height, dxgi)` -> RGBA8 (h*w*4). An `Err` stands for
/// NotImplementedError / RuntimeError, which the callers catch.
pub type DecodeRgba<'a> = &'a dyn Fn(&[u8], i64, i64, i64) -> Result<Vec<u8>, String>;

/// numpy `rgba[..., :3].std(axis=(0, 1)).max()` (float64: mean, then mean of squared deviations).
fn rgb_std_max(rgba: &[u8]) -> f64 {
    let n = rgba.len() / 4;
    let mut best = f64::NEG_INFINITY;
    for c in 0..3 {
        let vals: Vec<f64> = (0..n).map(|i| rgba[4 * i + c] as f64).collect();
        let mean = crate::npcompat::pairwise_sum(&vals) / n as f64;
        let sq: Vec<f64> = vals.iter().map(|v| (v - mean) * (v - mean)).collect();
        let s = (crate::npcompat::pairwise_sum(&sq) / n as f64).sqrt();
        if s > best || s.is_nan() {
            best = s;
        }
    }
    best
}

fn all_alpha_opaque(rgba: &[u8]) -> bool {
    rgba.chunks_exact(4).all(|p| p[3] == 255)
}

// A full opaque skin can replace a white modulation swatch, even when
// that swatch was supplied locally. Never discard patterned base artwork.
fn white_swatch(tex: &ir::Texture) -> bool {
    if tex.width > 64 || tex.height > 64 { return false; }
    opaque_white(tex)
}

// Vehicle authors also supply full-size white primary paint maps. Check
// the entire image, including alpha, before using the native panel base.
fn opaque_white(tex: &ir::Texture) -> bool {
    tex.mips.first().and_then(|mip| crate::textures::decode::decode_rgba(
        mip, tex.width as usize, tex.height as usize, tex.dxgi_format).ok())
        .is_some_and(|rgba| !rgba.data.is_empty() && rgba.data.iter().all(|&v| v == 255))
}

#[test]
fn neutral_paint_requires_every_channel_of_the_full_base() {
    let mut tex = ir::Texture {
        width: 512, height: 512, dxgi_format: 87, mip_count: 1,
        mips: vec![vec![255; 512 * 512 * 4]], ..Default::default()
    };
    assert!(opaque_white(&tex));
    assert!(!white_swatch(&tex)); // Keep the small-swatch limit for livery substitution.
    *tex.mips[0].last_mut().unwrap() = 0;
    assert!(!opaque_white(&tex));
    *tex.mips[0].last_mut().unwrap() = 255;
    tex.mips[0][0] = 254;
    assert!(!opaque_white(&tex));
}

pub(crate) fn texture_driven(selector: &[f64]) -> bool {
    selector.starts_with(&[2., 5., 5.]) || selector.starts_with(&[2., 6., 6.])
}

// Trim can get its entire colour from a uniform or low-contrast texture.
// A white modulation map, on the other hand, still needs the paint colour.
fn complete_base(shader: &str, selector: &[f64], rgba: &[u8]) -> bool {
    if rgba.is_empty() || !all_alpha_opaque(rgba) {
        return false;
    }
    if texture_driven(selector) {
        return rgba.chunks_exact(4).any(|p| p[..3].iter().any(|&c| c < 250));
    }
    shader == "vehicle_paint1" && rgb_std_max(rgba) >= 12.0
}

#[test]
fn solid_trim_is_not_a_palette_or_an_alpha_overlay() {
    for kind in ["vehicle_paint1", "vehicle_paint2"] {
        let gray = [128, 125, 128, 255];
        assert!(complete_base(kind, &[2., 5., 5.], &gray));
        assert!(complete_base(kind, &[2., 5., 5.], &[50, 65, 53, 255, 52, 60, 52, 255]));
        assert!(!complete_base(kind, &[2., 5., 5.], &[255; 4]));
        assert!(!complete_base(kind, &[2., 5., 5.], &[50, 65, 53, 0]));
        assert!(!complete_base(kind, &[2., 1., 1.], &gray));
        assert!(!complete_base(kind, &[2., 2., 2.], &gray));
    }
}

/// Supplied UV0 colour that can stand alone without palette modulation.
pub fn primary_paint_skin(
    shader: &ir::Shader,
    assets: Option<&HashMap<String, ir::Texture>>,
    decode: DecodeRgba,
) -> Option<String> {
    let assets = assets.filter(|a| !a.is_empty())?;
    let kind = shader.name.as_deref()?;
    if !matches!(kind, "vehicle_paint1" | "vehicle_paint2" | "vehicle_paint3") {
        return None;
    }
    let sampler = |param: &str| {
        shader.params.iter()
            .filter(|p| p.name.as_deref() == Some(param))
            .find_map(|p| p.value.get("name")?.as_str().filter(|s| !s.is_empty()))
    };
    let name = sampler("DiffuseSampler")?.to_lowercase();
    let tex = assets.get(&name)?;
    if tex.width.min(tex.height) < 64 {
        return None;
    }
    let selector = shader.params.iter()
        .find(|p| p.name.as_deref() == Some("matDiffuseColor"))
        .and_then(|p| p.value.as_nd())
        .map(|a| a.as_f64_vec())
        .unwrap_or_default();
    // Paint3 usually combines a paintable base and a separate overlay.
    // A repeated map on a texture-driven surface can supply the whole finish.
    // Leave distinct overlays, palette paints and their UVs on the layered path.
    if kind == "vehicle_paint3"
        && (!texture_driven(&selector)
            || !sampler("DiffuseSampler2").is_some_and(|n| n.eq_ignore_ascii_case(&name)))
    {
        return None;
    }
    let rgba = decode(tex.mips.first()?, tex.width, tex.height, tex.dxgi_format).ok()?;
    complete_base(kind, &selector, &rgba).then_some(name)
}

/// A numbered livery can also be bound directly to paint1's UV0 under
/// another name. Keep this separate from fully opaque replacement skins.
pub fn paint_layers(d: &ir::Drawable, assets: &HashMap<String, ir::Texture>) -> HashMap<usize, String> {
    let mut layers = HashMap::new();
    let signs: Vec<_> = assets.iter().filter(|(k, _)| tables().sign.is_match(k)).collect();
    if signs.is_empty() { return layers; }
    for (i, shader) in d.shaders.iter().enumerate() {
        if shader.name.as_deref() != Some("vehicle_paint1") { continue; }
        let param = |name: &str| shader.params.iter().find(|p| p.name.as_deref() == Some(name));
        if !param("matDiffuseColor").and_then(|p| p.value.as_nd())
            .is_some_and(|v| v.as_f64_vec().starts_with(&[2., 1., 1.])) { continue; }
        let Some(name) = param("DiffuseSampler").and_then(|p| p.value.get("name")?.as_str()) else { continue };
        let name = name.to_lowercase();
        let Some(tex) = assets.get(&name) else { continue };
        if tex.width.min(tex.height) < 64 || tex.width.max(tex.height) > 4096
            || !signs.iter().any(|(_, sign)| {
                (sign.width, sign.height, sign.dxgi_format) == (tex.width, tex.height, tex.dxgi_format)
                    && sign.mips.first() == tex.mips.first()
            }) { continue; }
        let Some(mip) = tex.mips.first() else { continue };
        if let Ok(rgba) = crate::textures::decode::decode_rgba(
            mip, tex.width as usize, tex.height as usize, tex.dxgi_format,
        ) {
            if !all_alpha_opaque(&rgba.data) && broad_colour_layer(&rgba.data) {
                layers.insert(i, name);
            }
        }
    }
    layers
}

fn broad_colour_layer(rgba: &[u8]) -> bool {
    let mut coverage = 0u64;
    let mut coloured = 0u64;
    for p in rgba.chunks_exact(4) {
        let alpha = u64::from(p[3]);
        coverage += alpha;
        if p[0].abs_diff(p[1]).max(p[1].abs_diff(p[2])) >= 16 {
            coloured += alpha;
        }
    }
    let total = (rgba.len() / 4) as u64 * 255;
    total > 0 && coverage * 4 >= total * 3 && coloured * 100 > total && rgb_std_max(rgba) >= 12.0
}

#[test]
fn paint3_repeated_opaque_map_supplies_body_colour_without_a_naming_convention() {
    use crate::value::NdArray;
    let sampler = |param: &str, name: &str| {
        let mut fields = Dict::new();
        fields.set("name", name);
        ir::ShaderParam {
            name: Some(param.into()),
            value: Value::Dict(fields),
            ..Default::default()
        }
    };
    let check = |second: &str, selector: [f32; 3], pixel: [u8; 4]| {
        let shader = ir::Shader {
            name: Some("vehicle_paint3".into()),
            params: vec![
                sampler("DiffuseSampler", "Body"),
                sampler("DiffuseSampler2", second),
                ir::ShaderParam {
                    name: Some("matDiffuseColor".into()),
                    value: Value::Nd(NdArray::from_f32(vec![3], &selector)),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let texture = ir::Texture {
            width: 64, height: 64, mips: vec![pixel.repeat(64 * 64)],
            ..Default::default()
        };
        let assets = HashMap::from([("body".into(), texture)]);
        primary_paint_skin(&shader, Some(&assets), &|data, _, _, _| Ok(data.to_vec()))
    };
    let colour = [33, 87, 190, 255];
    for selector in [[2., 5., 5.], [2., 6., 6.]] {
        assert_eq!(check("BODY", selector, colour).as_deref(), Some("body"));
        assert_eq!(check("overlay", selector, colour), None);
        assert_eq!(check("body", selector, [255; 4]), None);
        assert_eq!(check("body", selector, [33, 87, 190, 128]), None);
        assert_eq!(check("body", selector, [33, 87, 190, 0]), None);
    }
    assert_eq!(check("body", [2., 1., 1.], colour), None);
    assert_eq!(check("body", [2., 2., 2.], colour), None);
}

// Some bikes ship complete, opaque colour variants in the base YTD.
// Only replace the default sign when its dominant colour disagrees with
// the factory paint and a same-size sibling clearly matches that paint.
pub fn bike_livery<'a>(
    name: &str,
    assets: &'a HashMap<String, ir::Texture>,
    paint: [u8; 3],
) -> Option<&'a str> {
    let family = name.strip_suffix("_sign_1")?;
    let base = assets.get(name)?;
    let dominant = |rgb: [u8; 3]| {
        (0..3).find(|&i| (0..3).all(|j| i == j || rgb[i].saturating_sub(rgb[j]) >= 48))
    };
    let wanted = dominant(paint)?;
    let colour = |t: &ir::Texture| {
        if t.width.min(t.height) < 64 || t.width.max(t.height) > 4096
            || (t.width, t.height) != (base.width, base.height)
        {
            return None;
        }
        let img = crate::textures::decode::decode_rgba(
            t.mips.first()?, t.width as usize, t.height as usize, t.dxgi_format,
        ).ok()?;
        let mut sum = [0u64; 3];
        for px in img.data.chunks_exact(4) {
            if px[3] != 255 { return None; }
            for i in 0..3 { sum[i] += u64::from(px[i]); }
        }
        dominant(sum.map(|v| (v / (t.width * t.height) as u64) as u8))
    };
    let prefix = format!("{family}_sign_");
    let mut variants: Vec<_> = assets.iter().filter_map(|(key, t)| {
        let index = key.strip_prefix(&prefix)?.parse::<u16>().ok()?;
        (index > 1).then_some((index, key.as_str(), t))
    }).collect();
    if variants.is_empty() || colour(base)? == wanted { return None; }
    variants.sort_by_key(|&(index, key, _)| (index, key));
    variants.into_iter().take(8).find_map(|(_, key, t)| (colour(t) == Some(wanted)).then_some(key))
}

#[test]
fn bike_livery_matches_only_complete_siblings_of_the_default_skin() {
    let tex = |rgba: [u8; 4]| ir::Texture {
        width: 64, height: 64, dxgi_format: 28,
        mips: vec![rgba.repeat(64 * 64)],
        ..Default::default()
    };
    let red = [192, 14, 26];
    let mut assets = HashMap::from([
        ("bike_sign_1".into(), tex([0, 0, 128, 255])),
        ("bike_sign_2".into(), tex([140, 0, 0, 255])),
        ("other_sign_2".into(), tex([140, 0, 0, 255])),
    ]);
    assert_eq!(bike_livery("bike_sign_1", &assets, red), Some("bike_sign_2"));
    assert_eq!(bike_livery("bike_sign_2", &assets, [0, 0, 128]), None);
    assert_eq!(bike_livery("bike_sign_1", &assets, [64; 3]), None);
    assets.get_mut("bike_sign_2").unwrap().mips[0][3] = 0;
    assert_eq!(bike_livery("bike_sign_1", &assets, red), None);
}

pub fn sign_name(name: &str) -> Option<(&str, u32)> {
    let (family, suffix) = name.rsplit_once("_sign_")?;
    if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((family, suffix.parse().ok()?))
}

/// Non-numbered second samplers can carry authored decals or complete atlases,
/// but also constant masks and generic shader inputs. A uniform swatch cannot
/// supply artwork. Explicit selections and numbered liveries bypass this test.
pub fn unnumbered_artwork(shader: &ir::Shader, name: &str, rgba: &[u8]) -> bool {
    let base = shader.params.iter().find(|p| p.name.as_deref() == Some("DiffuseSampler"))
        .and_then(|p| p.value.get("name")?.as_str());
    base.is_some_and(|n| !generic_v_texture(&n.to_lowercase()))
        && !generic_v_texture(name) && rgba.first_chunk::<4>().is_some_and(|first| {
        rgba.chunks_exact(4).any(|p| p != first)
    })
}

#[test]
fn emissive_opaque_and_trim_with_shared_spec_map_to_expected_passes() {
    use crate::materials::shadergroup::{ParamDesc, TextureSlot};
    let reg = ShaderRegistry::load().unwrap();
    let local = HashSet::from(["dark".to_string()]);
    let names = HashMap::from([
        (1, "vehicle_emissive_opaque".to_string()),
        (2, "vehicle_mesh".to_string()),
        (joaat("DiffuseTex"), "DiffuseTex".to_string()),
        (joaat("SpecularTex"), "SpecularTex".to_string()),
        (joaat("BumpTex"), "BumpTex".to_string()),
        (joaat("DiffuseColor"), "DiffuseColor".to_string()),
    ]);
    let tex_param = |label: &str, idx: u32| ParamDesc::new(joaat(label), idx << 2);
    let slot = |name: &str| Some(TextureSlot { name: Some(name.to_string()), ..Default::default() });
    let trim_color = [2.0f32, 5.0, 5.0, 0.0].iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<_>>();

    // 1. vehicle_emissive_opaque with shared carbon_mesh_shader_spec -> bucket 3 + native white on DiffuseTex & EmissiveTex
    let mut rec_emissive = ShaderRecord {
        name_hash: 1,
        draw_bucket: 0,
        ..Default::default()
    };
    rec_emissive.descriptor.params = vec![
        tex_param("DiffuseTex", 0),
        tex_param("SpecularTex", 1),
    ];
    rec_emissive.textures = vec![slot("carbon_mesh_shader_spec"), slot("vehicle_generic_smallspecmap")];
    let plan = translate(&rec_emissive, &names, &reg, false, Some(&local), &HashSet::new(), false, false).unwrap();
    assert_eq!(plan.target.as_deref(), Some("standard_vehicle_emissive_layer"));
    let mat = plan.material.unwrap();
    assert_eq!(mat.draw_bucket, 3);
    assert_eq!(mat.texture("DiffuseTex").unwrap().unwrap().get("key64").and_then(Value::as_str), Some("5D7A3A87CC19967D"));
    assert_eq!(mat.texture("EmissiveTex").unwrap().unwrap().get("key64").and_then(Value::as_str), Some("5D7A3A87CC19967D"));

    // 2. vehicle_mesh with local diffuse ("dark") + shared SpecTex -> standard_vehicle (bucket 3)
    let mut rec_dark = ShaderRecord {
        name_hash: 2,
        draw_bucket: 0,
        ..Default::default()
    };
    rec_dark.descriptor.params = vec![
        tex_param("DiffuseTex", 0),
        tex_param("SpecularTex", 1),
        tex_param("BumpTex", 2),
        ParamDesc::new(joaat("DiffuseColor"), (16u32 << 20) | (0u32 << 2) | 3),
    ];
    rec_dark.textures = vec![slot("dark"), slot("carbon_mesh_shader_spec"), slot("blank_normal")];
    rec_dark.buffers = vec![trim_color.clone()];
    let plan_dark = translate(&rec_dark, &names, &reg, false, Some(&local), &HashSet::new(), false, false).unwrap();
    assert_eq!(plan_dark.target.as_deref(), Some("standard_vehicle"));
    assert_eq!(plan_dark.material.unwrap().draw_bucket, 3);

    // 3. vehicle_mesh with shared "black" / "dinghyblack" + shared SpecTex -> standard_vehicle (bucket 3)
    for shared_dark in ["black", "dinghyblack"] {
        let mut rec_black = rec_dark.clone();
        rec_black.textures[0] = slot(shared_dark);
        let plan_black = translate(&rec_black, &names, &reg, false, Some(&local), &HashSet::new(), false, false).unwrap();
        assert_eq!(plan_black.target.as_deref(), Some("standard_vehicle"));
        let mat_black = plan_black.material.unwrap();
        assert_eq!(mat_black.draw_bucket, 3);
    }
}

pub fn is_colour_atlas(pixels: &[u8]) -> bool {
    let Some(first) = pixels.first_chunk::<4>() else {
        return false;
    };
    // Ignore small channel differences from block compression in grey masks.
    let mut varied = 0;
    let mut coloured = 0;
    for p in pixels.chunks_exact(4) {
        if p[3] != 255 {
            return false;
        }
        if (0..3).any(|i| p[i].abs_diff(first[i]) >= 16) {
            varied += 1;
        }
        if p[0].abs_diff(p[1]).max(p[1].abs_diff(p[2])) >= 16 {
            coloured += 1;
        }
    }
    let one_percent = pixels.len() / 4 / 100;
    varied > one_percent && coloured > one_percent
}

/// Python `opaque_liveries(records, assets)`: complete secondary skins (alpha overlays still need paint).
pub fn opaque_liveries(
    records: &[ShaderRecord],
    assets: Option<&HashMap<String, ir::Texture>>,
    decode: DecodeRgba,
) -> HashSet<String> {
    let mut skins = HashSet::new();
    let assets = match assets.filter(|a| !a.is_empty()) {
        Some(a) => a,
        None => return skins,
    };
    let mut candidates: Vec<String> = vec![];
    for rec in records {
        let atlas = rec.name_hash as u32 == joaat("vehicle_paint3")
            && !assets.contains_key("vehicle_generic_smallspecmap")
            && rec.descriptor.params.iter().any(|p| p.kind() == 0 && p.hash == 0xC8E8C282
                && tex_name_lower(rec, p.index()).as_deref() == Some("vehicle_generic_smallspecmap"));
        for p in &rec.descriptor.params {
            if p.kind() == 0 && p.hash == SECOND_DIFFUSE {
                if let Some(Some(n)) = rec.textures[p.index()].as_ref().map(|t| t.name.as_ref()) {
                    if !n.is_empty() {
                        let n = n.to_lowercase();
                        if (atlas || tables().sign.is_match(&n)) && !candidates.contains(&n) {
                            candidates.push(n);
                        }
                    }
                }
            }
        }
    }
    for name in candidates {
        let tex = match assets.get(&name) {
            Some(t) if !t.mips.is_empty() && (tables().sign.is_match(&name)
                || (t.width.min(t.height) >= 64 && t.width.max(t.height) <= 8192)) => t,
            _ => continue,
        };
        if let Ok(rgba) = decode(&tex.mips[0], tex.width, tex.height, tex.dxgi_format) {
            let complete = if tables().sign.is_match(&name) {
                all_alpha_opaque(&rgba)
            } else {
                is_colour_atlas(&rgba)
            };
            if complete {
                skins.insert(name);
            }
        }
    }
    skins
}

fn floats_value(v: &[f64]) -> Value {
    Value::List(v.iter().map(|&x| Value::Float(x)).collect())
}

fn tex_dict_key64_is(mat: &MaterialInstance, slot: usize, key: &str) -> bool {
    mat.textures[slot]
        .as_ref()
        .and_then(|d| d.get("key64"))
        .and_then(|v| v.as_str())
        == Some(key)
}

/// Python `translate(rec, names, registry, lowest_detail=False, available_textures=None, *, skins=frozenset(),
/// tank=False, alpha_badges=False)`.
#[allow(clippy::too_many_arguments)]
pub fn translate(
    rec: &ShaderRecord,
    names: &HashMap<u32, String>,
    registry: &ShaderRegistry,
    lowest_detail: bool,
    available_textures: Option<&HashSet<String>>,
    skins: &HashSet<String>,
    tank: bool,
    alpha_badges: bool,
) -> Result<MaterialPlan, String> {
    translate_with_streams(rec, names, registry, lowest_detail, available_textures,
        skins, tank, alpha_badges, u32::MAX, None, false, false, None)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn translate_with_streams(
    rec: &ShaderRecord,
    names: &HashMap<u32, String>,
    registry: &ShaderRegistry,
    lowest_detail: bool,
    available_textures: Option<&HashSet<String>>,
    skins: &HashSet<String>,
    tank: bool,
    alpha_badges: bool,
    streams: u32,
    assets: Option<&HashMap<String, ir::Texture>>,
    primary_skin: bool,
    body_atlas: bool,
    trim: Option<TrimFinish>,
) -> Result<MaterialPlan, String> {
    let rhash = rec.name_hash as u32;
    let vname: Option<String> = names
        .get(&rhash)
        .cloned()
        .or_else(|| super::legacy_names::name(rhash));
    let vn = vname.as_deref();
    let mut rule = find_shader_rule(vn)
        .unwrap_or_else(|| ShaderRule::simple("", None, None, "UN", "no shader rule"));
    let mut target: Option<String> = if lowest_detail && rule.lod_target.is_some() {
        rule.lod_target.clone()
    } else {
        rule.target.clone()
    };
    let avail_has = |n: &str| supplied_has(available_textures, n);
    let mut secondary_skin = false;
    if primary_skin || !skins.is_empty()
        || alpha_badges
        || matches!(
            vn,
            Some("vehicle_blurredrotor")
                | Some("emissivenight")
                | Some("vehicle_blurredrotor_emissive")
                | Some("vehicle_lightsemissive")
                | Some("vehicle_dash_emissive_opaque")
                | Some("vehicle_emissive_opaque")
                | Some("vehicle_vehglass")
                | Some("vehicle_vehglass_inner")
        )
    {
        let mut maps: HashMap<u32, String> = HashMap::new();
        for p in &rec.descriptor.params {
            if p.kind() == 0 {
                if let Some(n) = tex_name_lower(rec, p.index()) {
                    maps.insert(p.hash, n);
                }
            }
        }
        let base = maps.get(&0xC8E8C282).cloned().unwrap_or_default();
        secondary_skin = vn.unwrap_or("").starts_with("vehicle_paint")
            && maps
                .get(&SECOND_DIFFUSE)
                .is_some_and(|s| skins.contains(s) && (tables().sign.is_match(s)
                    || (vn == Some("vehicle_paint3") && base == "vehicle_generic_smallspecmap"
                        && !avail_has(&base))))
            && (base.is_empty() || use_shared_texture(&base, available_textures)
                || assets.and_then(|a| a.get(&base)).is_some_and(white_swatch));
        let lantern = matches!(
            vn,
            Some("vehicle_vehglass") | Some("vehicle_vehglass_inner")
        ) && lantern_glass(&base, available_textures);
        let decoration = vn == Some("vehicle_dash_emissive_opaque")
            && avail_has(&base)
            && tables().decoration.is_match(source_name(&base))
            && !["dash", "dial", "gauge", "speedo", "instrument"]
                .iter()
                .any(|t| base.contains(t));
        // Preserve the underlying livery when night lights sit on a masked sheet.
        if alpha_badges && overlay_shader(vn) && avail_has(&base)
            && registry.contains("standard_vehicle_alpha")
        {
            target = Some("standard_vehicle_alpha".into());
            rule = ShaderRule::simple(
                "",
                target.as_deref(),
                Some(1),
                "HY",
                "overlay uses the supplied diffuse alpha mask",
            );
        } else if vn == Some("emissivenight") && avail_has(&base)
            && registry.contains("standard_vehicle_emissive_layer")
        {
            target = Some("standard_vehicle_emissive_layer".into());
            rule = ShaderRule::simple(
                "",
                target.as_deref(),
                Some(3),
                "HY",
                "night emissive diffuse atlas on the vehicle emissive layer",
            );
        } else if (lantern || decoration || vn == Some("vehicle_emissive_opaque"))
            && registry.contains("standard_vehicle_emissive_layer")
        {
            target = Some("standard_vehicle_emissive_layer".into());
            rule = ShaderRule::simple(
                "",
                target.as_deref(),
                Some(3),
                "HY",
                if vn == Some("vehicle_emissive_opaque") {
                    "always-on emissive surface using the native bucket-3 emissive layer"
                } else {
                    "decorative glow using the native exhaust emissive bucket"
                },
            );
        } else if _rotor_layer(vn, &base)
            && avail_has(&base)
            && registry.contains("standard_vehicle_alpha")
        {
            target = Some("standard_vehicle_alpha".into());
            rule = ShaderRule::simple(
                "",
                target.as_deref(),
                Some(1),
                "HY",
                "rotor mask as alpha-blended diffuse; no animated glow",
            );
        } else if registry.contains("standard_vehicle")
            && (primary_skin || secondary_skin
                || (matches!(vn, Some("vehicle_mesh") | Some("vehicle_paint1"))
                    && skins.contains(&base)))
        {
            target = Some("standard_vehicle".into());
            rule = ShaderRule::simple(
                "",
                target.as_deref(),
                Some(3),
                "HY",
                "opaque source livery as single-layer diffuse without paint modulation",
            );
        }
    }
    if target.as_deref() != Some("standard_vehicle")
        && (trim == Some(TrimFinish::Textured)
            || _textured_trim(rec, names, vn, available_textures, tank)
            || shared_black_trim_fallback(rec, names, vn, available_textures))
        && registry.contains("standard_vehicle")
    {
        target = Some("standard_vehicle".into());
        let evidence = if matches!(vn, Some("vehicle_track") | Some("vehicle_track2")) {
            "source track texture on skinned belt; no speed-driven UV scrolling"
        } else {
            "native single-layer diffuse, specular and bump slots for trim"
        };
        rule = ShaderRule::simple("", target.as_deref(), Some(3), "HY", evidence);
    }
    if body_atlas && registry.contains("standard_vehicle") {
        target = Some("standard_vehicle".into());
        rule = ShaderRule::simple(
            "", target.as_deref(), Some(3), "HY",
            "dominant untagged lamp shader with paired base colour and metallic maps treated as opaque bodywork",
        );
    }
    let mut inferred = false;
    if trim == Some(TrimFinish::Chrome) {
        // The native chrome preset uses the exterior panel palette at every LOD.
        let panel = if lowest_detail { "standard_vehicle_2lyr_lod" } else { "standard_vehicle_2lyr" };
        target = Some(panel.into());
        rule = ShaderRule::simple("", Some(panel), Some(0), "HY",
            "reflective trim mapped to chrome preset 11");
    } else if let Some(choice) = matcher::select(rec, names, registry, available_textures,
        vn.unwrap_or(""), target.as_deref(), lowest_detail, streams)
    {
        if Some(&choice.name) != target.as_ref() {
            inferred = true;
            target = Some(choice.name);
            rule = ShaderRule::simple("", target.as_deref(), Some(choice.bucket), "HY", &choice.reason);
        }
    }
    let mut mat: Option<MaterialInstance> = None;
    if let Some(t) = target.clone() {
        let mut bucket = rule.bucket;
        if bucket.is_none() {
            if let Ok(s) = registry.get(t.as_str()) {
                if s.has_draw_bucket(rec.draw_bucket) {
                    bucket = Some(rec.draw_bucket);
                }
            }
        }
        match registry.instantiate(t.as_str(), bucket) {
            Ok(m) => mat = Some(m),
            Err(e) => {
                target = None;
                rule = ShaderRule::simple(
                    &rule.pattern,
                    None,
                    None,
                    &rule.confidence,
                    &format!("{}; registry: {}", rule.evidence, e),
                );
            }
        }
    }
    let v_shader = vname.clone().unwrap_or_else(|| format!("{:08x}", rhash));
    let mut plan = MaterialPlan {
        v_shader: v_shader.clone(),
        v_hash: rec.name_hash,
        target: target.clone(),
        confidence: rule.confidence.clone(),
        evidence: rule.evidence.clone(),
        alternatives: StrTuple(rule.alternatives.clone()),
        material: None,
        actions: vec![],
        unsupported: vec![],
        approximations: vec![],
        missing: rule.missing.clone(),
    };
    let tgt = target.as_deref();
    if let Some(m) = mat.as_mut() {
        if inferred || (tgt == Some("standard_vehicle_emissive_layer") && rule.bucket == Some(3)) {
            plan.approximations.push(rule.evidence.clone());
        }
        if vn.unwrap_or("").starts_with("vehicle_paint")
            && matches!(
                tgt,
                Some("standard_vehicle_2lyr") | Some("standard_vehicle_2lyr_lod")
            )
        {
            _panel_defaults(m)?;
            plan.approximations
                .push("paint uses native exterior panel bindings and constants".into());
        }
        if matches!(
            tgt,
            Some("standard_vehicle") | Some("standard_vehicle_alpha")
        ) {
            m.set_texture(
                "BumpTex",
                Some("AD54F974B44DD962"),
                "flat normal until overridden",
                Some(0x89AE2DD8),
            )?;
            if !plan.approximations.contains(&rule.evidence) {
                plan.approximations.push(rule.evidence.clone());
            }
        }
    }
    for p in &rec.descriptor.params {
        let mut pname: Option<String> = names.get(&p.hash).cloned();
        if secondary_skin && p.kind() == 0 {
            if p.hash == 0xC8E8C282 {
                plan.approximations.push("opaque livery replaces the base color swatch".into());
                continue;
            }
            if p.hash == SECOND_DIFFUSE {
                pname = Some("DiffuseTex".into());
            } else if p.hash == SECOND_NORMAL {
                match &rec.textures[p.index()] {
                    Some(n) if avail_has(&n.name.clone().unwrap_or_default().to_lowercase()) => {}
                    _ => continue,
                }
                pname = Some("BumpTex".into());
            }
        }
        if p.kind() == 2 {
            plan.actions.push(ParamAction {
                source: pname.unwrap_or_else(|| format!("{:08x}", p.hash)),
                kind: "sampler".into(),
                action: "engine".into(),
                target: None,
                confidence: "SI".into(),
                evidence: "V gen9 sampler-state binding; VI descriptors carry no sampler entries (0 in all 489 instances) [VN]".into(),
                source_value: Value::None,
                result: Value::None,
            });
            continue;
        }
        let pname = match pname {
            Some(n) => n,
            None => {
                plan.actions.push(ParamAction {
                    source: format!("{:08x}", p.hash),
                    kind: p.kind_name().into(),
                    action: "unsupported".into(),
                    target: None,
                    confidence: "UN".into(),
                    evidence: "unnamed V parameter".into(),
                    source_value: Value::None,
                    result: Value::None,
                });
                plan.unsupported.push(format!("{:08x}", p.hash));
                continue;
            }
        };
        let r = rule_for(&pname, tgt);
        let (srcv_str, srcv_vals): (Option<String>, Option<Vec<f64>>) = if p.kind() == 0 {
            (
                rec.textures[p.index()]
                    .as_ref()
                    .and_then(|t| t.name.clone())
                    .filter(|name| !placeholder_texture(name, available_textures)),
                None,
            )
        } else {
            (None, Some(unpack_f32(rec.value(p))))
        };
        let srcv_value = match (&srcv_str, &srcv_vals) {
            (Some(s), _) => Value::Str(s.clone()),
            (None, Some(v)) => floats_value(v),
            _ => Value::None,
        };
        let mut act = ParamAction {
            source: pname.clone(),
            kind: p.kind_name().into(),
            action: r.action.clone(),
            target: r.target.clone(),
            confidence: r.confidence.clone(),
            evidence: r.evidence.clone(),
            source_value: srcv_value,
            result: Value::None,
        };
        let copy_like = matches!(r.action.as_str(), "copy" | "texture" | "native");
        if mat.is_none() && copy_like {
            act.action = "unsupported".into();
            act.evidence = format!("{}; no native target shader", r.evidence);
        }
        if let (Some(m), Some(rt)) = (mat.as_mut(), r.target.as_deref()) {
            if matches!(r.action.as_str(), "copy" | "texture") {
                let tp = match m.schema.param(rt) {
                    Ok(tp) => Some(tp.clone()),
                    Err(_) => {
                        act.action = "unsupported".into();
                        act.evidence = format!(
                            "{}; target shader {} lacks {}",
                            r.evidence,
                            tgt.unwrap_or("None"),
                            rt
                        );
                        None
                    }
                };
                if let Some(tp) = tp {
                    let slot = tp.slot.map(|s| s as usize);
                    if r.action == "copy" && p.kind() == 3 {
                        let srcv = srcv_vals.clone().unwrap();
                        let k = (tp.size.unwrap() / 4) as usize;
                        let mut vals: Vec<f64> = srcv.iter().take(k).copied().collect();
                        vals.extend(std::iter::repeat(0.0).take(k.saturating_sub(srcv.len())));
                        m.set_value(rt, &vals, &format!("V {pname}"))?;
                        act.result = floats_value(&vals);
                    } else if r.action == "texture" {
                        let slot = slot.unwrap();
                        match srcv_str.as_deref() {
                            None => {
                                act.action = "native".into();
                                act.result =
                                    Value::Str("V slot empty: native template kept".into());
                            }
                            Some(srcv) => {
                                let low = srcv.to_lowercase();
                                let avail_some = available_textures.is_some();
                                if srcv.starts_with("script_rt_") && !avail_has(&low) {
                                    act.action = "unsupported".into();
                                    act.confidence = "SI".into();
                                    act.result = Value::Str(format!(
                                        "V script render target '{srcv}' (runtime-rendered, not a texture asset)"
                                    ));
                                } else if rt == "SpecularTex" && tgt == Some("standard_vehicle_glass") {
                                    // GTA VI reads metal and roughness from it. The pictures of GTA V hold the
                                    // strength of the shine, which turns windows into matte metal.
                                    act.action = "native".into();
                                    act.result = Value::Str(format!(
                                        "'{srcv}' does not hold metal and roughness: native glass kept"
                                    ));
                                } else if rt == "SpecularTex"
                                    && plan.v_shader.starts_with("vehicle_lightsemissive")
                                    && tgt == Some("standard_vehicle_emissive_layer")
                                {
                                    // The same as for glass.
                                    let (key, hash, label) = LAMP_SPECULAR;
                                    m.set_texture(rt, Some(key), label, Some(hash))?;
                                    act.action = "native".into();
                                    act.result =
                                        Value::Str(format!("'{srcv}' does not hold metal and roughness: {label}"));
                                } else if tgt == Some("standard_vehicle_emissive_layer")
                                    && ((plan.v_shader.starts_with("vehicle_dash_emissive") && rt == "SpecularTex")
                                        || (matches!(
                                            plan.v_shader.as_str(),
                                            "vehicle_lightsemissive" | "vehicle_emissive_opaque"
                                        ) && rt == "DiffuseTex"
                                            && (!use_shared_texture(&low, available_textures)
                                                || low == "carbon_mesh_shader_spec")))
                                    && avail_some
                                    && !avail_has(&low)
                                {
                                    // Missing lamp maps cannot be resolved by the texture writer.
                                    // Bind shared assets directly, leaving supplied lamp artwork intact.
                                    let (key, hash, label) = if rt == "DiffuseTex" {
                                        ("5D7A3A87CC19967D", 0x5C74C225, "native white")
                                    } else {
                                        LAMP_SPECULAR
                                    };
                                    m.set_texture(rt, Some(key), label, Some(hash))?;
                                    if rt == "DiffuseTex" && plan.v_shader == "vehicle_emissive_opaque" {
                                        m.set_texture("EmissiveTex", Some(key), label, Some(hash))?;
                                    }
                                    act.action = "native".into();
                                    act.confidence = "HY".into();
                                    let msg = format!("Missing {rt} map '{srcv}' replaced by {label}");
                                    act.result = Value::Str(msg.clone());
                                    plan.approximations.push(msg);
                                } else if pname.to_lowercase() == "bumptex"
                                    && rt == "fa0446c7"
                                    && avail_some
                                    && !avail_has(&low)
                                    && !generic_v_texture(srcv)
                                    && m.textures[slot].as_ref().map_or(false, |d| !d.is_empty())
                                    && tex_dict_key64_is(m, slot, "2A56E284D28087E1")
                                {
                                    act.action = "native".into();
                                    act.confidence = "HY".into();
                                    let msg = format!(
                                        "missing normal map '{srcv}', kept native flat normal in slot {slot}"
                                    );
                                    act.result = Value::Str(msg.clone());
                                    plan.approximations.push(msg);
                                } else if plan.v_shader == "vehicle_paint1"
                                    && rt == "DiffuseTex"
                                    && matches!(tgt, Some("standard_vehicle_2lyr" | "standard_vehicle_2lyr_lod"))
                                    && tex_dict_key64_is(m, slot, "5D7A3A87CC19967D")
                                    && assets.and_then(|a| a.get(&low)).is_some_and(opaque_white)
                                {
                                    act.action = "neutral_base".into();
                                    act.result = Value::Str("Opaque white base uses native paint modulation".into());
                                } else if use_shared_texture(&low, available_textures)
                                    || ((plan.v_shader.starts_with("vehicle_dash_emissive")
                                        || (plan.v_shader == "vehicle_mesh"
                                            && matches!(
                                                tgt,
                                                Some("standard_vehicle_2lyr")
                                                    | Some("standard_vehicle_2lyr_lod")
                                            )
                                            && tex_dict_key64_is(m, slot, "5D7A3A87CC19967D"))
                                        || (tgt == Some("standard_vehicle_emissive_layer")
                                            && low == "carbon_mesh_shader_spec"))
                                        && rt == "DiffuseTex"
                                        && avail_some
                                        && !avail_has(&low))
                                    || (tgt == Some("standard_vehicle_alpha")
                                        && matches!(rt, "SpecularTex" | "BumpTex")
                                        && avail_some
                                        && !avail_has(&low))
                                    || (tgt == Some("standard_vehicle") && !avail_has(&low))
                                    || (inferred && avail_some && !avail_has(&low))
                                    || (avail_some && !avail_has(&low)
                                        && matches!(rt, "DiffuseTex" | "SpecularTex" | "BumpTex")
                                        && m.textures[slot].as_ref().is_some_and(|d|
                                            d.get("key64").and_then(|k| k.as_str()).is_some_and(|k| !k.is_empty())))
                                {
                                    act.action = "native".into();
                                    act.result = Value::Str(format!(
                                        "V shared or unavailable texture '{srcv}': native template slot kept; approximation"
                                    ));
                                    act.confidence = "HY".into();
                                    plan.approximations
                                        .push(format!("{pname}: shared or unavailable '{srcv}' -> native template"));
                                } else {
                                    let h = joaat(srcv) as i64;
                                    m.set_texture(rt, None, &format!("V texture {srcv}"), Some(h))?;
                                    let mut d = Dict::new();
                                    d.set("key64", Value::None);
                                    d.set("name_hash", Value::Int(h as i128));
                                    d.set("source_texture", srcv);
                                    d.set(
                                        "source",
                                        "V texture; key assigned by TextureDatabaseWriter",
                                    );
                                    m.textures[slot] = Some(d);
                                    let mut res = Dict::new();
                                    res.set("slot", Value::Int(slot as i128));
                                    res.set("source_texture", srcv);
                                    res.set("name_hash", format!("{h:08x}"));
                                    act.result = Value::Dict(res);
                                }
                            }
                        }
                    }
                }
            }
        }
        // The chrome classifier consumes this swatch when choosing a native
        // preset. The layered material has no direct specular texture slot.
        if trim == Some(TrimFinish::Chrome) && mat.is_some() && p.kind() == 0
            && pname.eq_ignore_ascii_case("SpecularTex") && act.source_value.as_str().is_some()
        {
            act.action = "chrome_preset".into();
            act.target = None;
        }
        if act.action == "unsupported" {
            plan.unsupported.push(pname.clone());
        } else if act.action == "native" && r.action == "native" {
            plan.approximations
                .push(format!("{pname}: V value replaced by native template"));
        }
        plan.actions.push(act);
    }
    if let Some(m) = mat.as_mut() {
        if tgt == Some("standard_vehicle_emissive_layer")
            && available_textures.map_or(false, |a| !a.is_empty())
        {
            let dslot = m.schema.param("DiffuseTex")?.slot.unwrap() as usize;
            let src = m.textures[dslot]
                .as_ref()
                .filter(|d| !d.is_empty())
                .map(|d| {
                    d.get("source_texture")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_lowercase()
                });
            if let Some(src) = src {
                if avail_has(&src) {
                    let sslot = m.schema.param("SpecularTex")?.slot.unwrap() as usize;
                    if m.textures[sslot].is_none() {
                        m.set_texture(
                            "SpecularTex",
                            Some("C519947BDA597C29"),
                            "native dial specular",
                            Some(0xF16081FC),
                        )?;
                    }
                    plan.approximations
                        .push("use native white modulation for the supplied emissive atlas".into());
                }
            }
        }
    }
    if mat.is_none() && target.is_none() {
        plan.unsupported
            .push(format!("shader {}: no native VI target", plan.v_shader));
    }
    plan.material = mat;
    Ok(plan)
}

/// Python `schema_overlap(v_param_names, registry)`: registry shaders ranked by shared parameter names.
pub fn schema_overlap(
    v_param_names: &[&str],
    registry: &ShaderRegistry,
) -> Vec<(String, usize, Vec<String>)> {
    let alias = |n: &str| -> String {
        match n {
            "specularmapintensitymask" => "specmapintmask".into(),
            "diffusecolortint" => "tintoverride".into(),
            o => o.into(),
        }
    };
    let want: HashSet<String> = v_param_names
        .iter()
        .filter(|n| !n.is_empty())
        .map(|n| alias(&n.to_lowercase()))
        .collect();
    let mut out = vec![];
    for s in &registry.schemas {
        let have: HashSet<String> = s
            .params
            .iter()
            .filter_map(|p| p.name.clone().or_else(|| p.inferred_name.clone()))
            .map(|n| n.to_lowercase())
            .collect();
        let mut common: Vec<String> = want.intersection(&have).cloned().collect();
        common.sort();
        out.push((s.label(), common.len(), common));
    }
    out.sort_by(|a, b| b.1.cmp(&a.1)); // stable, like Python sorted
    out
}
